//! Presenter Pro v1.3 runtime engine (Workstream C overlay model).
//!
//! Basic Remote (`mapping.rs`) remains ALWAYS active underneath. When
//! `ActiveProfile::PresenterPro` is selected and unlocked by the Entitlement Gate,
//! this engine intercepts ONLY:
//! - `L1` (always stripped so Basic Remote's `AppSwitcher` never pops on stage):
//!   - Hold `L1` + Left Stick: show floating click-through red laser dot above
//!     fullscreen Keynote/PowerPoint (suppresses `L2` pointer boost and hides
//!     the system cursor while aiming).
//!   - Hold `L1` + Left Stick + `X`: drag a glowing rounded red highlight box
//!     anchored where box mode began; clears immediately when `X` or `L1` is
//!     released while keeping the laser dot alive if `L1` stays held.
//!   - Quick tap `L1 + X` (no stick drag, `< 220ms`): open/reuse Web Demo slot.
//!   - Tap `b` / `a` / `y` while holding `L1`: directed slot switch (hides
//!     the laser dot until `L1` is pressed again; keeps chord keys suppressed
//!     until released so early `L1` release never leaks a stray `Enter`/`Esc`).
//! - `Capture`: short press = start from current slide; long press = start from
//!   beginning + auto-start countdown timer.
//! - `Menu`: short press = timer start/pause; long press = timer reset.
//!   (`Options` and `L3` stay in Basic Remote.)
//!
//! All other buttons pass straight through to Basic Remote untouched.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::process::Command as ProcessCommand;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::commercial_plugins::{
    EntitlementContext, EntitlementPolicy, EntitlementVerdict, PRESENTER_PRO_SLUG,
    evaluate_entitlement, now_unix_secs,
};
use crate::desktop;
use crate::mapping;
use crate::network;

const LONG_PRESS_MS: u64 = 450;
const BOX_HOLD_MS: u64 = 220;
const STICK_DRAG_DEADZONE: f64 = 0.12;
pub const SYSTEM_DEFAULT_BROWSER: &str = "System Default";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationApp {
    PowerPoint,
    Keynote,
    Browser,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayAction {
    Shortcut {
        mods: Vec<&'static str>,
        key: &'static str,
    },
    CustomShortcut {
        mods: Vec<String>,
        key: String,
    },
    KeynoteFromBeginning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HapticPattern {
    WarnFirst,
    WarnFinal,
    Overtime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeckAppKind {
    #[cfg_attr(target_os = "macos", default)]
    Keynote,
    #[cfg_attr(not(target_os = "macos"), default)]
    PowerPoint,
    Browser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserShortcutPreset {
    #[default]
    Fullscreen,
    GoogleSlides,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckSlotConfig {
    #[serde(default)]
    pub app_kind: DeckAppKind,
    #[serde(default = "default_system_browser")]
    pub browser: String,
    #[serde(default)]
    pub file_path: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub shortcut_preset: BrowserShortcutPreset,
    #[serde(default = "default_custom_mods")]
    pub custom_mods: Vec<String>,
    #[serde(default = "default_custom_key")]
    pub custom_key: String,
}

fn default_system_browser() -> String {
    SYSTEM_DEFAULT_BROWSER.to_string()
}

fn default_custom_mods() -> Vec<String> {
    if cfg!(target_os = "macos") {
        vec!["cmd".into(), "shift".into()]
    } else {
        vec!["ctrl".into()]
    }
}

fn default_custom_key() -> String {
    if cfg!(target_os = "macos") {
        "Enter".into()
    } else {
        "F5".into()
    }
}

impl Default for DeckSlotConfig {
    fn default() -> Self {
        Self {
            app_kind: DeckAppKind::default(),
            browser: default_system_browser(),
            file_path: String::new(),
            url: String::new(),
            shortcut_preset: BrowserShortcutPreset::Fullscreen,
            custom_mods: default_custom_mods(),
            custom_key: default_custom_key(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoSlotConfig {
    #[serde(default)]
    pub file_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSlotConfig {
    #[serde(default = "default_system_browser")]
    pub browser: String,
    #[serde(default)]
    pub url: String,
}

impl Default for WebSlotConfig {
    fn default() -> Self {
        Self {
            browser: default_system_browser(),
            url: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSlotConfig {
    #[serde(default)]
    pub app_name: String,
}

fn default_timer_mins() -> u32 {
    15
}

fn default_warn_first() -> u32 {
    5
}

fn default_warn_final() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenterConfig {
    #[serde(default)]
    pub deck: DeckSlotConfig,
    #[serde(default)]
    pub video: VideoSlotConfig,
    #[serde(default)]
    pub web: WebSlotConfig,
    #[serde(default)]
    pub app: AppSlotConfig,
    #[serde(default = "default_timer_mins")]
    pub timer_duration_mins: u32,
    #[serde(default = "default_warn_first")]
    pub warn_first_mins: u32,
    #[serde(default = "default_warn_final")]
    pub warn_final_mins: u32,
}

impl Default for PresenterConfig {
    fn default() -> Self {
        Self {
            deck: DeckSlotConfig::default(),
            video: VideoSlotConfig::default(),
            web: WebSlotConfig::default(),
            app: AppSlotConfig::default(),
            timer_duration_mins: default_timer_mins(),
            warn_first_mins: default_warn_first(),
            warn_final_mins: default_warn_final(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenterSnapshot {
    pub config: PresenterConfig,
    pub timer_running: bool,
    pub remaining_secs: i64,
    pub last_status: String,
    pub last_status_slot: Option<ChordSlot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChordSlot {
    B,
    A,
    X,
    Y,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum OverlayAction {
    Slot(ChordSlot),
    PlayCurrent,
    PlayFromBeginning,
    TimerToggle,
    TimerReset,
}

/// Classify a frontmost application label (app name or bundle ID) into a known
/// presentation target.
pub fn classify_frontmost_app(app_name: &str) -> PresentationApp {
    let lower = app_name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return PresentationApp::Other;
    }
    if lower.contains("keynote") {
        return PresentationApp::Keynote;
    }
    if lower.contains("powerpoint")
        || lower.contains("powerpnt")
        || lower.contains("wps")
        || lower.contains("wpp")
        || lower.contains("impress")
        || lower.contains("libreoffice")
        || lower.contains("soffice")
    {
        return PresentationApp::PowerPoint;
    }
    if lower.contains("chrome")
        || lower.contains("safari")
        || lower.contains("edge")
        || lower.contains("msedge")
        || lower.contains("firefox")
        || lower.contains("arc")
        || lower.contains("brave")
        || lower.contains("vivaldi")
        || lower.contains("opera")
        || lower.contains("orion")
        || lower.contains("dia")
        || lower.contains("zen")
    {
        return PresentationApp::Browser;
    }
    PresentationApp::Other
}

pub fn needs_escape_before_app_switch(app: PresentationApp) -> bool {
    matches!(
        app,
        PresentationApp::Keynote | PresentationApp::PowerPoint | PresentationApp::Browser
    )
}

/// Resolve the OS- and app-specific "Start Slideshow / Fullscreen" action.
/// When the target is a browser, respects `deck.shortcut_preset` (`Fullscreen`,
/// `GoogleSlides`, or `Custom`).
pub fn resolve_play_action(
    app: PresentationApp,
    os: &str,
    from_beginning: bool,
    deck: &DeckSlotConfig,
) -> PlayAction {
    let is_mac = os == "macos";
    match (app, is_mac, from_beginning) {
        (PresentationApp::PowerPoint, true, true) => PlayAction::Shortcut {
            mods: vec!["cmd", "shift"],
            key: "Enter",
        },
        (PresentationApp::PowerPoint, true, false) => PlayAction::Shortcut {
            mods: vec!["cmd"],
            key: "Enter",
        },
        (PresentationApp::PowerPoint, false, true) => PlayAction::Shortcut {
            mods: vec![],
            key: "F5",
        },
        (PresentationApp::PowerPoint, false, false) => PlayAction::Shortcut {
            mods: vec!["shift"],
            key: "F5",
        },
        (PresentationApp::Keynote, true, true) => PlayAction::KeynoteFromBeginning,
        (PresentationApp::Keynote, true, false) => PlayAction::Shortcut {
            mods: vec!["alt", "cmd"],
            key: "p",
        },
        (PresentationApp::Keynote, false, _) => PlayAction::Shortcut {
            mods: vec![],
            key: "F5",
        },
        (PresentationApp::Browser, _, _) => match deck.shortcut_preset {
            BrowserShortcutPreset::Fullscreen => {
                if is_mac {
                    PlayAction::Shortcut {
                        mods: vec!["ctrl", "cmd"],
                        key: "f",
                    }
                } else {
                    PlayAction::Shortcut {
                        mods: vec![],
                        key: "F11",
                    }
                }
            }
            BrowserShortcutPreset::GoogleSlides => {
                if is_mac {
                    PlayAction::Shortcut {
                        mods: vec!["cmd", "shift"],
                        key: "Enter",
                    }
                } else {
                    PlayAction::Shortcut {
                        mods: vec!["ctrl"],
                        key: "F5",
                    }
                }
            }
            BrowserShortcutPreset::Custom => {
                let key = deck.custom_key.trim();
                if !key.is_empty() && mapping::key_code(key).is_some() {
                    PlayAction::CustomShortcut {
                        mods: deck.custom_mods.clone(),
                        key: key.to_string(),
                    }
                } else if is_mac {
                    PlayAction::Shortcut {
                        mods: vec!["ctrl", "cmd"],
                        key: "f",
                    }
                } else {
                    PlayAction::Shortcut {
                        mods: vec![],
                        key: "F11",
                    }
                }
            }
        },
        (PresentationApp::Other, true, _) => PlayAction::Shortcut {
            mods: vec!["ctrl", "cmd"],
            key: "f",
        },
        (PresentationApp::Other, false, _) => PlayAction::Shortcut {
            mods: vec![],
            key: "F11",
        },
    }
}

/// Build a double-null-terminated UTF-16 filter string for Win32 `GetOpenFileNameW`.
#[allow(dead_code)]
pub fn build_windows_file_filter(extensions: &[&str]) -> Vec<u16> {
    let mut filter = String::new();
    let cleaned: Vec<String> = extensions
        .iter()
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    if !cleaned.is_empty() {
        let patterns = cleaned
            .iter()
            .map(|e| format!("*.{e}"))
            .collect::<Vec<_>>()
            .join(";");
        filter.push_str("Supported Files\0");
        filter.push_str(&patterns);
        filter.push('\0');
    }
    filter.push_str("All Files\0*.*\0\0");
    filter.encode_utf16().collect()
}

/// Filter out uninstallers and documentation links when scanning Windows Start Menu shortcuts.
#[allow(dead_code)]
pub fn is_noisy_start_menu_shortcut(stem: &str) -> bool {
    let lower = stem.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    [
        "uninstall",
        "readme",
        "help",
        "manual",
        "documentation",
        "website",
        "release notes",
        "license",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

/// Best-effort window title substring hint for reusing an open browser window on Windows
/// without spawning duplicate tabs across Chrome/Edge profiles.
#[allow(dead_code)]
pub fn browser_window_title_hint(url: &str) -> Option<&'static str> {
    let lower = url.trim().to_ascii_lowercase();
    if lower.contains("docs.google.com/presentation/") {
        Some("Google Slides")
    } else if lower.contains("docs.google.com/document/") {
        Some("Google Docs")
    } else if lower.contains("docs.google.com/spreadsheets/") {
        Some("Google Sheets")
    } else if lower.contains("figma.com/") {
        Some("Figma")
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn windows_browser_candidates() -> Vec<(&'static str, &'static [&'static str], Vec<PathBuf>)> {
    let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(|var| std::env::var_os(var).map(PathBuf::from))
        .collect();
    let specs: &[(&str, &[&str], &[&str])] = &[
        (
            "Microsoft Edge",
            &["msedge.exe"],
            &["Microsoft\\Edge\\Application\\msedge.exe"],
        ),
        (
            "Google Chrome",
            &["chrome.exe"],
            &["Google\\Chrome\\Application\\chrome.exe"],
        ),
        (
            "Firefox",
            &["firefox.exe"],
            &["Mozilla Firefox\\firefox.exe"],
        ),
        (
            "Brave Browser",
            &["brave.exe"],
            &["BraveSoftware\\Brave-Browser\\Application\\brave.exe"],
        ),
        ("Arc", &["Arc.exe"], &["Microsoft\\WindowsApps\\Arc.exe"]),
        (
            "Vivaldi",
            &["vivaldi.exe"],
            &["Vivaldi\\Application\\vivaldi.exe"],
        ),
    ];
    specs
        .iter()
        .map(|(name, exes, rels)| {
            let paths = roots
                .iter()
                .flat_map(|root| rels.iter().map(move |rel| root.join(rel)))
                .filter(|p| p.exists())
                .collect();
            (*name, *exes, paths)
        })
        .collect()
}

#[cfg(target_os = "windows")]
fn windows_start_menu_apps() -> std::collections::BTreeMap<String, PathBuf> {
    let mut apps = std::collections::BTreeMap::new();
    let mut roots = Vec::new();
    if let Some(pd) = std::env::var_os("ProgramData") {
        roots.push(PathBuf::from(pd).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    if let Some(ad) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(ad).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    fn walk(
        dir: &std::path::Path,
        depth: usize,
        out: &mut std::collections::BTreeMap<String, PathBuf>,
    ) {
        if depth > 2 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, depth + 1, out);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                && !is_noisy_start_menu_shortcut(stem)
            {
                out.entry(stem.to_string()).or_insert(path);
            }
        }
    }
    for root in roots {
        walk(&root, 0, &mut apps);
    }
    apps
}

/// Scan installed browsers, always putting `"System Default"` first.
pub fn installed_browsers() -> Vec<String> {
    let mut result = vec![SYSTEM_DEFAULT_BROWSER.to_string()];
    #[cfg(target_os = "macos")]
    {
        const KNOWN_BROWSERS: &[&str] = &[
            "Safari",
            "Google Chrome",
            "Arc",
            "Microsoft Edge",
            "Firefox",
            "Brave Browser",
            "Dia",
            "Vivaldi",
            "Orion",
            "Zen Browser",
        ];
        let apps = installed_apps_set();
        for name in KNOWN_BROWSERS {
            if apps.contains(*name) {
                result.push((*name).to_string());
            }
        }
        // Also ensure Safari is present when living under /System/Applications or Cryptexes
        if !result.iter().any(|b| b == "Safari")
            && (std::path::Path::new("/Applications/Safari.app").exists()
                || std::path::Path::new(
                    "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app",
                )
                .exists())
        {
            result.push("Safari".to_string());
        }
    }
    #[cfg(target_os = "windows")]
    {
        for (name, _exes, paths) in windows_browser_candidates() {
            if !paths.is_empty() {
                result.push(name.to_string());
            }
        }
        if result.len() == 1 {
            for name in ["Microsoft Edge", "Google Chrome", "Firefox"] {
                result.push(name.to_string());
            }
        }
    }
    result
}

#[cfg(target_os = "macos")]
fn installed_apps_set() -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let mut dirs = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
    ];
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(home).join("Applications"));
    }
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("app")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                set.insert(stem.to_string());
            }
        }
    }
    set
}

/// Scan installed desktop applications sorted alphabetically for the `L1 + Y` picker.
pub fn installed_apps() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        installed_apps_set().into_iter().collect()
    }
    #[cfg(target_os = "windows")]
    {
        let found: Vec<String> = windows_start_menu_apps().into_keys().collect();
        if !found.is_empty() {
            return found;
        }
        vec![
            "Visual Studio Code",
            "Cursor",
            "Figma",
            "Windows Terminal",
            "Google Chrome",
            "Microsoft Edge",
        ]
        .into_iter()
        .map(String::from)
        .collect()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        vec!["Visual Studio Code", "Cursor", "Figma", "Google Chrome"]
            .into_iter()
            .map(String::from)
            .collect()
    }
}

/// Open a native file picker dialog for choosing a deck or local video file.
/// Must be called off the UI thread (e.g. inside `tokio::task::spawn_blocking`).
pub fn pick_local_file(prompt: &str, extensions: &[&str]) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let escaped_prompt = prompt.replace('\\', "\\\\").replace('"', "\\\"");
        let script = if extensions.is_empty() {
            format!("POSIX path of (choose file with prompt \"{escaped_prompt}\")")
        } else {
            let types = extensions
                .iter()
                .map(|e| format!("\"{}\"", e.trim_start_matches('.')))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "POSIX path of (choose file with prompt \"{escaped_prompt}\" of type {{{types}}})"
            )
        };
        let output = ProcessCommand::new("osascript")
            .args(["-e", &script])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let chosen = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if chosen.is_empty() {
            None
        } else {
            Some(chosen)
        }
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Controls::Dialogs::{
            GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        };
        let filter = build_windows_file_filter(extensions);
        let title: Vec<u16> = prompt.encode_utf16().chain(std::iter::once(0)).collect();
        let mut file_buf = vec![0u16; 4096];
        // SAFETY: `OPENFILENAMEW` is zero-initialized with `lStructSize` set and all pointers outlive the call.
        let ok = unsafe {
            let mut ofn: OPENFILENAMEW = std::mem::zeroed();
            ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
            ofn.lpstrFilter = filter.as_ptr();
            ofn.lpstrFile = file_buf.as_mut_ptr();
            ofn.nMaxFile = file_buf.len() as u32;
            ofn.lpstrTitle = title.as_ptr();
            ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
            GetOpenFileNameW(&mut ofn)
        };
        if ok == 0 {
            return None;
        }
        let end = file_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file_buf.len());
        let chosen = String::from_utf16_lossy(&file_buf[..end])
            .trim()
            .to_string();
        if chosen.is_empty() {
            None
        } else {
            Some(chosen)
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (prompt, extensions);
        None
    }
}

#[derive(Default)]
struct TimerRuntime {
    running: bool,
    started_at: Option<Instant>,
    accumulated_secs: i64,
    warned_first: bool,
    warned_final: bool,
    last_overtime_minute: i64,
}

impl TimerRuntime {
    fn elapsed_secs(&self, now: Instant) -> i64 {
        let live = self
            .started_at
            .map(|t| now.saturating_duration_since(t).as_secs() as i64)
            .unwrap_or(0);
        self.accumulated_secs + live
    }

    fn remaining_secs(&self, duration_mins: u32, now: Instant) -> i64 {
        (duration_mins as i64) * 60 - self.elapsed_secs(now)
    }

    fn start(&mut self, now: Instant) {
        if !self.running {
            self.running = true;
            self.started_at = Some(now);
        }
    }

    fn pause(&mut self, now: Instant) {
        if self.running {
            self.accumulated_secs = self.elapsed_secs(now);
            self.running = false;
            self.started_at = None;
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn check_alert(&mut self, cfg: &PresenterConfig, now: Instant) -> Option<HapticPattern> {
        if !self.running {
            return None;
        }
        let rem = self.remaining_secs(cfg.timer_duration_mins, now);
        if rem <= 0 {
            let overtime_min = (-rem) / 60 + 1;
            if overtime_min > self.last_overtime_minute {
                self.last_overtime_minute = overtime_min;
                return Some(HapticPattern::Overtime);
            }
            return None;
        }
        let final_secs = (cfg.warn_final_mins as i64) * 60;
        if cfg.warn_final_mins > 0 && rem <= final_secs && !self.warned_final {
            self.warned_final = true;
            return Some(HapticPattern::WarnFinal);
        }
        let first_secs = (cfg.warn_first_mins as i64) * 60;
        if cfg.warn_first_mins > 0 && rem <= first_secs && !self.warned_first {
            self.warned_first = true;
            return Some(HapticPattern::WarnFirst);
        }
        None
    }
}

#[derive(Default)]
struct OverlayTracker {
    prev_held: BTreeSet<String>,
    /// Chord keys (`a`, `b`, `x`, `y`) captured while `l1` was held; keep
    /// suppressing them until released so early `L1` release never leaks.
    suppressed_chords: BTreeSet<String>,
    /// True once `L1 + B/A/X/Y` fires during the current `L1` hold so the
    /// laser dot hides until the next `L1` press.
    l1_chord_used: bool,
    l1_x_down_at: Option<Instant>,
    l1_x_box_mode: bool,
    capture_down_at: Option<Instant>,
    capture_long_fired: bool,
    menu_down_at: Option<Instant>,
    menu_long_fired: bool,
}

impl OverlayTracker {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn l1_laser_held(&self) -> bool {
        self.prev_held.contains("l1") && !self.l1_chord_used
    }

    fn l1_box_held(&self) -> bool {
        self.l1_laser_held() && self.l1_x_box_mode
    }

    fn step(
        &mut self,
        held: &[String],
        axes: Option<[i32; 4]>,
        now: Instant,
    ) -> (Vec<String>, Vec<OverlayAction>) {
        let cur: BTreeSet<String> = held.iter().map(|s| s.to_ascii_lowercase()).collect();
        let just_pressed: Vec<String> = cur.difference(&self.prev_held).cloned().collect();
        let just_released: Vec<String> = self.prev_held.difference(&cur).cloned().collect();
        let l1_held = cur.contains("l1");
        let stick_moving = axes
            .map(|a| {
                let (vx, vy) = mapping::velocity(a[0], a[1], STICK_DRAG_DEADZONE);
                vx != 0.0 || vy != 0.0
            })
            .unwrap_or(false);

        let mut actions = Vec::new();

        if !l1_held {
            if let Some(down) = self.l1_x_down_at.take()
                && !self.l1_x_box_mode
                && !self.l1_chord_used
                && !stick_moving
                && now.saturating_duration_since(down) < Duration::from_millis(BOX_HOLD_MS)
            {
                actions.push(OverlayAction::Slot(ChordSlot::X));
            }
            self.l1_x_box_mode = false;
            self.l1_chord_used = false;
        }

        for btn in &just_pressed {
            match btn.as_str() {
                "capture" => {
                    self.capture_down_at = Some(now);
                    self.capture_long_fired = false;
                }
                "menu" => {
                    self.menu_down_at = Some(now);
                    self.menu_long_fired = false;
                }
                "b" if l1_held => {
                    self.suppressed_chords.insert("b".into());
                    self.l1_x_down_at = None;
                    self.l1_x_box_mode = false;
                    self.l1_chord_used = true;
                    actions.push(OverlayAction::Slot(ChordSlot::B));
                }
                "a" if l1_held => {
                    self.suppressed_chords.insert("a".into());
                    self.l1_x_down_at = None;
                    self.l1_x_box_mode = false;
                    self.l1_chord_used = true;
                    actions.push(OverlayAction::Slot(ChordSlot::A));
                }
                "x" if l1_held => {
                    self.suppressed_chords.insert("x".into());
                    self.l1_x_down_at = Some(now);
                    self.l1_x_box_mode = false;
                }
                "y" if l1_held => {
                    self.suppressed_chords.insert("y".into());
                    self.l1_x_down_at = None;
                    self.l1_x_box_mode = false;
                    self.l1_chord_used = true;
                    actions.push(OverlayAction::Slot(ChordSlot::Y));
                }
                _ => {}
            }
        }

        if l1_held
            && cur.contains("x")
            && !self.l1_chord_used
            && let Some(down) = self.l1_x_down_at
            && !self.l1_x_box_mode
            && (stick_moving
                || now.saturating_duration_since(down) >= Duration::from_millis(BOX_HOLD_MS))
        {
            self.l1_x_box_mode = true;
        }

        if let Some(down) = self.capture_down_at
            && !self.capture_long_fired
            && now.saturating_duration_since(down) >= Duration::from_millis(LONG_PRESS_MS)
        {
            self.capture_long_fired = true;
            actions.push(OverlayAction::PlayFromBeginning);
        }
        if let Some(down) = self.menu_down_at
            && !self.menu_long_fired
            && now.saturating_duration_since(down) >= Duration::from_millis(LONG_PRESS_MS)
        {
            self.menu_long_fired = true;
            actions.push(OverlayAction::TimerReset);
        }

        for btn in &just_released {
            match btn.as_str() {
                "capture" => {
                    if !self.capture_long_fired {
                        actions.push(OverlayAction::PlayCurrent);
                    }
                    self.capture_down_at = None;
                    self.capture_long_fired = false;
                }
                "menu" => {
                    if !self.menu_long_fired {
                        actions.push(OverlayAction::TimerToggle);
                    }
                    self.menu_down_at = None;
                    self.menu_long_fired = false;
                }
                "x" => {
                    self.suppressed_chords.remove("x");
                    if let Some(down) = self.l1_x_down_at.take() {
                        if self.l1_x_box_mode {
                            self.l1_x_box_mode = false;
                        } else if l1_held
                            && !self.l1_chord_used
                            && now.saturating_duration_since(down)
                                < Duration::from_millis(BOX_HOLD_MS)
                        {
                            self.l1_chord_used = true;
                            actions.push(OverlayAction::Slot(ChordSlot::X));
                        }
                    }
                }
                "a" | "b" | "y" => {
                    self.suppressed_chords.remove(btn.as_str());
                }
                _ => {}
            }
        }

        // Also keep any chord key currently held down while L1 is pressed suppressed.
        self.suppressed_chords.retain(|k| cur.contains(k));
        let passthrough = held
            .iter()
            .filter(|raw| {
                let k = raw.to_ascii_lowercase();
                if matches!(k.as_str(), "l1" | "capture" | "menu") {
                    return false;
                }
                if matches!(k.as_str(), "a" | "b" | "x" | "y")
                    && (l1_held || self.suppressed_chords.contains(&k))
                {
                    return false;
                }
                true
            })
            .cloned()
            .collect();

        self.prev_held = cur;
        (passthrough, actions)
    }
}

struct PresenterEngine {
    config: PresenterConfig,
    timer: TimerRuntime,
    overlay: OverlayTracker,
    l1_laser_held: bool,
    box_drawn_active: bool,
    last_status: String,
    last_status_slot: Option<ChordSlot>,
    rumble_tx: Option<mpsc::UnboundedSender<network::Command>>,
}

impl PresenterEngine {
    fn new(config: PresenterConfig) -> Self {
        Self {
            config,
            timer: TimerRuntime::default(),
            overlay: OverlayTracker::default(),
            l1_laser_held: false,
            box_drawn_active: false,
            last_status: String::new(),
            last_status_slot: None,
            rumble_tx: None,
        }
    }

    fn set_status(&mut self, slot: Option<ChordSlot>, msg: impl Into<String>) {
        self.last_status_slot = slot;
        self.last_status = msg.into();
    }

    fn emit_haptic(&self, pattern: HapticPattern) {
        if let Some(tx) = self.rumble_tx.clone() {
            dispatch_haptic(tx, pattern);
        }
    }

    fn sync_laser(&self) {
        crate::laser_overlay::set_active(self.l1_laser_held);
        crate::laser_overlay::set_box_active(self.box_drawn_active);
    }

    fn release_all(&mut self) {
        self.overlay.reset();
        self.l1_laser_held = false;
        self.box_drawn_active = false;
        crate::laser_overlay::set_box_active(false);
        crate::laser_overlay::set_active(false);
    }

    fn snapshot(&self) -> PresenterSnapshot {
        let now = Instant::now();
        PresenterSnapshot {
            config: self.config.clone(),
            timer_running: self.timer.running,
            remaining_secs: self
                .timer
                .remaining_secs(self.config.timer_duration_mins, now),
            last_status: self.last_status.clone(),
            last_status_slot: self.last_status_slot,
        }
    }

    fn run_play(&mut self, from_beginning: bool) {
        let front = desktop::frontmost_target()
            .map(|t| t.name)
            .unwrap_or_default();
        let app = classify_frontmost_app(&front);
        let action =
            resolve_play_action(app, std::env::consts::OS, from_beginning, &self.config.deck);
        execute_play_action(&action);
        if from_beginning {
            self.timer.reset();
            self.timer.start(Instant::now());
            self.set_status(
                None,
                format!("Started from beginning ({app:?}) · timer started"),
            );
        } else {
            self.set_status(None, format!("Started from current slide ({app:?})"));
        }
    }

    fn execute_slot(&mut self, slot: ChordSlot) {
        match slot {
            ChordSlot::B => self.trigger_l1_b(),
            ChordSlot::A => self.trigger_l1_a(),
            ChordSlot::X => self.trigger_l1_x(),
            ChordSlot::Y => self.trigger_l1_y(),
        }
    }

    /// `L1 + B`: Direct return to Primary Deck without sending pause keys to media players.
    fn trigger_l1_b(&mut self) {
        let deck = self.config.deck.clone();
        match deck.app_kind {
            DeckAppKind::Keynote => {
                if deck.file_path.trim().is_empty() {
                    focus_application("Keynote");
                } else {
                    open_file_with_app("Keynote", &deck.file_path);
                }
                self.set_status(Some(ChordSlot::B), "Returned to Keynote");
            }
            DeckAppKind::PowerPoint => {
                if deck.file_path.trim().is_empty() {
                    focus_application("Microsoft PowerPoint");
                } else {
                    open_file_with_app("Microsoft PowerPoint", &deck.file_path);
                }
                self.set_status(Some(ChordSlot::B), "Returned to PowerPoint");
            }
            DeckAppKind::Browser => {
                if deck.url.trim().is_empty() {
                    if deck.browser == SYSTEM_DEFAULT_BROWSER || deck.browser.trim().is_empty() {
                        self.set_status(Some(ChordSlot::B), "Primary browser URL not set");
                    } else {
                        focus_application(&deck.browser);
                        self.set_status(
                            Some(ChordSlot::B),
                            format!("Returned to {}", deck.browser),
                        );
                    }
                } else {
                    let browser = deck.browser.clone();
                    let url = deck.url.clone();
                    std::thread::spawn(move || focus_or_open_browser_url(&browser, &url));
                    self.set_status(
                        Some(ChordSlot::B),
                        format!("Returned to browser deck ({})", deck.browser),
                    );
                }
            }
        }
    }

    /// `L1 + A`: Play local video in system default player (strict no-op if unset).
    fn trigger_l1_a(&mut self) {
        let path = self.config.video.file_path.trim().to_string();
        if path.is_empty() {
            self.set_status(Some(ChordSlot::A), "L1 + A ignored: no video file selected");
            return;
        }
        let target_path = path.clone();
        run_after_leaving_presentation_fullscreen(move || open_with_default_app(&target_path));
        self.set_status(Some(ChordSlot::A), format!("Opened video: {path}"));
    }

    /// `L1 + X`: Open/reuse web URL in selected browser (strict no-op if unset).
    fn trigger_l1_x(&mut self) {
        let url = self.config.web.url.trim().to_string();
        if url.is_empty() {
            self.set_status(Some(ChordSlot::X), "L1 + X ignored: no URL configured");
            return;
        }
        let browser = self.config.web.browser.clone();
        let target_browser = browser.clone();
        run_after_leaving_presentation_fullscreen(move || {
            focus_or_open_browser_url(&target_browser, &url)
        });
        self.set_status(Some(ChordSlot::X), format!("Opened web demo ({browser})"));
    }

    /// `L1 + Y`: Focus/launch configured local app (strict no-op if unset).
    fn trigger_l1_y(&mut self) {
        let app_name = self.config.app.app_name.trim().to_string();
        if app_name.is_empty() {
            self.set_status(Some(ChordSlot::Y), "L1 + Y ignored: no app selected");
            return;
        }
        let target_app = app_name.clone();
        run_after_leaving_presentation_fullscreen(move || focus_application(&target_app));
        self.set_status(Some(ChordSlot::Y), format!("Switched to app: {app_name}"));
    }
}

fn engine() -> &'static Mutex<PresenterEngine> {
    static ENGINE: OnceLock<Mutex<PresenterEngine>> = OnceLock::new();
    ENGINE.get_or_init(|| Mutex::new(PresenterEngine::new(load_config())))
}

pub fn config_path() -> PathBuf {
    directories::ProjectDirs::from("io", "builderclub", "StadiaWave")
        .map(|d| d.data_dir().join("presenter-pro.json"))
        .unwrap_or_else(|| std::env::temp_dir().join("stadiawave-presenter-pro.json"))
}

pub fn load_config() -> PresenterConfig {
    let path = config_path();
    fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<PresenterConfig>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_config(cfg: &PresenterConfig) -> Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create dir {}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(cfg)?;
    fs::write(&path, json).with_context(|| format!("write {}", path.display()))?;
    if let Ok(mut guard) = engine().lock() {
        guard.config = cfg.clone();
    }
    Ok(())
}

pub fn set_rumble_sender(tx: mpsc::UnboundedSender<network::Command>) {
    if let Ok(mut guard) = engine().lock() {
        guard.rumble_tx = Some(tx);
    }
}

pub fn release() {
    if let Ok(mut guard) = engine().lock() {
        guard.release_all();
    }
}

pub fn snapshot() -> PresenterSnapshot {
    engine().lock().unwrap().snapshot()
}

pub fn trigger_slot_now(slot: ChordSlot) {
    engine().lock().unwrap().execute_slot(slot);
}

pub fn clear_status() {
    if let Ok(mut guard) = engine().lock() {
        guard.last_status.clear();
        guard.last_status_slot = None;
    }
}

pub fn preflight_warm_web(slot: ChordSlot, browser: &str, url: &str) {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        engine()
            .lock()
            .unwrap()
            .set_status(Some(slot), "No URL to warm up");
        return;
    }
    focus_or_open_browser_url(browser, trimmed);
    engine()
        .lock()
        .unwrap()
        .set_status(Some(slot), format!("Warmed URL: {trimmed}"));
}

pub fn timer_toggle() {
    let mut guard = engine().lock().unwrap();
    let now = Instant::now();
    if guard.timer.running {
        guard.timer.pause(now);
        guard.set_status(None, "Timer paused");
    } else {
        guard.timer.start(now);
        guard.set_status(None, "Timer running");
    }
}

pub fn timer_reset() {
    let mut guard = engine().lock().unwrap();
    guard.timer.reset();
    guard.set_status(None, "Timer reset");
}

pub fn is_laser_active() -> bool {
    crate::laser_overlay::is_active()
}

pub fn tick_timer() {
    let mut guard = engine().lock().unwrap();
    let now = Instant::now();
    let cfg = guard.config.clone();
    if let Some(alert) = guard.timer.check_alert(&cfg, now) {
        guard.emit_haptic(alert);
        let msg = match alert {
            HapticPattern::WarnFirst => format!("{} min remaining", cfg.warn_first_mins),
            HapticPattern::WarnFinal => format!("{} min remaining", cfg.warn_final_mins),
            HapticPattern::Overtime => "Overtime!".to_string(),
        };
        guard.set_status(None, msg);
    }
}

/// Overlay filter invoked at 100Hz when `ActiveProfile::PresenterPro` is active.
/// Always enforces the Dual-Track Entitlement Gate; when locked, leaves Basic
/// Remote usable while withholding all Presenter Pro overrides.
pub fn process_overlay_input(
    held: &[String],
    axes: Option<[i32; 4]>,
    ent_ctx: &EntitlementContext,
) -> Vec<String> {
    let policy = EntitlementPolicy::from_env();
    let verdict = evaluate_entitlement(PRESENTER_PRO_SLUG, ent_ctx, &policy, now_unix_secs());
    let mut guard = engine().lock().unwrap();
    if let EntitlementVerdict::Locked { reason, store_url } = verdict {
        guard.release_all();
        if !held.is_empty() {
            guard.set_status(None, format!("{reason} ({store_url})"));
        }
        return held.to_vec();
    }
    let (passthrough, actions) = guard.overlay.step(held, axes, Instant::now());
    for action in actions {
        match action {
            OverlayAction::Slot(slot) => guard.execute_slot(slot),
            OverlayAction::PlayCurrent => guard.run_play(false),
            OverlayAction::PlayFromBeginning => guard.run_play(true),
            OverlayAction::TimerToggle => {
                let now = Instant::now();
                if guard.timer.running {
                    guard.timer.pause(now);
                    guard.set_status(None, "Timer paused");
                } else {
                    guard.timer.start(now);
                    guard.set_status(None, "Timer running");
                }
            }
            OverlayAction::TimerReset => {
                guard.timer.reset();
                guard.set_status(None, "Timer reset");
            }
        }
    }
    guard.l1_laser_held = guard.overlay.l1_laser_held();
    guard.box_drawn_active = guard.overlay.l1_box_held();
    guard.sync_laser();
    if crate::laser_overlay::is_active() || guard.box_drawn_active {
        crate::laser_overlay::sync_position();
    }
    passthrough
}

fn dispatch_haptic(tx: mpsc::UnboundedSender<network::Command>, pattern: HapticPattern) {
    let pulses: &[(u8, u8, u16, u64)] = match pattern {
        HapticPattern::WarnFirst => &[(130, 130, 90, 0), (130, 130, 90, 180)],
        HapticPattern::WarnFinal => &[(170, 170, 90, 0), (170, 170, 90, 170), (170, 170, 90, 170)],
        HapticPattern::Overtime => &[(220, 220, 260, 0)],
    };
    if pulses.len() == 1 {
        let (left, right, duration_ms, _) = pulses[0];
        let _ = tx.send(network::Command::Rumble {
            left,
            right,
            duration_ms,
        });
        return;
    }
    let seq = pulses.to_vec();
    std::thread::spawn(move || {
        for (left, right, duration_ms, gap_ms) in seq {
            if gap_ms > 0 {
                std::thread::sleep(Duration::from_millis(gap_ms));
            }
            let _ = tx.send(network::Command::Rumble {
                left,
                right,
                duration_ms,
            });
        }
    });
}

#[cfg(not(test))]
fn emit_key(code: u16, down: bool, held: &BTreeSet<u16>) {
    desktop::mapping_key(code, down, held);
}

#[cfg(test)]
fn emit_key(_code: u16, _down: bool, _held: &BTreeSet<u16>) {}

fn tap_key(key: &str) {
    tap_shortcut(&[], key);
}

fn tap_shortcut(mods: &[&str], key: &str) {
    let Some(code) = mapping::key_code(key) else {
        return;
    };
    let mut held = BTreeSet::new();
    let mut mod_codes = Vec::with_capacity(mods.len());
    for m in mods {
        if let Some(mc) = mapping::key_code(m) {
            held.insert(mc);
            mod_codes.push(mc);
            emit_key(mc, true, &held);
        }
    }
    emit_key(code, true, &held);
    emit_key(code, false, &held);
    for mc in mod_codes.into_iter().rev() {
        held.remove(&mc);
        emit_key(mc, false, &held);
    }
}

fn execute_play_action(action: &PlayAction) {
    match action {
        PlayAction::Shortcut { mods, key } => tap_shortcut(mods, key),
        PlayAction::CustomShortcut { mods, key } => {
            let mod_refs: Vec<&str> = mods.iter().map(String::as_str).collect();
            tap_shortcut(&mod_refs, key);
        }
        PlayAction::KeynoteFromBeginning => {
            tap_shortcut(&["alt", "cmd"], "p");
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(1));
                tap_key("Home");
            });
        }
    }
}

/// Exit Keynote, PowerPoint, or Browser fullscreen before switching away. Runs
/// the follow-up switch after a short delay on a background thread so the 100Hz
/// USB input loop is never blocked.
fn run_after_leaving_presentation_fullscreen(work: impl FnOnce() + Send + 'static) {
    let front = desktop::frontmost_target()
        .map(|t| t.name)
        .unwrap_or_default();
    let app = classify_frontmost_app(&front);
    if needs_escape_before_app_switch(app) {
        tap_key("Escape");
        let delay_ms = if app == PresentationApp::Browser {
            250
        } else {
            150
        };
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(delay_ms));
            work();
        });
    } else {
        work();
    }
}

/// Open an external URL using the OS shell (zero console window flash on Windows).
pub fn open_external_url(url: &str) {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = ProcessCommand::new("open").arg(trimmed).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        shell_open_windows(trimmed, None);
    }
}

#[cfg(target_os = "windows")]
fn shell_open_windows(target: &str, params: Option<&str>) {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let target_w: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let params_w: Option<Vec<u16>> =
        params.map(|p| p.encode_utf16().chain(std::iter::once(0)).collect());
    // SAFETY: All UTF-16 buffers are null-terminated and live for the duration of `ShellExecuteW`.
    unsafe {
        let _ = ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            target_w.as_ptr(),
            params_w.as_ref().map_or(null(), |v| v.as_ptr()),
            null(),
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(target_os = "windows")]
fn windows_known_exes_for_app(app_name: &str) -> &'static [&'static str] {
    match app_name.trim().to_ascii_lowercase().as_str() {
        "microsoft powerpoint" | "powerpoint" => &["POWERPNT.EXE", "wpp.exe"],
        "microsoft edge" | "edge" => &["msedge.exe"],
        "google chrome" | "chrome" => &["chrome.exe"],
        "firefox" => &["firefox.exe"],
        "brave browser" | "brave" => &["brave.exe"],
        "arc" => &["Arc.exe"],
        "vivaldi" => &["vivaldi.exe"],
        "visual studio code" | "vscode" => &["Code.exe"],
        "cursor" => &["Cursor.exe"],
        "windows terminal" => &["WindowsTerminal.exe"],
        "figma" => &["Figma.exe"],
        "vlc" | "vlc media player" => &["vlc.exe"],
        "obs studio" | "obs" => &["obs64.exe"],
        _ => &[],
    }
}

#[cfg(target_os = "windows")]
fn bring_hwnd_to_front(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, SW_RESTORE,
        SetForegroundWindow, ShowWindow,
    };
    unsafe {
        if IsIconic(hwnd) != 0 {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let fg = GetForegroundWindow();
        let fg_tid = if fg.is_null() {
            0
        } else {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        };
        let target_tid = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        let cur_tid = GetCurrentThreadId();
        let attached_fg =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
        let attached_target = target_tid != 0
            && target_tid != cur_tid
            && target_tid != fg_tid
            && AttachThreadInput(cur_tid, target_tid, 1) != 0;
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached_target {
            let _ = AttachThreadInput(cur_tid, target_tid, 0);
        }
        if attached_fg {
            let _ = AttachThreadInput(cur_tid, fg_tid, 0);
        }
    }
}

#[cfg(target_os = "windows")]
fn find_and_focus_windows_window(exe_names: &[&str], title_substr: Option<&str>) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    };

    struct Search<'a> {
        exe_names: &'a [&'a str],
        title_substr: Option<String>,
        own_pid: u32,
        found: Option<HWND>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        let search = unsafe { &mut *(lparam as *mut Search<'_>) };
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut title_buf = [0u16; 512];
            let title_len = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
            if title_len <= 0 {
                return 1;
            }
            let title = String::from_utf16_lossy(&title_buf[..title_len as usize]);
            if let Some(ref needle) = search.title_substr
                && !title.to_ascii_lowercase().contains(needle)
            {
                return 1;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 || pid == search.own_pid {
                return 1;
            }
            if !search.exe_names.is_empty() {
                let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if handle.is_null() {
                    return 1;
                }
                let mut path_buf = [0u16; 1024];
                let mut path_len = path_buf.len() as u32;
                let ok =
                    QueryFullProcessImageNameW(handle, 0, path_buf.as_mut_ptr(), &mut path_len);
                CloseHandle(handle);
                if ok == 0 || path_len == 0 {
                    return 1;
                }
                let full = String::from_utf16_lossy(&path_buf[..path_len as usize]);
                let Some(exe) = std::path::Path::new(&full)
                    .file_name()
                    .and_then(|s| s.to_str())
                else {
                    return 1;
                };
                if !search.exe_names.iter().any(|c| c.eq_ignore_ascii_case(exe)) {
                    return 1;
                }
            }
            search.found = Some(hwnd);
            0
        }
    }

    let mut search = Search {
        exe_names,
        title_substr: title_substr.map(|s| s.to_ascii_lowercase()),
        own_pid: std::process::id(),
        found: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), (&mut search as *mut Search<'_>) as LPARAM);
    }
    if let Some(hwnd) = search.found {
        bring_hwnd_to_front(hwnd);
        true
    } else {
        false
    }
}

fn focus_application(app_name: &str) {
    let trimmed = app_name.trim();
    if trimmed.is_empty() {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = ProcessCommand::new("open").args(["-a", trimmed]).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let exes = windows_known_exes_for_app(trimmed);
        if !exes.is_empty() && find_and_focus_windows_window(exes, None) {
            return;
        }
        if exes.is_empty() && find_and_focus_windows_window(&[], Some(trimmed)) {
            return;
        }
        if let Some((_, _bexes, paths)) = windows_browser_candidates()
            .into_iter()
            .find(|(name, _, _)| name.eq_ignore_ascii_case(trimmed))
            && let Some(exe) = paths.first()
        {
            shell_open_windows(&exe.to_string_lossy(), None);
            return;
        }
        if let Some(shortcut) = windows_start_menu_apps()
            .into_iter()
            .find_map(|(k, p)| k.eq_ignore_ascii_case(trimmed).then_some(p))
        {
            shell_open_windows(&shortcut.to_string_lossy(), None);
            return;
        }
        if trimmed.eq_ignore_ascii_case("Microsoft PowerPoint") {
            shell_open_windows("POWERPNT.EXE", None);
        } else {
            shell_open_windows(trimmed, None);
        }
    }
}

fn open_file_with_app(app_name: &str, file_path: &str) {
    let path = file_path.trim();
    if path.is_empty() {
        focus_application(app_name);
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = ProcessCommand::new("open")
            .args(["-a", app_name, path])
            .spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let exes = windows_known_exes_for_app(app_name);
        if let Some(stem) = std::path::Path::new(path)
            .file_stem()
            .and_then(|s| s.to_str())
            && !stem.is_empty()
            && find_and_focus_windows_window(exes, Some(stem))
        {
            return;
        }
        shell_open_windows(path, None);
    }
}

fn open_with_default_app(file_path: &str) {
    let path = file_path.trim();
    if path.is_empty() {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = ProcessCommand::new("open").arg(path).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        shell_open_windows(path, None);
    }
}

/// On macOS, tries to focus an existing matching tab via AppleScript.
/// On Windows, tries to raise an existing matching browser window (e.g. Google Slides / Figma)
/// before launching the selected browser executable via `ShellExecuteW`.
fn focus_or_open_browser_url(browser: &str, url: &str) {
    let url = url.trim();
    if url.is_empty() {
        return;
    }
    let browser = browser.trim();
    #[cfg(target_os = "macos")]
    {
        if try_reuse_macos_browser_tab(browser, url) {
            return;
        }
        let mut cmd = ProcessCommand::new("open");
        if !browser.is_empty() && browser != SYSTEM_DEFAULT_BROWSER {
            cmd.args(["-a", browser]);
        }
        cmd.arg(url);
        let _ = cmd.spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let candidates = windows_browser_candidates();
        let selected = if !browser.is_empty() && browser != SYSTEM_DEFAULT_BROWSER {
            candidates
                .iter()
                .find(|(name, _, _)| name.eq_ignore_ascii_case(browser))
        } else {
            None
        };
        let all_exes: Vec<&str> = candidates
            .iter()
            .flat_map(|(_, exes, _)| exes.iter().copied())
            .collect();
        let match_exes: &[&str] = selected.map_or(&all_exes, |(_, exes, _)| exes);
        if let Some(hint) = browser_window_title_hint(url)
            && find_and_focus_windows_window(match_exes, Some(hint))
        {
            return;
        }
        if let Some((_, _, paths)) = selected
            && let Some(exe) = paths.first()
        {
            shell_open_windows(&exe.to_string_lossy(), Some(url));
            return;
        }
        shell_open_windows(url, None);
    }
}

/// Normalize a URL into a stable substring for matching an already-open
/// browser tab across slide transitions and `/edit` ↔ `/present` modes.
#[allow(dead_code)]
pub fn browser_tab_match_key(url: &str) -> String {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    let no_scheme = if lower.starts_with("https://") {
        &trimmed["https://".len()..]
    } else if lower.starts_with("http://") {
        &trimmed["http://".len()..]
    } else {
        trimmed
    };
    let no_frag = no_scheme.split('#').next().unwrap_or("");
    let no_query = no_frag.split('?').next().unwrap_or("");
    let no_query_lower = no_query.to_ascii_lowercase();

    for prefix in [
        "docs.google.com/presentation/d/",
        "docs.google.com/document/d/",
        "docs.google.com/spreadsheets/d/",
        "docs.google.com/forms/d/",
    ] {
        if no_query_lower.starts_with(prefix) {
            let segs: Vec<&str> = no_query.split('/').collect();
            if segs.len() >= 4 && segs[..4].iter().all(|s| !s.is_empty()) {
                return segs[..4].join("/");
            }
        }
    }

    let figma_candidate = if no_query_lower.starts_with("www.") {
        &no_query["www.".len()..]
    } else {
        no_query
    };
    let figma_lower = figma_candidate.to_ascii_lowercase();
    for prefix in [
        "figma.com/slides/",
        "figma.com/deck/",
        "figma.com/proto/",
        "figma.com/design/",
        "figma.com/file/",
    ] {
        if figma_lower.starts_with(prefix) {
            let segs: Vec<&str> = figma_candidate.split('/').collect();
            if segs.len() >= 3 && segs[..3].iter().all(|s| !s.is_empty()) {
                return segs[..3].join("/");
            }
        }
    }

    no_frag.trim_end_matches('/').to_string()
}

#[cfg(target_os = "macos")]
fn try_reuse_macos_browser_tab(browser: &str, url: &str) -> bool {
    let raw_key = browser_tab_match_key(url);
    let escaped = raw_key.replace('\\', "\\\\").replace('"', "\\\"");
    if escaped.is_empty() {
        return false;
    }
    const CANDIDATES: &[&str] = &[
        "Google Chrome",
        "Arc",
        "Safari",
        "Microsoft Edge",
        "Brave Browser",
        "Vivaldi",
    ];
    let targets: &[&str] = if browser.is_empty() || browser == SYSTEM_DEFAULT_BROWSER {
        CANDIDATES
    } else {
        std::slice::from_ref(&browser)
    };
    for &target in targets {
        let script = match target {
            "Google Chrome" | "Arc" | "Microsoft Edge" | "Brave Browser" | "Vivaldi" => format!(
                r#"
if application "{target}" is not running then return "missing"
tell application "{target}"
    repeat with w in windows
        set i to 0
        repeat with t in tabs of w
            set i to i + 1
            if URL of t contains "{escaped}" then
                set active tab index of w to i
                set targetTitle to title of w
                set index of w to 1
                activate
                try
                    tell application "System Events"
                        tell process "{target}"
                            set frontmost to true
                            perform action "AXRaise" of (first window whose name is targetTitle)
                        end tell
                    end tell
                end try
                return "found"
            end if
        end repeat
    end repeat
end tell
return "missing"
"#
            ),
            "Safari" => format!(
                r#"
if application "Safari" is not running then return "missing"
tell application "Safari"
    repeat with w in windows
        repeat with t in tabs of w
            if URL of t contains "{escaped}" then
                set current tab of w to t
                set targetTitle to name of w
                set index of w to 1
                activate
                try
                    tell application "System Events"
                        tell process "Safari"
                            set frontmost to true
                            perform action "AXRaise" of (first window whose name is targetTitle)
                        end tell
                    end tell
                end try
                return "found"
            end if
        end repeat
    end repeat
end tell
return "missing"
"#
            ),
            _ => continue,
        };
        match ProcessCommand::new("osascript")
            .args(["-e", &script])
            .output()
        {
            Ok(o) if o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "found" => {
                return true;
            }
            Ok(o) if !o.status.success() => {
                let stderr = String::from_utf8_lossy(&o.stderr);
                if !stderr.trim().is_empty() {
                    log::warn!(
                        "Browser tab reuse AppleScript for {target} failed: {}",
                        stderr.trim()
                    );
                }
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_presentation_apps_across_platforms() {
        assert_eq!(classify_frontmost_app("Keynote"), PresentationApp::Keynote);
        assert_eq!(
            classify_frontmost_app("com.apple.iWork.Keynote"),
            PresentationApp::Keynote
        );
        assert_eq!(
            classify_frontmost_app("Microsoft PowerPoint"),
            PresentationApp::PowerPoint
        );
        assert_eq!(
            classify_frontmost_app("POWERPNT.EXE"),
            PresentationApp::PowerPoint
        );
        assert_eq!(
            classify_frontmost_app("Google Chrome"),
            PresentationApp::Browser
        );
        assert_eq!(classify_frontmost_app("Arc"), PresentationApp::Browser);
        assert_eq!(classify_frontmost_app("Cursor"), PresentationApp::Other);
    }

    #[test]
    fn resolves_shortcuts_including_google_slides_and_custom() {
        let deck_fs = DeckSlotConfig::default();
        assert_eq!(
            resolve_play_action(PresentationApp::PowerPoint, "macos", true, &deck_fs),
            PlayAction::Shortcut {
                mods: vec!["cmd", "shift"],
                key: "Enter",
            }
        );
        assert_eq!(
            resolve_play_action(PresentationApp::PowerPoint, "macos", false, &deck_fs),
            PlayAction::Shortcut {
                mods: vec!["cmd"],
                key: "Enter",
            }
        );
        assert_eq!(
            resolve_play_action(PresentationApp::PowerPoint, "windows", true, &deck_fs),
            PlayAction::Shortcut {
                mods: vec![],
                key: "F5",
            }
        );
        assert_eq!(
            resolve_play_action(PresentationApp::Keynote, "macos", true, &deck_fs),
            PlayAction::KeynoteFromBeginning
        );
        assert_eq!(
            resolve_play_action(PresentationApp::Keynote, "macos", false, &deck_fs),
            PlayAction::Shortcut {
                mods: vec!["alt", "cmd"],
                key: "p",
            }
        );
        assert_eq!(
            resolve_play_action(PresentationApp::Browser, "macos", false, &deck_fs),
            PlayAction::Shortcut {
                mods: vec!["ctrl", "cmd"],
                key: "f",
            }
        );

        let deck_gs = DeckSlotConfig {
            app_kind: DeckAppKind::Browser,
            shortcut_preset: BrowserShortcutPreset::GoogleSlides,
            ..Default::default()
        };
        assert_eq!(
            resolve_play_action(PresentationApp::Browser, "macos", false, &deck_gs),
            PlayAction::Shortcut {
                mods: vec!["cmd", "shift"],
                key: "Enter",
            }
        );
        assert_eq!(
            resolve_play_action(PresentationApp::Browser, "windows", false, &deck_gs),
            PlayAction::Shortcut {
                mods: vec!["ctrl"],
                key: "F5",
            }
        );

        let deck_custom = DeckSlotConfig {
            app_kind: DeckAppKind::Browser,
            shortcut_preset: BrowserShortcutPreset::Custom,
            custom_mods: vec!["alt".into()],
            custom_key: "p".into(),
            ..Default::default()
        };
        assert_eq!(
            resolve_play_action(PresentationApp::Browser, "macos", false, &deck_custom),
            PlayAction::CustomShortcut {
                mods: vec!["alt".into()],
                key: "p".into(),
            }
        );
    }

    #[test]
    fn overlay_passes_basic_keys_and_blocks_l1_chords_even_on_early_release() {
        let mut tracker = OverlayTracker::default();
        let t0 = Instant::now();

        // Basic keys pass right through
        let (pass, acts) = tracker.step(&["dpad_left".into(), "b".into()], None, t0);
        assert_eq!(pass, vec!["dpad_left", "b"]);
        assert!(acts.is_empty());

        // Neutral frame
        tracker.step(&[], None, t0 + Duration::from_millis(20));

        // L1 + B triggers slot B and strips BOTH L1 and B
        let (pass, acts) = tracker.step(
            &["l1".into(), "b".into()],
            None,
            t0 + Duration::from_millis(40),
        );
        assert!(pass.is_empty());
        assert_eq!(acts, vec![OverlayAction::Slot(ChordSlot::B)]);

        // Releasing L1 before B must NOT leak a stray B (Esc) to Basic Remote
        let (pass, acts) = tracker.step(&["b".into()], None, t0 + Duration::from_millis(60));
        assert!(pass.is_empty());
        assert!(acts.is_empty());

        // Release B -> back to neutral
        let (pass, _) = tracker.step(&[], None, t0 + Duration::from_millis(80));
        assert!(pass.is_empty());

        // Capture short press
        let (pass, acts) = tracker.step(&["capture".into()], None, t0 + Duration::from_millis(100));
        assert!(pass.is_empty());
        assert!(acts.is_empty());
        let (pass, acts) = tracker.step(&[], None, t0 + Duration::from_millis(200));
        assert!(pass.is_empty());
        assert_eq!(acts, vec![OverlayAction::PlayCurrent]);

        // Options stays in Basic Remote (e.g. Cmd+, app settings)
        let (pass, acts) = tracker.step(&["options".into()], None, t0 + Duration::from_millis(250));
        assert_eq!(pass, vec!["options"]);
        assert!(acts.is_empty());
        tracker.step(&[], None, t0 + Duration::from_millis(270));

        // Menu long press resets timer
        let (pass, acts) = tracker.step(&["menu".into()], None, t0 + Duration::from_millis(300));
        assert!(pass.is_empty());
        assert!(acts.is_empty());
        let (pass, acts) = tracker.step(&["menu".into()], None, t0 + Duration::from_millis(800));
        assert!(pass.is_empty());
        assert_eq!(acts, vec![OverlayAction::TimerReset]);
        let (_, acts) = tracker.step(&[], None, t0 + Duration::from_millis(850));
        assert!(acts.is_empty());

        // Menu short press toggles timer
        let (pass, acts) = tracker.step(&["menu".into()], None, t0 + Duration::from_millis(900));
        assert!(pass.is_empty());
        assert!(acts.is_empty());
        let (pass, acts) = tracker.step(&[], None, t0 + Duration::from_millis(1000));
        assert!(pass.is_empty());
        assert_eq!(acts, vec![OverlayAction::TimerToggle]);

        // Standalone L3 stays in Basic Remote untouched
        let (pass, acts) = tracker.step(&["l3".into()], None, t0 + Duration::from_millis(1050));
        assert_eq!(pass, vec!["l3"]);
        assert!(acts.is_empty());
        tracker.step(&[], None, t0 + Duration::from_millis(1100));

        // Holding L1 alone activates laser; firing L1+B hides laser until next L1 press
        let (pass, acts) = tracker.step(&["l1".into()], None, t0 + Duration::from_millis(1150));
        assert!(pass.is_empty());
        assert!(acts.is_empty());
        assert!(tracker.l1_laser_held());
        let (pass, acts) = tracker.step(
            &["l1".into(), "b".into()],
            None,
            t0 + Duration::from_millis(1200),
        );
        assert!(pass.is_empty());
        assert_eq!(acts, vec![OverlayAction::Slot(ChordSlot::B)]);
        assert!(!tracker.l1_laser_held());
        tracker.step(&[], None, t0 + Duration::from_millis(1250));
        assert!(!tracker.l1_laser_held());
    }

    #[test]
    fn unconfigured_video_and_app_slots_are_no_ops() {
        let mut eng = PresenterEngine::new(PresenterConfig::default());
        eng.trigger_l1_a();
        assert!(eng.last_status.contains("ignored"));
        assert_eq!(eng.last_status_slot, Some(ChordSlot::A));

        eng.trigger_l1_y();
        assert!(eng.last_status.contains("ignored"));
        assert_eq!(eng.last_status_slot, Some(ChordSlot::Y));

        eng.set_status(Some(ChordSlot::A), "Opened video: /tmp/demo.mp4");
        assert_eq!(eng.snapshot().last_status_slot, Some(ChordSlot::A));
        eng.set_status(None, "Timer paused");
        assert_eq!(eng.snapshot().last_status_slot, None);
    }

    #[test]
    fn exits_presentation_fullscreen_before_switching_apps() {
        assert!(needs_escape_before_app_switch(PresentationApp::Keynote));
        assert!(needs_escape_before_app_switch(PresentationApp::PowerPoint));
        assert!(needs_escape_before_app_switch(PresentationApp::Browser));
        assert!(!needs_escape_before_app_switch(PresentationApp::Other));
    }

    #[test]
    fn l1_x_quick_tap_opens_web_while_drag_or_hold_draws_highlight_box() {
        let mut tracker = OverlayTracker::default();
        let t0 = Instant::now();

        // 1. Quick tap L1 + X (80ms, neutral stick) -> fires Web Demo slot on X release
        let (pass, acts) = tracker.step(&["l1".into()], Some([0, 0, 0, 0]), t0);
        assert!(pass.is_empty());
        assert!(acts.is_empty());
        let (pass, acts) = tracker.step(
            &["l1".into(), "x".into()],
            Some([0, 0, 0, 0]),
            t0 + Duration::from_millis(20),
        );
        assert!(pass.is_empty());
        assert!(acts.is_empty());
        assert!(!tracker.l1_box_held());
        let (pass, acts) = tracker.step(
            &["l1".into()],
            Some([0, 0, 0, 0]),
            t0 + Duration::from_millis(100),
        );
        assert!(pass.is_empty());
        assert_eq!(acts, vec![OverlayAction::Slot(ChordSlot::X)]);
        assert!(!tracker.l1_laser_held());
        tracker.step(&[], Some([0, 0, 0, 0]), t0 + Duration::from_millis(120));

        // 2. Quick tap L1 + X where L1 releases slightly before X -> fires Slot X and suppresses X
        tracker.step(
            &["l1".into(), "x".into()],
            Some([0, 0, 0, 0]),
            t0 + Duration::from_millis(200),
        );
        let (pass, acts) = tracker.step(
            &["x".into()],
            Some([0, 0, 0, 0]),
            t0 + Duration::from_millis(280),
        );
        assert!(pass.is_empty());
        assert_eq!(acts, vec![OverlayAction::Slot(ChordSlot::X)]);
        let (pass, acts) = tracker.step(&[], Some([0, 0, 0, 0]), t0 + Duration::from_millis(320));
        assert!(pass.is_empty());
        assert!(acts.is_empty());

        // 3. L1 + Left Stick + X -> immediately enters highlight box mode without firing Slot X
        tracker.step(
            &["l1".into()],
            Some([0, 0, 0, 0]),
            t0 + Duration::from_millis(400),
        );
        let (pass, acts) = tracker.step(
            &["l1".into(), "x".into()],
            Some([16000, 0, 0, 0]),
            t0 + Duration::from_millis(420),
        );
        assert!(pass.is_empty());
        assert!(acts.is_empty());
        assert!(tracker.l1_box_held());
        assert!(tracker.l1_laser_held());
        // Releasing X clears the highlight box, keeps laser dot active, does NOT open Web Demo
        let (pass, acts) = tracker.step(
            &["l1".into()],
            Some([0, 0, 0, 0]),
            t0 + Duration::from_millis(480),
        );
        assert!(pass.is_empty());
        assert!(acts.is_empty());
        assert!(!tracker.l1_box_held());
        assert!(tracker.l1_laser_held());
        tracker.step(&[], Some([0, 0, 0, 0]), t0 + Duration::from_millis(500));

        // 4. Holding L1 + X >= 220ms with stationary stick -> enters highlight box mode
        tracker.step(
            &["l1".into(), "x".into()],
            Some([0, 0, 0, 0]),
            t0 + Duration::from_millis(600),
        );
        assert!(!tracker.l1_box_held());
        let (pass, acts) = tracker.step(
            &["l1".into(), "x".into()],
            Some([0, 0, 0, 0]),
            t0 + Duration::from_millis(830),
        );
        assert!(pass.is_empty());
        assert!(acts.is_empty());
        assert!(tracker.l1_box_held());
        let (pass, acts) = tracker.step(
            &["l1".into()],
            Some([0, 0, 0, 0]),
            t0 + Duration::from_millis(900),
        );
        assert!(pass.is_empty());
        assert!(acts.is_empty());
        assert!(!tracker.l1_box_held());
        assert!(tracker.l1_laser_held());
    }

    #[test]
    fn normalizes_browser_tab_match_keys_for_google_slides_and_generic_urls() {
        let edit_url =
            "https://docs.google.com/presentation/d/1AbCdEfG_123/edit?usp=sharing#slide=id.p";
        let present_url =
            "https://docs.google.com/presentation/d/1AbCdEfG_123/present#slide=id.g99";
        assert_eq!(
            browser_tab_match_key(edit_url),
            "docs.google.com/presentation/d/1AbCdEfG_123"
        );
        assert!(present_url.contains(&browser_tab_match_key(edit_url)));

        assert_eq!(
            browser_tab_match_key("https://www.figma.com/slides/XYZ987/Pitch-Deck?node-id=1-2"),
            "figma.com/slides/XYZ987"
        );
        assert_eq!(
            browser_tab_match_key("https://www.youtube.com/watch?v=dQw4w9WgXcQ#t=10"),
            "www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
        assert_eq!(
            browser_tab_match_key("http://builderclub.io/demo/#section"),
            "builderclub.io/demo"
        );
    }

    #[test]
    fn windows_helpers_build_filters_hints_and_skip_noisy_shortcuts() {
        let filter = String::from_utf16_lossy(&build_windows_file_filter(&["pptx", ".mp4"]));
        assert_eq!(filter, "Supported Files\0*.pptx;*.mp4\0All Files\0*.*\0\0");
        let empty = String::from_utf16_lossy(&build_windows_file_filter(&[]));
        assert_eq!(empty, "All Files\0*.*\0\0");

        assert!(is_noisy_start_menu_shortcut("Uninstall VLC"));
        assert!(is_noisy_start_menu_shortcut("Git README"));
        assert!(!is_noisy_start_menu_shortcut("Visual Studio Code"));
        assert!(!is_noisy_start_menu_shortcut("PowerPoint"));

        assert_eq!(
            browser_window_title_hint("https://docs.google.com/presentation/d/abc/edit"),
            Some("Google Slides")
        );
        assert_eq!(
            browser_window_title_hint("https://www.figma.com/slides/xyz/Deck"),
            Some("Figma")
        );
        assert_eq!(browser_window_title_hint("https://builderclub.io"), None);

        assert_eq!(
            classify_frontmost_app("wpp.exe"),
            PresentationApp::PowerPoint
        );
        assert_eq!(
            classify_frontmost_app("msedge.exe"),
            PresentationApp::Browser
        );
    }

    #[test]
    fn timer_fires_three_stage_haptic_alerts() {
        let cfg = PresenterConfig {
            timer_duration_mins: 10,
            warn_first_mins: 5,
            warn_final_mins: 1,
            ..Default::default()
        };
        let t0 = Instant::now();
        let mut timer = TimerRuntime::default();
        timer.start(t0);

        assert_eq!(timer.check_alert(&cfg, t0 + Duration::from_secs(60)), None);
        assert_eq!(
            timer.check_alert(&cfg, t0 + Duration::from_secs(5 * 60)),
            Some(HapticPattern::WarnFirst)
        );
        assert_eq!(
            timer.check_alert(&cfg, t0 + Duration::from_secs(5 * 60 + 10)),
            None
        );
        assert_eq!(
            timer.check_alert(&cfg, t0 + Duration::from_secs(9 * 60)),
            Some(HapticPattern::WarnFinal)
        );
        assert_eq!(
            timer.check_alert(&cfg, t0 + Duration::from_secs(10 * 60)),
            Some(HapticPattern::Overtime)
        );
        assert_eq!(
            timer.check_alert(&cfg, t0 + Duration::from_secs(10 * 60 + 30)),
            None
        );
        assert_eq!(
            timer.check_alert(&cfg, t0 + Duration::from_secs(11 * 60)),
            Some(HapticPattern::Overtime)
        );
    }
}
