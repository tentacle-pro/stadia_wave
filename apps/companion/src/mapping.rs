use crate::{desktop, network::ViewState};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use wave_behavior::{Conflict, Definition, EventKind, Frame, LEGACY, Output, Prepared, Runtime};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shortcut {
    pub key: String,
    pub modifiers: Vec<String>,
}

impl Shortcut {
    pub fn label(&self) -> String {
        if self.key == "Enter" && self.modifiers.len() == 1 && self.modifiers[0] == "shift" {
            return crate::i18n::t("mapping.key_shift_enter").to_string();
        }
        if cfg!(target_os = "windows") {
            let key = self
                .key
                .strip_prefix("Key")
                .or_else(|| self.key.strip_prefix("Digit"))
                .unwrap_or(&self.key);
            let mut label = self
                .modifiers
                .iter()
                .map(|modifier| match modifier.as_str() {
                    "cmd" => "Win",
                    "alt" => "Alt",
                    "ctrl" => "Ctrl",
                    "shift" => "Shift",
                    other => other,
                })
                .collect::<Vec<_>>();
            label.push(match key {
                "ArrowLeft" => "←",
                "ArrowRight" => "→",
                "ArrowUp" => "↑",
                "ArrowDown" => "↓",
                "Escape" => "Esc",
                _ => key,
            });
            return label.join(" + ");
        }
        let prefix = self
            .modifiers
            .iter()
            .map(|s| match s.as_str() {
                "cmd" => "⌘",
                "ctrl" => "⌃",
                "alt" => "⌥",
                "shift" => "⇧",
                _ => "",
            })
            .collect::<String>();
        let key = match self.key.as_str() {
            "cmd" => "⌘",
            "ctrl" => "⌃",
            "alt" => "⌥",
            "shift" => "⇧",
            "ArrowLeft" => "←",
            "ArrowRight" => "→",
            "ArrowUp" => "↑",
            "ArrowDown" => "↓",
            "Space" => crate::i18n::t("mapping.key_space"),
            "Enter" => "↩",
            "Escape" => "Esc",
            #[cfg(target_os = "macos")]
            "Backspace" => crate::i18n::t("mapping.key_mac_delete"),
            #[cfg(not(target_os = "macos"))]
            "Backspace" => "⌫",
            "Delete" => crate::i18n::t("mapping.key_forward_delete"),
            key => key
                .strip_prefix("Key")
                .or_else(|| key.strip_prefix("Digit"))
                .unwrap_or(key),
        };
        format!("{prefix}{key}")
    }
    fn keys(&self) -> Vec<u16> {
        self.modifiers
            .iter()
            .filter_map(|key| key_code(key))
            .chain(key_code(&self.key))
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    None,
    Shortcut(Shortcut),
    Hold(Shortcut),
    AppSwitcher,
    MouseHold,
    RightMouseHold,
    Pointer,
    Scroll,
    Faster,
    Slower,
}
impl Action {
    pub fn label(&self) -> String {
        match self {
            Self::None => crate::i18n::t("mapping.label.none").into(),
            Self::Shortcut(s) => s.label(),
            Self::Hold(s) => crate::i18n::tf("mapping.label.hold", &[("key", &s.label())]),
            Self::AppSwitcher => crate::i18n::t(if cfg!(target_os = "windows") {
                "mapping.label.window_switcher"
            } else {
                "mapping.label.app_switcher"
            })
            .into(),
            Self::MouseHold => crate::i18n::t("mapping.label.mouse_left").into(),
            Self::RightMouseHold => crate::i18n::t("mapping.label.mouse_right").into(),
            Self::Pointer => crate::i18n::t("mapping.label.pointer").into(),
            Self::Scroll => crate::i18n::t("mapping.label.scroll").into(),
            Self::Faster => crate::i18n::t("mapping.label.faster").into(),
            Self::Slower => crate::i18n::t("mapping.label.slower").into(),
        }
    }
}

pub fn input_label(id: &str) -> &'static str {
    match id {
        "left_stick" => crate::i18n::t("mapping.input.left_stick"),
        "right_stick" => crate::i18n::t("mapping.input.right_stick"),
        "l3" => crate::i18n::t("mapping.input.l3"),
        "r3" => crate::i18n::t("mapping.input.r3"),
        "dpad_left" => crate::i18n::t("mapping.input.dpad_left"),
        "dpad_right" => crate::i18n::t("mapping.input.dpad_right"),
        "dpad_up" => crate::i18n::t("mapping.input.dpad_up"),
        "dpad_down" => crate::i18n::t("mapping.input.dpad_down"),
        _ => INPUTS
            .iter()
            .find(|(k, _)| *k == id)
            .map(|(_, label)| *label)
            .unwrap_or_else(|| crate::i18n::t("mapping.input_fallback")),
    }
}

pub const INPUTS: &[(&str, &str)] = &[
    ("l1", "L1"),
    ("r1", "R1"),
    ("l2", "L2"),
    ("r2", "R2"),
    ("left_stick", "左摇杆 · 推动"),
    ("right_stick", "右摇杆 · 推动"),
    ("l3", "L3 · 按下"),
    ("r3", "R3 · 按下"),
    ("dpad_left", "十字键 ←"),
    ("dpad_right", "十字键 →"),
    ("dpad_up", "十字键 ↑"),
    ("dpad_down", "十字键 ↓"),
    ("a", "A"),
    ("b", "B"),
    ("x", "X"),
    ("y", "Y"),
    ("options", "Options"),
    ("menu", "Menu"),
    ("capture", "Capture"),
];

#[derive(Clone, Copy)]
pub(crate) enum RemoteAction {
    RightClick(&'static str),
    Key(&'static str, u16, &'static [u16]),
}

impl RemoteAction {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::RightClick(label) | Self::Key(label, ..) => label,
        }
    }
}

struct R1Shortcut {
    id: &'static str,
    input: &'static str,
    mac: Option<RemoteAction>,
    windows: Option<RemoteAction>,
    windows_opt_in: bool,
}

const R1_STICK_ACTIVATE: i32 = 22_000;
const R1_STICK_REARM: i32 = 11_000;

const R1_SHORTCUTS: &[R1Shortcut] = &[
    R1Shortcut {
        id: "x",
        input: "X",
        mac: Some(RemoteAction::RightClick("mapping.label.mouse_right")),
        windows: Some(RemoteAction::RightClick("mapping.label.mouse_right")),
        windows_opt_in: false,
    },
    R1Shortcut {
        id: "y",
        input: "Y",
        mac: Some(RemoteAction::Key("mapping.r1_forward_delete", 117, &[])),
        windows: Some(RemoteAction::Key("mapping.r1_windows_delete", 117, &[])),
        windows_opt_in: false,
    },
    R1Shortcut {
        id: "a",
        input: "A",
        mac: Some(RemoteAction::Key("mapping.r1_enter", 36, &[])),
        windows: Some(RemoteAction::Key("mapping.r1_enter", 36, &[])),
        windows_opt_in: false,
    },
    R1Shortcut {
        id: "b",
        input: "B",
        mac: Some(RemoteAction::Key("mapping.r1_quit_app", 12, &[55])),
        windows: Some(RemoteAction::Key("mapping.r1_close_window", 118, &[58])),
        windows_opt_in: true,
    },
    R1Shortcut {
        id: "dpad_left",
        input: "dpad_left",
        mac: Some(RemoteAction::Key("mapping.r1_previous_tab", 33, &[55, 56])),
        windows: Some(RemoteAction::Key("mapping.r1_previous_tab", 48, &[59, 56])),
        windows_opt_in: false,
    },
    R1Shortcut {
        id: "dpad_up",
        input: "dpad_up",
        mac: Some(RemoteAction::Key("mapping.r1_previous_tab", 33, &[55, 56])),
        windows: Some(RemoteAction::Key("mapping.r1_previous_tab", 48, &[59, 56])),
        windows_opt_in: false,
    },
    R1Shortcut {
        id: "dpad_right",
        input: "dpad_right",
        mac: Some(RemoteAction::Key("mapping.r1_next_tab", 30, &[55, 56])),
        windows: Some(RemoteAction::Key("mapping.r1_next_tab", 48, &[59])),
        windows_opt_in: false,
    },
    R1Shortcut {
        id: "dpad_down",
        input: "dpad_down",
        mac: Some(RemoteAction::Key("mapping.r1_next_tab", 30, &[55, 56])),
        windows: Some(RemoteAction::Key("mapping.r1_next_tab", 48, &[59])),
        windows_opt_in: false,
    },
    R1Shortcut {
        id: "stick_left",
        input: "mapping.r1_stick_left",
        mac: Some(RemoteAction::Key("mapping.r1_previous_desktop", 123, &[59])),
        windows: Some(RemoteAction::Key(
            "mapping.r1_previous_desktop",
            123,
            &[55, 59],
        )),
        windows_opt_in: false,
    },
    R1Shortcut {
        id: "stick_right",
        input: "mapping.r1_stick_right",
        mac: Some(RemoteAction::Key("mapping.r1_next_desktop", 124, &[59])),
        windows: Some(RemoteAction::Key("mapping.r1_next_desktop", 124, &[55, 59])),
        windows_opt_in: false,
    },
    R1Shortcut {
        id: "stick_up",
        input: "mapping.r1_stick_up",
        mac: Some(RemoteAction::Key("mapping.r1_mission_control", 126, &[59])),
        windows: Some(RemoteAction::Key("mapping.r1_task_view", 48, &[55])),
        windows_opt_in: false,
    },
    R1Shortcut {
        id: "stick_down",
        input: "mapping.r1_stick_down",
        mac: Some(RemoteAction::Key("mapping.r1_show_desktop", 103, &[])),
        windows: Some(RemoteAction::Key("mapping.r1_toggle_desktop", 2, &[55])),
        windows_opt_in: false,
    },
    R1Shortcut {
        id: "left_stick_left",
        input: "mapping.r1_left_stick_left",
        mac: None,
        windows: Some(RemoteAction::Key("mapping.r1_snap_left", 123, &[55])),
        windows_opt_in: true,
    },
    R1Shortcut {
        id: "left_stick_right",
        input: "mapping.r1_left_stick_right",
        mac: None,
        windows: Some(RemoteAction::Key("mapping.r1_snap_right", 124, &[55])),
        windows_opt_in: true,
    },
    R1Shortcut {
        id: "l3",
        input: "L3",
        mac: None,
        windows: Some(RemoteAction::Key("mapping.r1_copy", 8, &[59])),
        windows_opt_in: true,
    },
    R1Shortcut {
        id: "r3",
        input: "R3",
        mac: None,
        windows: Some(RemoteAction::Key("mapping.r1_paste", 9, &[59])),
        windows_opt_in: true,
    },
];

fn platform_r1_shortcuts(
    windows: bool,
) -> impl Iterator<Item = (&'static R1Shortcut, RemoteAction)> {
    R1_SHORTCUTS.iter().filter_map(move |shortcut| {
        let action = if windows {
            shortcut.windows
        } else {
            shortcut.mac
        };
        action.map(|action| (shortcut, action))
    })
}

pub(crate) fn r1_shortcuts() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    platform_r1_shortcuts(cfg!(target_os = "windows"))
        .map(|(shortcut, action)| (shortcut.id, shortcut.input, action.label()))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub disabled_r1_shortcuts: BTreeSet<String>,
    pub bindings: BTreeMap<String, Action>,
    pub deadzone: f64,
    pub speed: f64,
    pub scroll_speed: f64,
    pub reverse_scroll: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self::platform_default(cfg!(target_os = "windows"))
    }
}

impl Config {
    fn platform_default(windows: bool) -> Self {
        let mut bindings = BTreeMap::new();
        for (input, action) in [
            ("l1", Action::AppSwitcher),
            (
                "options",
                Action::Shortcut(Shortcut {
                    key: "Comma".into(),
                    modifiers: vec!["cmd".into()],
                }),
            ),
            ("x", Action::MouseHold),
            (
                "y",
                Action::Shortcut(Shortcut {
                    key: "Backspace".into(),
                    modifiers: vec![],
                }),
            ),
            (
                "a",
                Action::Shortcut(Shortcut {
                    key: "Enter".into(),
                    modifiers: vec!["shift".into()],
                }),
            ),
            (
                "b",
                Action::Shortcut(Shortcut {
                    key: "Escape".into(),
                    modifiers: vec![],
                }),
            ),
            ("left_stick", Action::Pointer),
            ("right_stick", Action::Scroll),
            ("l2", Action::Faster),
            ("r2", Action::Slower),
            (
                "dpad_up",
                Action::Shortcut(Shortcut {
                    key: "ArrowUp".into(),
                    modifiers: vec![],
                }),
            ),
            (
                "dpad_down",
                Action::Shortcut(Shortcut {
                    key: "ArrowDown".into(),
                    modifiers: vec![],
                }),
            ),
            (
                "dpad_left",
                Action::Shortcut(Shortcut {
                    key: "ArrowLeft".into(),
                    modifiers: vec![],
                }),
            ),
            (
                "dpad_right",
                Action::Shortcut(Shortcut {
                    key: "ArrowRight".into(),
                    modifiers: vec![],
                }),
            ),
        ] {
            bindings.insert(input.into(), action);
        }
        if windows {
            for (input, key, modifiers) in [
                ("options", "KeyI", vec!["cmd".into()]),
                ("menu", "KeyE", vec!["cmd".into()]),
                ("capture", "KeyS", vec!["cmd".into(), "shift".into()]),
            ] {
                bindings.insert(
                    input.into(),
                    Action::Shortcut(Shortcut {
                        key: key.into(),
                        modifiers,
                    }),
                );
            }
        }
        Self {
            version: 9,
            disabled_r1_shortcuts: platform_r1_shortcuts(windows)
                .filter(|(shortcut, _)| windows && shortcut.windows_opt_in)
                .map(|(shortcut, _)| shortcut.id.to_owned())
                .collect(),
            bindings,
            deadzone: 0.15,
            speed: 900.0,
            scroll_speed: 650.0,
            reverse_scroll: false,
        }
    }
}

fn path() -> PathBuf {
    directories::ProjectDirs::from("dev", "stadiawave", "companion")
        .unwrap()
        .data_dir()
        .join("button-mapping.json")
}
pub fn load() -> (Config, String) {
    match std::fs::read(path()) {
        Ok(data) => match serde_json::from_slice::<Config>(&data).and_then(|mut c| {
            upgrade(&mut c);
            validate(&c).map_err(serde::de::Error::custom)?;
            Ok(c)
        }) {
            Ok(config) => (config, String::new()),
            Err(error) => (
                Config::default(),
                crate::i18n::tf("mapping.err_load_corrupt", &[("err", &error.to_string())]),
            ),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (Config::default(), String::new())
        }
        Err(error) => (
            Config::default(),
            crate::i18n::tf("mapping.err_load", &[("err", &error.to_string())]),
        ),
    }
}
fn upgrade(config: &mut Config) {
    upgrade_for_platform(config, cfg!(target_os = "windows"));
}

fn upgrade_for_platform(config: &mut Config, windows: bool) {
    if config.version == 8 {
        if matches!(
            config.bindings.get("a"),
            Some(Action::Shortcut(s)) if s.key == "Enter" && s.modifiers.is_empty()
        ) {
            config.bindings.insert(
                "a".into(),
                Action::Shortcut(Shortcut {
                    key: "Enter".into(),
                    modifiers: vec!["shift".into()],
                }),
            );
        }
        config.version = 9;
        return;
    }
    if config.version == 7 {
        if windows {
            let mac = Config::platform_default(false);
            let windows = Config::platform_default(true);
            for key in ["options", "menu", "capture"] {
                if config.bindings.get(key).is_none()
                    || config.bindings.get(key) == mac.bindings.get(key)
                {
                    config
                        .bindings
                        .insert(key.into(), windows.bindings[key].clone());
                }
            }
            config
                .disabled_r1_shortcuts
                .extend(windows.disabled_r1_shortcuts);
        }
        config.version = 8;
        upgrade_for_platform(config, windows);
        return;
    }
    if matches!(config.version, 4..=6) {
        let mut defaults = Config::platform_default(false).bindings;
        if config.version < 6 {
            config
                .bindings
                .entry("options".into())
                .or_insert_with(|| defaults.remove("options").unwrap());
        }
        let y = config.bindings.get("y");
        if y == Some(&Action::RightMouseHold)
            || matches!(y, Some(Action::Shortcut(shortcut))
                if shortcut.key == "Delete" && shortcut.modifiers.is_empty())
        {
            config
                .bindings
                .insert("y".into(), defaults.remove("y").unwrap());
        }
        config.version = 7;
        upgrade_for_platform(config, windows);
        return;
    }
    if matches!(config.version, 2 | 3) {
        let mut previous = Config::platform_default(false).bindings;
        previous.remove("options");
        if let Some(Action::Shortcut(action)) = previous.get_mut("a") {
            action.modifiers.clear();
        }
        let old_y = if config.version == 2 {
            Action::RightMouseHold
        } else {
            Action::Shortcut(Shortcut {
                key: "Delete".into(),
                modifiers: vec![],
            })
        };
        previous.insert("y".into(), old_y);
        if config.bindings == previous {
            config.bindings = Config::platform_default(false).bindings;
        }
        config.version = 4;
        upgrade_for_platform(config, windows);
        return;
    }
    if config.version != 1 {
        return;
    }
    let defaults = Config::platform_default(false);
    let mut old_bindings = defaults.bindings.clone();
    for key in ["x", "y", "a", "b"] {
        old_bindings.remove(key);
    }
    old_bindings.remove("options");
    old_bindings.insert("r1".into(), Action::MouseHold);
    // Upgrade the previous preset as a whole. Custom mappings retain their
    // existing actions, and can opt into the new layout with Restore preset.
    let mut legacy_ctrl_dpad = defaults.bindings.clone();
    legacy_ctrl_dpad.remove("options");
    legacy_ctrl_dpad.insert("y".into(), Action::RightMouseHold);
    if let Some(Action::Shortcut(action)) = legacy_ctrl_dpad.get_mut("a") {
        action.modifiers.clear();
    }
    legacy_ctrl_dpad.remove("dpad_up");
    legacy_ctrl_dpad.remove("dpad_down");
    legacy_ctrl_dpad.insert(
        "dpad_left".into(),
        Action::Shortcut(Shortcut {
            key: "ArrowLeft".into(),
            modifiers: vec!["ctrl".into()],
        }),
    );
    legacy_ctrl_dpad.insert(
        "dpad_right".into(),
        Action::Shortcut(Shortcut {
            key: "ArrowRight".into(),
            modifiers: vec!["ctrl".into()],
        }),
    );
    if config.bindings == old_bindings || config.bindings == legacy_ctrl_dpad {
        config.bindings = defaults.bindings;
    }
    config.version = 4;
    upgrade_for_platform(config, windows);
}

fn validate(config: &Config) -> Result<()> {
    ensure!(
        config.version == 9,
        "{}",
        crate::i18n::t("mapping.err_version")
    );
    ensure!(
        config.deadzone.is_finite() && (0.05..=0.5).contains(&config.deadzone),
        "{}",
        crate::i18n::t("mapping.err_deadzone")
    );
    ensure!(
        config.speed.is_finite() && (100.0..=3000.0).contains(&config.speed),
        "{}",
        crate::i18n::t("mapping.err_speed")
    );
    ensure!(
        config.scroll_speed.is_finite() && (50.0..=2000.0).contains(&config.scroll_speed),
        "{}",
        crate::i18n::t("mapping.err_scroll_speed")
    );
    for (input, action) in &config.bindings {
        ensure!(
            INPUTS.iter().any(|(id, _)| id == input),
            "{}",
            crate::i18n::t("mapping.err_unknown_input")
        );
        match action {
            Action::Shortcut(s) | Action::Hold(s) => {
                ensure!(
                    key_code(&s.key).is_some(),
                    "{}",
                    crate::i18n::tf("mapping.err_unsupported_key", &[("key", &s.key)])
                );
                ensure!(
                    s.modifiers
                        .iter()
                        .all(|m| ["cmd", "ctrl", "alt", "shift"].contains(&m.as_str())),
                    "{}",
                    crate::i18n::t("mapping.err_invalid_mod")
                );
            }
            Action::Pointer | Action::Scroll => {
                ensure!(
                    input.ends_with("_stick"),
                    "{}",
                    crate::i18n::t("mapping.err_need_stick")
                )
            }
            Action::Faster | Action::Slower => {
                ensure!(
                    input == "l2" || input == "r2",
                    "{}",
                    crate::i18n::t("mapping.err_need_trigger")
                )
            }
            _ => ensure!(
                !input.ends_with("_stick"),
                "{}",
                crate::i18n::t("mapping.err_choose_stick_action")
            ),
        }
    }
    Ok(())
}
pub fn save(config: Config) -> Result<()> {
    validate(&config)?;
    let path = path();
    std::fs::create_dir_all(path.parent().unwrap())?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, serde_json::to_vec_pretty(&config)?)?;
    std::fs::rename(temporary, path)?;
    let mut engine = engine().lock().unwrap();
    engine.reset();
    log::info!("MAPPING configuration saved");
    engine.config = config;
    Ok(())
}

pub fn app_switcher_modifier_code_for(os: &str) -> u16 {
    if os.eq_ignore_ascii_case("macos") {
        55 // Left Command / GUI
    } else {
        58 // Left Alt (Windows & Linux)
    }
}

pub fn key_code(key: &str) -> Option<u16> {
    let code = match key {
        "a" | "KeyA" => 0,
        "s" | "KeyS" => 1,
        "d" | "KeyD" => 2,
        "f" | "KeyF" => 3,
        "h" | "KeyH" => 4,
        "g" | "KeyG" => 5,
        "z" | "KeyZ" => 6,
        "x" | "KeyX" => 7,
        "c" | "KeyC" => 8,
        "v" | "KeyV" => 9,
        "b" | "KeyB" => 11,
        "q" | "KeyQ" => 12,
        "w" | "KeyW" => 13,
        "e" | "KeyE" => 14,
        "r" | "KeyR" => 15,
        "y" | "KeyY" => 16,
        "t" | "KeyT" => 17,
        "Digit1" | "1" => 18,
        "Digit2" | "2" => 19,
        "Digit3" | "3" => 20,
        "Digit4" | "4" => 21,
        "Digit6" | "6" => 22,
        "Digit5" | "5" => 23,
        "Equal" => 24,
        "Digit9" | "9" => 25,
        "Digit7" | "7" => 26,
        "Minus" => 27,
        "Digit8" | "8" => 28,
        "Digit0" | "0" => 29,
        "BracketRight" => 30,
        "o" | "KeyO" => 31,
        "u" | "KeyU" => 32,
        "BracketLeft" => 33,
        "i" | "KeyI" => 34,
        "p" | "KeyP" => 35,
        "Enter" => 36,
        "l" | "KeyL" => 37,
        "j" | "KeyJ" => 38,
        "Quote" => 39,
        "k" | "KeyK" => 40,
        "Semicolon" => 41,
        "Backslash" => 42,
        "Comma" => 43,
        "Slash" => 44,
        "n" | "KeyN" => 45,
        "m" | "KeyM" => 46,
        "Period" => 47,
        "Tab" => 48,
        "Space" | " " => 49,
        "Backquote" => 50,
        "Backspace" => 51,
        "Escape" => 53,
        "cmd" => 55,
        "shift" => 56,
        "alt" => 58,
        "ctrl" => 59,
        "NumpadDecimal" => 65,
        "NumpadMultiply" => 67,
        "NumpadAdd" => 69,
        "NumLock" | "Clear" => 71,
        "NumpadDivide" => 75,
        "NumpadEnter" => 76,
        "NumpadSubtract" => 78,
        "NumpadEqual" => 81,
        "Numpad0" => 82,
        "Numpad1" => 83,
        "Numpad2" => 84,
        "Numpad3" => 85,
        "Numpad4" => 86,
        "Numpad5" => 87,
        "Numpad6" => 88,
        "Numpad7" => 89,
        "Numpad8" => 91,
        "Numpad9" => 92,
        "F13" => 105,
        "F14" => 107,
        "F15" => 113,
        "F16" => 106,
        "F17" => 64,
        "F18" => 79,
        "F19" => 80,
        "F20" => 90,
        "IntlBackslash" => 10,
        "IntlYen" => 93,
        "IntlRo" => 94,
        "F1" => 122,
        "F2" => 120,
        "F3" => 99,
        "F4" => 118,
        "F5" => 96,
        "F6" => 97,
        "F7" => 98,
        "F8" => 100,
        "F9" => 101,
        "F10" => 109,
        "F11" => 103,
        "F12" => 111,
        "ArrowLeft" => 123,
        "ArrowRight" => 124,
        "ArrowDown" => 125,
        "ArrowUp" => 126,
        "Delete" => 117,
        "Home" => 115,
        "End" => 119,
        "PageUp" => 116,
        "PageDown" => 121,
        _ => return None,
    };
    Some(code)
}

struct Engine {
    config: Config,
    paused: bool,
    armed: bool,
    owner: Option<(String, String)>,
    held: BTreeSet<String>,
    outputs: BTreeSet<u16>,
    mouse: [bool; 2],
    switcher: Option<String>,
    cancelled: bool,
    axes: [i32; 4],
    triggers: [u8; 2],
    last_tick: Instant,
    scroll: [f64; 2],
    repeat: Option<(u16, Instant)>,
    chord_inputs: BTreeSet<String>,
    suppress_pointer: bool,
    left_stick_latched: bool,
    right_stick_latched: bool,
    behaviors: Runtime,
    behavior_paths: BTreeMap<String, PathBuf>,
    behavior_notice: String,
    frame: Frame,
    blocked: BTreeSet<String>,
    epoch: Instant,
    frontmost_app: String,
    recent_inputs: VecDeque<InputLogEntry>,
}
static STARTED: AtomicBool = AtomicBool::new(false);
static ADAPTER_COMMANDS: OnceLock<tokio::sync::mpsc::UnboundedSender<crate::network::Command>> =
    OnceLock::new();

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputLogEntry {
    pub pressed: Vec<String>,
    pub released: Vec<String>,
    pub frontmost_app: String,
    pub handled_by: Vec<String>,
}

fn engine() -> &'static Mutex<Engine> {
    static ENGINE: OnceLock<Mutex<Engine>> = OnceLock::new();
    ENGINE.get_or_init(|| Mutex::new(Engine::new(load().0)))
}

pub fn pause(paused: bool) {
    let mut engine = engine().lock().unwrap();
    if engine.paused != paused {
        engine.reset();
        engine.paused = paused;
    }
}
pub fn release() {
    engine().lock().unwrap().reset();
}
pub fn input(
    session: &str,
    controller: &str,
    held: &[String],
    axes: Option<[i32; 4]>,
    triggers: Option<[u8; 2]>,
    voice: bool,
) {
    if !STARTED.load(Ordering::Acquire) {
        return;
    }
    let mut engine = engine().lock().unwrap();
    let owner = (session.to_owned(), controller.to_owned());
    if engine.owner.as_ref() != Some(&owner) {
        engine.reset();
        engine.owner = Some(owner);
    }
    if let Some(axes) = axes {
        engine.frame.axes = axes;
    }
    if let Some(triggers) = triggers {
        engine.frame.triggers = triggers;
    }
    engine.axes = engine.frame.axes;
    engine.triggers = engine.frame.triggers;
    engine.input(held, voice, desktop::authorized());
    engine.flush();
}

impl Engine {
    fn new(config: Config) -> Self {
        Self {
            config,
            paused: false,
            armed: false,
            owner: None,
            held: BTreeSet::new(),
            outputs: BTreeSet::new(),
            mouse: [false; 2],
            switcher: None,
            cancelled: false,
            axes: [0; 4],
            triggers: [0; 2],
            last_tick: Instant::now(),
            scroll: [0.0; 2],
            repeat: None,
            chord_inputs: BTreeSet::new(),
            suppress_pointer: false,
            left_stick_latched: false,
            right_stick_latched: false,
            behaviors: Runtime::new(key_code),
            behavior_paths: BTreeMap::new(),
            behavior_notice: String::new(),
            frame: Frame {
                os: std::env::consts::OS.to_owned(),
                ..Frame::default()
            },
            blocked: BTreeSet::new(),
            epoch: Instant::now(),
            frontmost_app: String::new(),
            recent_inputs: VecDeque::with_capacity(24),
        }
    }

    fn reset(&mut self) {
        if self.switcher.is_some() {
            self.tap(53);
        }
        self.behaviors.reset();
        self.outputs.clear();
        self.mouse = [false; 2];
        self.frame = Frame {
            os: std::mem::take(&mut self.frame.os),
            ..Frame::default()
        };
        self.blocked.clear();
        self.epoch = Instant::now();
        self.flush();
        self.held.clear();
        self.chord_inputs.clear();
        self.suppress_pointer = false;
        self.left_stick_latched = false;
        self.right_stick_latched = false;
        self.switcher = None;
        self.cancelled = false;
        self.armed = false;
        self.axes = [0; 4];
        self.triggers = [0; 2];
        self.scroll = [0.0; 2];
        self.repeat = None;
        self.last_tick = Instant::now();
    }
    fn flush(&mut self) {
        for event in self.behaviors.drain() {
            match event {
                Output::Key { code, down, held } => output::mapping_key(code, down, &held),
                Output::Mouse { button, down } => output::mapping_mouse_button(button, down),
                Output::Move { x, y, buttons } => output::mapping_move(x, y, buttons),
                Output::Scroll { x, y } => output::mapping_scroll(x, y),
                Output::Rumble {
                    left,
                    right,
                    duration_ms,
                } => {
                    if let Some(tx) = ADAPTER_COMMANDS.get() {
                        let _ = tx.send(crate::network::Command::Rumble {
                            left,
                            right,
                            duration_ms,
                        });
                    }
                }
                Output::OpenUrl { url } => {
                    std::thread::spawn(move || {
                        #[cfg(target_os = "macos")]
                        let _ = std::process::Command::new("/usr/bin/open")
                            .arg(&url)
                            .status();
                        #[cfg(target_os = "windows")]
                        let _ = std::process::Command::new("cmd")
                            .args(["/C", "start", "", &url])
                            .status();
                        #[cfg(target_os = "linux")]
                        let _ = std::process::Command::new("xdg-open").arg(&url).status();
                    });
                }
                Output::CopyText { text } => {
                    let _ = desktop::copy(&text);
                }
                Output::Intent {
                    owner,
                    name,
                    payload,
                } => {
                    log::info!(
                        "Behavior intent emitted: owner={owner} name={name} payload={payload}"
                    );
                }
            }
        }
    }
    fn tap(&mut self, code: u16) {
        self.behaviors.broker().tap(LEGACY, code, BTreeSet::new());
        self.flush();
    }
    fn sync_keys(&mut self, wanted: BTreeSet<u16>) {
        self.behaviors.broker().set_keys(LEGACY, wanted.clone());
        self.outputs = wanted;
        self.flush();
    }
    fn route(&mut self) {
        self.frame.frontmost_app = self.frontmost_app.clone();
        let consumed = self.behaviors.dispatch(&self.frame);
        if self.frame.kind == EventKind::Input
            && (!self.frame.pressed.is_empty() || !self.frame.released.is_empty())
        {
            if self.recent_inputs.len() >= 20 {
                self.recent_inputs.pop_front();
            }
            self.recent_inputs.push_back(InputLogEntry {
                pressed: self.frame.pressed.iter().cloned().collect(),
                released: self.frame.released.iter().cloned().collect(),
                frontmost_app: self.frontmost_app.clone(),
                handled_by: self.behaviors.last_handled().to_vec(),
            });
        }
        self.blocked
            .retain(|input| wave_behavior::input_active(&self.frame, input));
        self.blocked.extend(consumed);
        if self.blocked.contains("left_stick") {
            self.axes[0] = 0;
            self.axes[1] = 0;
        }
        if self.blocked.contains("right_stick") {
            self.axes[2] = 0;
            self.axes[3] = 0;
        }
        if self.blocked.contains("l2") {
            self.triggers[0] = 0;
        }
        if self.blocked.contains("r2") {
            self.triggers[1] = 0;
        }
        if self
            .switcher
            .as_ref()
            .is_some_and(|input| self.blocked.contains(input))
        {
            self.tap(53);
            self.switcher = None;
            self.cancelled = false;
            self.repeat = None;
        }
    }
    fn r1_action(&self, id: &str) -> Option<RemoteAction> {
        platform_r1_shortcuts(self.frame.os == "windows")
            .find_map(|(shortcut, action)| (shortcut.id == id).then_some(action))
    }

    fn sync_held(&mut self, held: &BTreeSet<String>) {
        let mut keys = BTreeSet::new();
        let mut mouse = [false; 2];
        if held.contains("r1")
            && held.contains("x")
            && matches!(self.r1_action("x"), Some(RemoteAction::RightClick(_)))
            && self.chord_inputs.contains("x")
            && !self.config.disabled_r1_shortcuts.contains("x")
        {
            mouse[1] = true;
        }
        for input in held {
            if self.chord_inputs.contains(input) {
                continue;
            }
            match self.config.bindings.get(input) {
                Some(Action::Hold(shortcut)) => keys.extend(shortcut.keys()),
                Some(Action::MouseHold) => mouse[0] = true,
                Some(Action::RightMouseHold) => mouse[1] = true,
                _ => {}
            }
        }
        if self.switcher.is_some() && !self.cancelled {
            keys.insert(app_switcher_modifier_code_for(&self.frame.os));
        }
        self.sync_keys(keys);
        self.behaviors.broker().set_mouse(LEGACY, mouse);
        self.mouse = mouse;
        self.flush();
    }
    fn input(&mut self, held: &[String], voice: bool, authorized: bool) {
        let mut next: BTreeSet<String> = held.iter().map(|s| s.to_ascii_lowercase()).collect();
        for (index, key) in ["l2", "r2"].iter().enumerate() {
            if self.triggers[index] > 128 {
                next.insert((*key).into());
            }
        }
        if self.paused || voice || next.contains("assistant") || !authorized {
            self.reset();
            return;
        }
        if !self.armed {
            self.armed = next.is_empty()
                && self.axes.iter().all(|v| v.abs() < 5000)
                && self.triggers.iter().all(|v| *v < 20);
            self.frame.held = next.clone();
            self.held = next;
            return;
        }
        self.frame.kind = EventKind::Input;
        self.frame.pressed = next.difference(&self.frame.held).cloned().collect();
        self.frame.released = self.frame.held.difference(&next).cloned().collect();
        self.frame.held = next.clone();
        self.frame.time_ms = self.epoch.elapsed().as_millis() as u64;
        self.frame.dt_ms = 0;
        self.route();
        next.retain(|input| !self.blocked.contains(input));
        let pressed: Vec<_> = next.difference(&self.held).cloned().collect();
        if self
            .switcher
            .as_ref()
            .is_some_and(|key| !next.contains(key))
        {
            self.switcher = None;
            self.cancelled = false;
        }
        let actions = self.config.bindings.clone();
        let entering = pressed
            .iter()
            .find(|key| actions.get(*key) == Some(&Action::AppSwitcher))
            .cloned();
        let entering_switcher = entering.is_some();
        if let Some(key) = entering {
            self.switcher = Some(key);
            self.cancelled = false;
        }
        self.chord_inputs
            .retain(|input| self.frame.held.contains(input));
        let chord = next.contains("r1") && self.switcher.is_none();
        if chord {
            for key in &pressed {
                if self.r1_action(key).is_some() {
                    self.chord_inputs.insert(key.clone());
                }
            }
        }
        self.sync_held(&next);
        if entering_switcher {
            self.suppress_pointer = true;
            self.tap(48);
        }
        self.update_switcher_stick(&next);
        for key in &pressed {
            if self.switcher.is_some() && key.starts_with("dpad_") {
                continue;
            }
            if self.chord_inputs.contains(key) {
                if chord
                    && !self.config.disabled_r1_shortcuts.contains(key)
                    && let Some(RemoteAction::Key(_, code, modifiers)) = self.r1_action(key)
                {
                    self.behaviors
                        .broker()
                        .tap(LEGACY, code, modifiers.iter().copied().collect());
                    if key.starts_with("dpad_")
                        && let Some(tx) = ADAPTER_COMMANDS.get()
                    {
                        let _ = tx.send(crate::network::Command::Rumble {
                            left: 32,
                            right: 32,
                            duration_ms: 55,
                        });
                    }
                }
            } else if let Some(Action::Shortcut(shortcut)) = actions.get(key)
                && let Some(code) = key_code(&shortcut.key)
            {
                self.behaviors.broker().tap(
                    LEGACY,
                    code,
                    shortcut
                        .modifiers
                        .iter()
                        .filter_map(|modifier| key_code(modifier))
                        .collect(),
                );
            }
        }
        self.held = next;
        self.flush();
    }
    fn update_switcher_stick(&mut self, held: &BTreeSet<String>) {
        let [x, y, _, _] = self.axes;
        if self.switcher.is_none() {
            self.repeat = None;
            if velocity(x, y, self.config.deadzone) == (0.0, 0.0) {
                self.suppress_pointer = false;
            }
            return;
        }
        if self.cancelled {
            return;
        }
        if y <= -20_000 {
            self.tap(53);
            self.cancelled = true;
            self.repeat = None;
            self.sync_held(held);
            return;
        }
        let code = match x {
            ..=-18_000 => 123,
            18_000.. => 124,
            _ => {
                self.repeat = None;
                return;
            }
        };
        let now = Instant::now();
        let delay = match self.repeat {
            Some((previous, deadline)) if previous == code => {
                if now < deadline {
                    return;
                }
                100
            }
            _ => 450,
        };
        if self.frame.os == "windows" {
            self.behaviors.broker().tap(
                LEGACY,
                48,
                (code == 123).then_some(56).into_iter().collect(),
            );
            self.flush();
        } else {
            self.tap(code);
        }
        self.repeat = Some((code, now + Duration::from_millis(delay)));
    }
    fn right_stick_shortcut(&mut self) -> bool {
        let [_, _, x, y] = self.frame.axes;
        let magnitude = x.abs().max(y.abs());
        if magnitude <= R1_STICK_REARM {
            self.right_stick_latched = false;
        }
        let chord = self.held.contains("r1") && self.switcher.is_none();
        if chord
            && !self.right_stick_latched
            && !self.blocked.contains("right_stick")
            && magnitude >= R1_STICK_ACTIVATE
        {
            let id = if x.abs() >= y.abs() {
                if x < 0 { "stick_left" } else { "stick_right" }
            } else if y > 0 {
                "stick_up"
            } else {
                "stick_down"
            };
            self.tap_r1_stick(id);
            self.right_stick_latched = true;
        }
        chord || self.right_stick_latched
    }
    fn tap_r1_stick(&mut self, id: &str) {
        if !self.config.disabled_r1_shortcuts.contains(id)
            && let Some(RemoteAction::Key(_, code, modifiers)) = self.r1_action(id)
        {
            self.behaviors
                .broker()
                .tap(LEGACY, code, modifiers.iter().copied().collect());
        }
    }

    fn left_stick_shortcut(&mut self) -> bool {
        if self.frame.os != "windows" {
            return false;
        }
        let [x, y, _, _] = self.frame.axes;
        if x.abs().max(y.abs()) <= R1_STICK_REARM {
            self.left_stick_latched = false;
        }
        let chord = self.held.contains("r1") && self.switcher.is_none();
        let id = if x < 0 {
            "left_stick_left"
        } else {
            "left_stick_right"
        };
        if chord
            && !self.left_stick_latched
            && !self.blocked.contains("left_stick")
            && !self.config.disabled_r1_shortcuts.contains(id)
            && x.abs() >= R1_STICK_ACTIVATE
            && x.abs() >= y.abs()
        {
            self.tap_r1_stick(id);
            self.left_stick_latched = true;
        }
        self.left_stick_latched
    }

    fn tick(&mut self, now: Instant) {
        let dt = now.duration_since(self.last_tick).as_secs_f64();
        self.last_tick = now;
        if dt > 0.25 {
            self.reset();
            return;
        }
        if !self.armed || self.paused {
            return;
        }
        self.frame.kind = EventKind::Tick;
        self.frame.pressed.clear();
        self.frame.released.clear();
        self.frame.time_ms = now.duration_since(self.epoch).as_millis() as u64;
        self.frame.dt_ms = (dt * 1000.0) as u64;
        self.axes = self.frame.axes;
        self.triggers = self.frame.triggers;
        self.route();
        self.held.retain(|input| !self.blocked.contains(input));
        let held = self.held.clone();
        self.sync_held(&held);
        self.update_switcher_stick(&held);
        let snap_window = self.left_stick_shortcut();
        let suppress_pointer = self.suppress_pointer || snap_window;
        let suppress_scroll = self.right_stick_shortcut();
        if suppress_scroll {
            self.scroll = [0.0; 2];
        }
        let multiplier = speed_multiplier(&self.config, self.triggers);
        for (index, name) in [(0, "left_stick"), (2, "right_stick")] {
            if (index == 0 && suppress_pointer) || (index == 2 && suppress_scroll) {
                continue;
            }
            let (x, y) = velocity(self.axes[index], self.axes[index + 1], self.config.deadzone);
            match self.config.bindings.get(name) {
                Some(Action::Pointer) => output::mapping_move(
                    x * self.config.speed * dt * multiplier,
                    y * self.config.speed * dt * multiplier,
                    self.behaviors.broker().buttons(),
                ),
                Some(Action::Scroll) => {
                    let sign = if self.config.reverse_scroll {
                        -1.0
                    } else {
                        1.0
                    };
                    self.scroll[0] -= x * self.config.scroll_speed * dt * multiplier;
                    self.scroll[1] += y * self.config.scroll_speed * dt * multiplier * sign;
                    let dx = self.scroll[0].trunc() as i32;
                    let dy = self.scroll[1].trunc() as i32;
                    self.scroll[0] -= dx as f64;
                    self.scroll[1] -= dy as f64;
                    output::mapping_scroll(dx, dy);
                }
                _ => {}
            }
        }
    }
}
pub fn behavior_status() -> (Vec<wave_behavior::Snapshot>, String) {
    let engine = engine().lock().unwrap();
    (engine.behaviors.snapshots(), engine.behavior_notice.clone())
}
pub fn reload_behaviors() -> Result<()> {
    let plan = crate::behaviors::scan()?;
    let mut engine = engine().lock().unwrap();
    let removed: Vec<_> = engine
        .behavior_paths
        .iter()
        .filter(|(id, path)| {
            !plan.prepared.contains_key(*id)
                && (!plan.files.contains(*path)
                    || plan
                        .paths
                        .iter()
                        .any(|(new_id, new_path)| new_path == *path && new_id != *id))
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in removed {
        engine.behaviors.unload(&id);
        engine.behavior_paths.remove(&id);
    }
    for (id, prepared) in plan.prepared {
        engine
            .behavior_paths
            .insert(id.clone(), plan.paths[&id].clone());
        if engine.behaviors.definition(&id) == Some(prepared.definition()) {
            continue;
        }
        engine
            .blocked
            .extend(prepared.definition().inputs.iter().cloned());
        engine.behaviors.install(prepared);
    }
    engine.behavior_notice = plan.errors.join("\n");
    engine.flush();
    Ok(())
}
pub fn enable_behavior(id: &str, enabled: bool) -> Result<()> {
    let mut engine = engine().lock().unwrap();
    let previous =
        engine.behaviors.definition(id).cloned().ok_or_else(|| {
            anyhow::anyhow!("{}", crate::i18n::t("mapping.err_behavior_not_found"))
        })?;
    engine.blocked.extend(previous.inputs.iter().cloned());
    // Stop first, including when the file can no longer be persisted.
    if !enabled {
        engine.behaviors.enable(id, false)?;
        engine.flush();
    }
    let path = engine.behavior_paths[id].clone();
    let result = (|| -> Result<()> {
        let current: wave_behavior::Definition = serde_json::from_slice(&std::fs::read(&path)?)?;
        ensure!(
            current == previous,
            "{}",
            crate::i18n::t("mapping.err_behavior_modified")
        );
        let mut next = previous;
        next.enabled = enabled;
        crate::behaviors::write(&path, &next)
    })();
    if let Err(error) = result {
        return Err(anyhow::anyhow!(
            "{}：{error}",
            if enabled {
                crate::i18n::t("mapping.err_enable_behavior")
            } else {
                crate::i18n::t("mapping.err_disable_save")
            }
        ));
    }
    if enabled {
        engine.behaviors.enable(id, true)?;
    }
    engine.flush();
    Ok(())
}

pub fn behavior_definitions() -> Vec<Definition> {
    engine()
        .lock()
        .unwrap()
        .behaviors
        .definitions()
        .into_iter()
        .cloned()
        .collect()
}

pub fn behavior_definition(id: &str) -> Option<Definition> {
    engine().lock().unwrap().behaviors.definition(id).cloned()
}

pub fn behavior_conflicts() -> Vec<Conflict> {
    engine().lock().unwrap().behaviors.conflicts()
}

pub fn recent_inputs() -> Vec<InputLogEntry> {
    engine()
        .lock()
        .unwrap()
        .recent_inputs
        .iter()
        .cloned()
        .collect()
}

pub fn frontmost_app() -> String {
    engine().lock().unwrap().frontmost_app.clone()
}

/// Validate, persist (`behaviors/<id>.json`), and hot-mount a plugin immediately.
pub fn install_and_save_behavior(definition: Definition) -> Result<Vec<Conflict>> {
    let prepared = Prepared::new(definition.clone(), key_code)?;
    let dir = crate::behaviors::directory();
    std::fs::create_dir_all(&dir)?;
    let mut engine = engine().lock().unwrap();
    let path = engine
        .behavior_paths
        .get(&definition.id)
        .cloned()
        .unwrap_or_else(|| dir.join(format!("{}.json", definition.id)));
    crate::behaviors::write(&path, &definition)?;
    engine
        .blocked
        .extend(prepared.definition().inputs.iter().cloned());
    engine.behavior_paths.insert(definition.id.clone(), path);
    engine.behaviors.install(prepared);
    engine.flush();
    Ok(engine.behaviors.conflicts())
}

/// Rename an installed plugin in-place (preserves ID, enabled state, and file path).
pub fn rename_behavior(id: &str, new_name: &str) -> Result<()> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        anyhow::bail!("{}", crate::i18n::t("mapping.err_empty_plugin_name"));
    }
    let Some(mut def) = behavior_definition(id) else {
        anyhow::bail!(
            "{}",
            crate::i18n::tf("mapping.err_plugin_not_found", &[("id", id)])
        );
    };
    def.name = trimmed.to_owned();
    let _ = install_and_save_behavior(def)?;
    Ok(())
}

/// Unload and delete a plugin from disk and runtime.
pub fn delete_behavior(id: &str) -> Result<()> {
    let mut engine = engine().lock().unwrap();
    engine.behaviors.unload(id);
    if let Some(path) = engine.behavior_paths.remove(id) {
        let _ = std::fs::remove_file(path);
    }
    engine.flush();
    Ok(())
}

pub fn speed_multiplier(config: &Config, triggers: [u8; 2]) -> f64 {
    let mut multiplier: f64 = 1.0;
    for (index, name) in ["l2", "r2"].iter().enumerate() {
        let amount = triggers[index] as f64 / 255.0;
        if config.bindings.get(*name) == Some(&Action::Faster) {
            multiplier *= 1.0 + amount * 2.0;
        }
    }
    for (index, name) in ["l2", "r2"].iter().enumerate() {
        let amount = triggers[index] as f64 / 255.0;
        if config.bindings.get(*name) == Some(&Action::Slower) && amount > 0.02 {
            multiplier = 1.0 - amount * 0.8;
        }
    }
    multiplier
}

pub fn velocity(x: i32, y: i32, deadzone: f64) -> (f64, f64) {
    let x = x as f64 / 32768.0;
    let y = -(y as f64) / 32768.0;
    let length = x.hypot(y);
    if length <= deadzone {
        return (0.0, 0.0);
    }
    let speed = ((length.min(1.0) - deadzone) / (1.0 - deadzone)).powf(1.8);
    (x / length * speed, y / length * speed)
}

pub fn start(
    state: Arc<Mutex<ViewState>>,
    dictation: crate::dictation::Dictation,
    adapter_commands: tokio::sync::mpsc::UnboundedSender<crate::network::Command>,
) {
    let _ = ADAPTER_COMMANDS.set(adapter_commands);
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Err(error) = reload_behaviors() {
        log::warn!("Behavior loading failed: {error}");
    }
    std::thread::spawn(move || {
        let mut last_app_check = Instant::now() - Duration::from_secs(1);
        loop {
            std::thread::sleep(Duration::from_millis(10));
            if last_app_check.elapsed() >= Duration::from_millis(350) {
                last_app_check = Instant::now();
                let app_name = desktop::frontmost_target()
                    .map(|t| t.name)
                    .unwrap_or_default();
                engine().lock().unwrap().frontmost_app = app_name;
            }
            let state = state.lock().unwrap().clone();
            let voice = dictation.mapping_blocked() || state.recording.is_some();
            let mut engine = engine().lock().unwrap();
            let valid_owner = engine.owner.as_ref().is_some_and(|(session, controller)| {
                state.session_id.as_ref() == Some(session)
                    && state
                        .hardware
                        .controllers
                        .iter()
                        .any(|c| &c.id == controller && c.ready)
            });
            if !state.connected || !valid_owner || voice || !desktop::authorized() {
                engine.reset();
            } else {
                engine.tick(Instant::now());
                engine.flush();
            }
        }
    });
}

#[cfg(not(test))]
mod output {
    pub use crate::desktop::{mapping_key, mapping_mouse_button, mapping_move, mapping_scroll};
}
#[cfg(test)]
mod output {
    use std::{cell::RefCell, collections::BTreeSet};
    thread_local! {
        pub static KEYS: RefCell<Vec<(u16,bool,BTreeSet<u16>)>> = const { RefCell::new(Vec::new()) };
        pub static MOUSE: RefCell<Vec<(usize,bool)>> = const { RefCell::new(Vec::new()) };
        pub static SCROLL: RefCell<Vec<(i32,i32)>> = const { RefCell::new(Vec::new()) };
    }
    pub fn mapping_key(key: u16, down: bool, flags: &BTreeSet<u16>) {
        KEYS.with_borrow_mut(|events| events.push((key, down, flags.clone())));
    }
    pub fn mapping_mouse_button(button: usize, down: bool) {
        MOUSE.with_borrow_mut(|events| events.push((button, down)));
    }
    pub fn mapping_move(_: f64, _: f64, _: [bool; 2]) {}
    pub fn mapping_scroll(x: i32, y: i32) {
        SCROLL.with_borrow_mut(|events| events.push((x, y)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn active() -> Engine {
        active_on("macos")
    }

    fn active_on(os: &str) -> Engine {
        let config = Config::platform_default(os == "windows");
        let mut engine = Engine::new(config);
        engine.frame.os = os.into();
        engine.input(&[], false, true);
        output::KEYS.with_borrow_mut(Vec::clear);
        output::MOUSE.with_borrow_mut(Vec::clear);
        output::SCROLL.with_borrow_mut(Vec::clear);
        engine
    }
    fn send(engine: &mut Engine, keys: &[&str]) {
        engine.input(
            &keys.iter().map(|key| key.to_string()).collect::<Vec<_>>(),
            false,
            true,
        );
    }
    #[test]
    fn switcher_holds_command_until_release_and_cancels_safely() {
        let mut engine = active();
        send(&mut engine, &["l1"]);
        assert!(engine.outputs.contains(&55));
        output::KEYS.with_borrow(|events| {
            assert!(
                events
                    .iter()
                    .any(|(key, down, flags)| *key == 48 && *down && flags.contains(&55))
            );
            assert!(!events.iter().any(|(key, down, _)| *key == 55 && !down));
        });
        engine.axes[0] = -24_000;
        send(&mut engine, &["l1"]);
        assert!(engine.repeat.is_some());
        send(&mut engine, &[]);
        assert!(engine.outputs.is_empty());
        assert!(engine.repeat.is_none());
        send(&mut engine, &["l1"]);
        engine.axes[1] = -24_000;
        send(&mut engine, &["l1"]);
        assert!(engine.outputs.is_empty());
        assert!(engine.cancelled);
    }
    #[test]
    fn reset_releases_keys_and_requires_neutral_before_resuming() {
        let mut engine = active();
        send(&mut engine, &["l1", "x"]);
        assert!(engine.mouse[0]);
        engine.reset();
        assert_eq!(engine.mouse, [false; 2]);
        assert!(engine.outputs.is_empty());
        send(&mut engine, &["l1"]);
        assert!(engine.outputs.is_empty());
        send(&mut engine, &[]);
        send(&mut engine, &["l1"]);
        assert!(engine.outputs.contains(&55));
        engine.input(&["l1".into()], true, true);
        assert!(engine.outputs.is_empty() && !engine.armed);
    }
    #[test]
    fn shared_modifier_stays_held_when_one_binding_releases() {
        let mut engine = active();
        let hold = Action::Hold(Shortcut {
            key: "cmd".into(),
            modifiers: vec![],
        });
        engine.config.bindings.insert("x".into(), hold.clone());
        engine.config.bindings.insert("y".into(), hold);
        send(&mut engine, &["x", "y"]);
        send(&mut engine, &["y"]);
        assert!(engine.outputs.contains(&55));
        send(&mut engine, &[]);
        assert!(engine.outputs.is_empty());
    }
    #[test]
    fn mouse_buttons_release_independently_and_on_voice() {
        let mut engine = active();
        send(&mut engine, &["x"]);
        assert_eq!(engine.mouse, [true, false]);
        send(&mut engine, &[]);
        send(&mut engine, &["r1", "x"]);
        assert_eq!(engine.mouse, [false, true]);
        engine.input(&["r1".into(), "x".into()], true, true);
        assert_eq!(engine.mouse, [false, false]);
        output::MOUSE.with_borrow(|events| {
            assert_eq!(*events, vec![(0, true), (0, false), (1, true), (1, false)])
        });
    }
    #[test]
    fn default_remote_shortcuts_emit_only_their_expected_keys() {
        for (input, code, modifiers) in [
            ("dpad_left", 33, &[55, 56][..]),
            ("dpad_right", 30, &[55, 56][..]),
            ("a", 36, &[][..]),
            ("b", 12, &[55][..]),
            ("y", 117, &[][..]),
            ("dpad_up", 33, &[55, 56][..]),
            ("dpad_down", 30, &[55, 56][..]),
        ] {
            let mut engine = active();
            send(&mut engine, &["r1", input]);
            send(&mut engine, &[input]);
            output::KEYS.with_borrow(|events| {
                let taps: Vec<_> = events
                    .iter()
                    .filter(|(key, down, _)| *down && !(55..=59).contains(key))
                    .collect();
                assert_eq!(taps.len(), 1);
                assert_eq!(taps[0].0, code);
                assert!(
                    modifiers
                        .iter()
                        .all(|modifier| taps[0].2.contains(modifier))
                );
            });
        }
        let mut engine = active();
        send(&mut engine, &["y"]);
        output::KEYS
            .with_borrow(|events| assert!(events.iter().any(|(key, down, _)| *key == 51 && *down)));
    }

    #[test]
    fn windows_defaults_use_windows_keys_and_keep_optional_actions_disabled() {
        for (input, code, modifiers) in [
            ("options", 34, &[55][..]),
            ("menu", 14, &[55][..]),
            ("capture", 1, &[55, 56][..]),
        ] {
            let mut engine = active_on("windows");
            send(&mut engine, &[input]);
            output::KEYS.with_borrow(|events| {
                assert!(events.iter().any(|(key, down, held)| {
                    *key == code
                        && *down
                        && modifiers.iter().all(|modifier| held.contains(modifier))
                }))
            });
        }
        for (input, code, modifiers) in [
            ("dpad_left", 48, &[59, 56][..]),
            ("dpad_right", 48, &[59][..]),
            ("b", 118, &[58][..]),
            ("l3", 8, &[59][..]),
            ("r3", 9, &[59][..]),
        ] {
            let mut engine = active_on("windows");
            if matches!(input, "b" | "l3" | "r3") {
                assert!(engine.config.disabled_r1_shortcuts.remove(input));
            }
            send(&mut engine, &["r1", input]);
            output::KEYS.with_borrow(|events| {
                assert!(events.iter().any(|(key, down, held)| {
                    *key == code
                        && *down
                        && modifiers.iter().all(|modifier| held.contains(modifier))
                }))
            });
        }
        let mut engine = active_on("windows");
        send(&mut engine, &["r1", "b", "l3", "r3"]);
        output::KEYS.with_borrow(|events| assert!(events.is_empty()));
        engine.frame.axes = [25_000, 0, 0, 25_000];
        assert!(!engine.left_stick_shortcut());
        assert!(engine.right_stick_shortcut());
        engine.flush();
        output::KEYS.with_borrow(|events| {
            assert!(
                events
                    .iter()
                    .any(|(key, down, held)| *key == 48 && *down && held.contains(&55))
            );
        });
    }

    #[test]
    fn windows_snap_waits_for_neutral_and_switcher_cycles_with_alt_tab() {
        let mut engine = active_on("windows");
        engine
            .config
            .disabled_r1_shortcuts
            .remove("left_stick_left");
        send(&mut engine, &["r1"]);
        engine.frame.axes[0] = -25_000;
        assert!(engine.left_stick_shortcut());
        assert!(engine.left_stick_shortcut());
        engine.flush();
        output::KEYS.with_borrow(|events| {
            assert_eq!(
                events
                    .iter()
                    .filter(|(key, down, held)| *key == 123 && *down && held.contains(&55))
                    .count(),
                1
            );
        });
        send(&mut engine, &[]);
        assert!(engine.left_stick_shortcut());
        engine.frame.axes[0] = 0;
        assert!(!engine.left_stick_shortcut());
        engine.reset();
        send(&mut engine, &[]);
        send(&mut engine, &["l1"]);
        engine.axes[0] = -25_000;
        send(&mut engine, &["l1"]);
        output::KEYS.with_borrow(|events| {
            assert!(events.iter().any(|(key, down, held)| *key == 48
                && *down
                && held.contains(&58)
                && held.contains(&56)));
        });
    }

    #[test]
    fn windows_migration_replaces_stock_shortcuts_but_preserves_custom_bindings() {
        let mut config = Config {
            version: 7,
            ..Config::platform_default(false)
        };
        config.bindings.insert("menu".into(), Action::None);
        config.disabled_r1_shortcuts.insert("x".into());
        upgrade_for_platform(&mut config, true);
        let defaults = Config::platform_default(true);
        assert_eq!(config.version, defaults.version);
        assert_eq!(config.bindings["options"], defaults.bindings["options"]);
        assert_eq!(config.bindings["capture"], defaults.bindings["capture"]);
        assert_eq!(config.bindings["menu"], Action::None);
        assert!(config.disabled_r1_shortcuts.contains("b"));
        assert!(config.disabled_r1_shortcuts.contains("x"));
    }

    #[test]
    fn disabled_r1_shortcuts_do_not_emit_or_fall_through() {
        let mut engine = active();
        engine
            .config
            .disabled_r1_shortcuts
            .extend(["x".into(), "a".into(), "stick_down".into()]);
        send(&mut engine, &["r1", "x", "a"]);
        assert_eq!(engine.mouse, [false; 2]);
        output::KEYS.with_borrow(|events| assert!(events.is_empty()));
        engine.frame.axes[3] = -25_000;
        assert!(engine.right_stick_shortcut());
        assert!(engine.behaviors.drain().is_empty());
        send(&mut engine, &[]);
        send(&mut engine, &["options"]);
        output::KEYS.with_borrow(|events| {
            assert!(
                events
                    .iter()
                    .any(|(key, down, held)| *key == 43 && *down && held.contains(&55))
            );
        });
    }

    #[test]
    fn r1_right_stick_selects_a_dominant_direction_once_until_recentered() {
        let mut engine = active();
        send(&mut engine, &["r1"]);
        for (x, y, expected) in [
            (-25_000, 0, 123),
            (25_000, 0, 124),
            (4_000, 25_000, 126),
            (0, -25_000, 103),
        ] {
            engine.frame.axes = [0, 0, 20_000, 0];
            assert!(engine.right_stick_shortcut());
            assert!(engine.behaviors.drain().is_empty());
            engine.frame.axes = [0, 0, x, y];
            assert!(engine.right_stick_shortcut());
            let count = engine.behaviors.drain().iter().filter(|output| {
                matches!(output, Output::Key { code, down: true, held } if *code == expected && held.contains(&59) == (expected != 103))
            }).count();
            assert_eq!(count, 1);
            assert!(engine.right_stick_shortcut());
            assert!(engine.behaviors.drain().is_empty());
            engine.frame.axes = [0; 4];
            engine.right_stick_shortcut();
        }
    }

    #[test]
    fn scroll_inversion_only_changes_vertical_direction() {
        let scroll = |reverse_scroll| {
            let mut engine = active();
            engine.config.reverse_scroll = reverse_scroll;
            engine.frame.axes = [0, 0, 22000, 22000];
            let now = Instant::now();
            engine.last_tick = now - Duration::from_millis(100);
            engine.tick(now);
            output::SCROLL.with_borrow(|events| events[0])
        };
        let (x, y) = scroll(false);
        assert_ne!(x, 0);
        assert_ne!(y, 0);
        assert_eq!(scroll(true), (x, -y));
    }

    #[test]
    fn voice_confirmation_cannot_leak_into_enter_or_escape() {
        for (input, code) in [("a", 36), ("b", 53)] {
            let mut engine = active();
            engine.input(&[input.into()], true, true);
            send(&mut engine, &[input]);
            output::KEYS.with_borrow(|events| assert!(events.is_empty()));
            send(&mut engine, &[]);
            send(&mut engine, &[input]);
            output::KEYS.with_borrow(|events| {
                assert!(events.iter().any(|(key, down, _)| *key == code && *down))
            });
        }
    }
    #[test]
    fn legacy_y_becomes_mac_delete_with_other_custom_bindings() {
        for version in 2..=6 {
            let mut config = Config {
                version,
                ..Config::platform_default(false)
            };
            let old_y = if version == 2 {
                Action::RightMouseHold
            } else {
                Action::Shortcut(Shortcut {
                    key: "Delete".into(),
                    modifiers: vec![],
                })
            };
            config.bindings.insert("y".into(), old_y);
            config.bindings.insert("b".into(), Action::None);
            upgrade_for_platform(&mut config, false);
            assert_eq!(
                config.bindings.get("y"),
                Config::platform_default(false).bindings.get("y")
            );
            assert_eq!(config.bindings.get("b"), Some(&Action::None));
            assert!(validate(&config).is_ok());
        }
    }

    #[test]
    fn previous_default_layout_migrates_but_custom_bindings_survive() {
        let mut config = Config {
            version: 1,
            ..Config::platform_default(false)
        };
        for key in ["x", "y", "a", "b"] {
            config.bindings.remove(key);
        }
        config.bindings.remove("options");
        config.bindings.insert("r1".into(), Action::MouseHold);
        let mut custom = config.clone();
        custom.bindings.insert(
            "x".into(),
            Action::Shortcut(Shortcut {
                key: "KeyC".into(),
                modifiers: vec!["cmd".into()],
            }),
        );
        let mut previous = custom.bindings.clone();
        previous.insert(
            "options".into(),
            Config::platform_default(false)
                .bindings
                .remove("options")
                .unwrap(),
        );
        upgrade_for_platform(&mut config, false);
        assert_eq!(config.bindings, Config::platform_default(false).bindings);
        upgrade_for_platform(&mut custom, false);
        assert_eq!(custom.bindings, previous);
        assert_eq!(custom.version, 9);
    }

    #[test]
    fn legacy_plain_enter_on_a_migrates_to_shift_enter_but_custom_a_survives() {
        let mut plain = Config {
            version: 8,
            ..Config::platform_default(false)
        };
        plain.bindings.insert(
            "a".into(),
            Action::Shortcut(Shortcut {
                key: "Enter".into(),
                modifiers: vec![],
            }),
        );
        upgrade_for_platform(&mut plain, false);
        assert_eq!(plain.version, 9);
        assert_eq!(
            plain.bindings.get("a"),
            Some(&Action::Shortcut(Shortcut {
                key: "Enter".into(),
                modifiers: vec!["shift".into()],
            }))
        );
        assert!(validate(&plain).is_ok());

        for custom_a in [
            Action::None,
            Action::Shortcut(Shortcut {
                key: "Space".into(),
                modifiers: vec![],
            }),
        ] {
            let mut custom = Config {
                version: 8,
                ..Config::platform_default(false)
            };
            custom.bindings.insert("a".into(), custom_a.clone());
            upgrade_for_platform(&mut custom, false);
            assert_eq!(custom.version, 9);
            assert_eq!(custom.bindings.get("a"), Some(&custom_a));
            assert!(validate(&custom).is_ok());
        }

        let shift_enter = Shortcut {
            key: "Enter".into(),
            modifiers: vec!["shift".into()],
        };
        assert_eq!(
            shift_enter.label(),
            crate::i18n::t("mapping.key_shift_enter")
        );
    }
    #[test]
    fn triggers_scale_right_stick_scrolling_with_precision_priority() {
        fn scroll_for(triggers: [u8; 2]) -> i32 {
            let mut engine = active();
            engine.frame.axes[2] = 32767;
            engine.frame.triggers = triggers;
            let now = Instant::now();
            engine.last_tick = now - Duration::from_millis(100);
            engine.tick(now);
            output::SCROLL.with_borrow(|events| events[0].0.abs())
        }
        let normal = scroll_for([0, 0]);
        let fast = scroll_for([255, 0]);
        let slow = scroll_for([0, 255]);
        assert!(normal > 0 && fast > normal * 2);
        assert!(slow > 0 && slow < normal / 2);
        assert_eq!(scroll_for([255, 255]), slow);
    }
    #[test]
    fn rule_mouse_scope_blocks_duplicate_default_clicks_and_hot_disable_reentry() {
        let mut engine = active();
        let mut definition: wave_behavior::Definition =
            serde_json::from_str(include_str!("../behaviors/mouse-buttons.json")).unwrap();
        definition.enabled = true;
        engine
            .behaviors
            .install(wave_behavior::Prepared::new(definition, key_code).unwrap());
        engine.behaviors.dispatch(&Frame::default());
        send(&mut engine, &["x"]);
        output::MOUSE.with_borrow(|events| assert_eq!(*events, vec![(0, true)]));
        assert!(!engine.mouse[0]);
        engine.behaviors.enable("mouse-buttons", false).unwrap();
        engine.flush();
        send(&mut engine, &["x"]);
        output::MOUSE.with_borrow(|events| assert_eq!(*events, vec![(0, true), (0, false)]));
        send(&mut engine, &[]);
        send(&mut engine, &["x"]);
        output::MOUSE
            .with_borrow(|events| assert_eq!(*events, vec![(0, true), (0, false), (0, true)]));
    }
    #[test]
    fn disabled_examples_do_not_execute_when_base_mapping_is_empty() {
        for (source, input) in [
            (include_str!("../behaviors/mouse-buttons.json"), "x"),
            (include_str!("../behaviors/app-switcher.json"), "l1"),
        ] {
            let mut engine = active();
            for binding in engine.config.bindings.values_mut() {
                *binding = Action::None;
            }
            let mut definition: wave_behavior::Definition = serde_json::from_str(source).unwrap();
            definition.enabled = true;
            let id = definition.id.clone();
            engine
                .behaviors
                .install(wave_behavior::Prepared::new(definition, key_code).unwrap());
            engine.behaviors.dispatch(&Frame::default());
            send(&mut engine, &[input]);
            let emitted = output::KEYS.with_borrow(|events| !events.is_empty())
                || output::MOUSE.with_borrow(|events| !events.is_empty());
            assert!(emitted, "enabled {id} must produce its own output");
            send(&mut engine, &[]);
            engine.behaviors.enable(&id, false).unwrap();
            engine.flush();
            output::KEYS.with_borrow_mut(Vec::clear);
            output::MOUSE.with_borrow_mut(Vec::clear);
            // All inputs return to neutral before the next press.
            send(&mut engine, &[]);
            send(&mut engine, &[input]);
            engine.last_tick = Instant::now() - Duration::from_millis(100);
            engine.tick(Instant::now());
            send(&mut engine, &[]);
            output::KEYS
                .with_borrow(|events| assert!(events.is_empty(), "disabled {id}: {events:?}"));
            output::MOUSE
                .with_borrow(|events| assert!(events.is_empty(), "disabled {id}: {events:?}"));
            assert_eq!(
                engine.behaviors.snapshots()[0].status,
                wave_behavior::Status::Disabled
            );
        }
    }
    #[test]
    fn script_switcher_owns_input_and_voice_cancels_its_resources() {
        let mut engine = active();
        let mut definition: wave_behavior::Definition =
            serde_json::from_str(include_str!("../behaviors/app-switcher.json")).unwrap();
        definition.enabled = true;
        engine
            .behaviors
            .install(wave_behavior::Prepared::new(definition, key_code).unwrap());
        engine.behaviors.dispatch(&Frame::default());
        send(&mut engine, &["l1"]);
        assert!(engine.switcher.is_none());
        output::KEYS.with_borrow(|events| {
            assert_eq!(
                events
                    .iter()
                    .filter(|(key, down, _)| *key == 48 && *down)
                    .count(),
                1
            )
        });
        let expected_mod = app_switcher_modifier_code_for("macos");
        engine.input(&["l1".into()], true, true);
        output::KEYS.with_borrow(|events| {
            assert!(events.iter().any(|(key, down, _)| *key == 53 && *down));
            assert!(
                events
                    .iter()
                    .any(|(key, down, _)| *key == expected_mod && !down)
            );
        });
    }
    #[test]
    fn app_switcher_modifier_adapts_to_desktop_os() {
        assert_eq!(app_switcher_modifier_code_for("macos"), 55);
        assert_eq!(app_switcher_modifier_code_for("windows"), 58);
        assert_eq!(app_switcher_modifier_code_for("linux"), 58);
    }
    #[test]
    fn precision_trigger_overrides_acceleration() {
        let config = Config::default();
        assert_eq!(speed_multiplier(&config, [0, 0]), 1.0);
        assert_eq!(speed_multiplier(&config, [255, 0]), 3.0);
        assert!((speed_multiplier(&config, [0, 255]) - 0.2).abs() < 0.0001);
        assert!((speed_multiplier(&config, [255, 255]) - 0.2).abs() < 0.0001);
    }
    #[test]
    fn radial_deadzone_and_normalized_diagonal() {
        assert_eq!(velocity(100, -100, 0.15), (0.0, 0.0));
        let (x, y) = velocity(32767, 32767, 0.15);
        assert!((x.hypot(y) - 1.0).abs() < 0.0001);
        assert!(x > 0.0 && y < 0.0);
    }
    #[test]
    fn defaults_round_trip_and_reject_invalid_inputs() {
        let config: Config =
            serde_json::from_slice(&serde_json::to_vec(&Config::default()).unwrap()).unwrap();
        assert!(validate(&config).is_ok());
        let mut invalid = config;
        invalid
            .bindings
            .insert("assistant".into(), Action::AppSwitcher);
        assert!(validate(&invalid).is_err());
    }
}
