use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result, bail};
#[cfg(not(test))]
use nsh_core::storage::Storage;

#[cfg(not(test))]
const STORAGE_ENABLED: &str = "obsidian.enabled";
#[cfg(not(test))]
const STORAGE_VAULT: &str = "obsidian.vault";
#[cfg(not(test))]
const STORAGE_HEADING: &str = "obsidian.heading";
#[cfg(not(test))]
const STORAGE_TIMESTAMP: &str = "obsidian.timestamp";

static CONFIG_CACHE: OnceLock<Mutex<ObsidianConfig>> = OnceLock::new();

fn cache() -> &'static Mutex<ObsidianConfig> {
    CONFIG_CACHE.get_or_init(|| Mutex::new(ObsidianConfig::default()))
}

#[cfg(target_os = "macos")]
const MAC_CLI_PATH: &str = "/Applications/Obsidian.app/Contents/MacOS/obsidian-cli";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObsidianConfig {
    pub enabled: bool,
    pub vault: String,
    pub heading: String,
    pub timestamp_prefix: bool,
}

impl Default for ObsidianConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            vault: String::new(),
            heading: "随口录".to_owned(),
            timestamp_prefix: true,
        }
    }
}

/// Load persisted Obsidian settings from NSH Storage into the thread-safe
/// in-memory cache. Must be called on the NSH engine thread at startup.
pub fn init_config() {
    #[cfg(not(test))]
    {
        let def = ObsidianConfig::default();
        let cfg = ObsidianConfig {
            enabled: Storage::get_item(STORAGE_ENABLED).is_none_or(|v| v != "0" && v != "false"),
            vault: Storage::get_item(STORAGE_VAULT).unwrap_or(def.vault),
            heading: Storage::get_item(STORAGE_HEADING).unwrap_or(def.heading),
            timestamp_prefix: Storage::get_item(STORAGE_TIMESTAMP)
                .is_none_or(|v| v != "0" && v != "false"),
        };
        *cache().lock().unwrap() = cfg;
    }
}

/// Read the current Obsidian configuration safely from any thread.
pub fn load_config() -> ObsidianConfig {
    cache().lock().unwrap().clone()
}

/// Persist Obsidian settings on the NSH engine thread and refresh the in-memory cache.
pub fn save_config(cfg: &ObsidianConfig) {
    *cache().lock().unwrap() = cfg.clone();
    #[cfg(not(test))]
    {
        let _ = Storage::set_item(STORAGE_ENABLED, if cfg.enabled { "1" } else { "0" });
        let _ = Storage::set_item(STORAGE_VAULT, cfg.vault.trim());
        let _ = Storage::set_item(STORAGE_HEADING, cfg.heading.trim());
        let _ = Storage::set_item(
            STORAGE_TIMESTAMP,
            if cfg.timestamp_prefix { "1" } else { "0" },
        );
    }
}

fn cli_program() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        if Path::new(MAC_CLI_PATH).is_file() {
            return MAC_CLI_PATH;
        }
    }
    "obsidian"
}

fn run_cli(args: &[String]) -> Result<String> {
    let prog = cli_program();
    let output = Command::new(prog)
        .args(args)
        .output()
        .with_context(|| crate::i18n::tf("obsidian.err_exec_cli", &[("path", prog)]))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let combined = match (stdout.is_empty(), stderr.is_empty()) {
        (false, false) => format!("{stdout}\n{stderr}"),
        (false, true) => stdout.clone(),
        (true, false) => stderr.clone(),
        (true, true) => String::new(),
    };
    if !output.status.success() {
        let detail = if combined.is_empty() {
            output.status.to_string()
        } else {
            combined
        };
        bail!("{detail}");
    }
    if looks_like_cli_error(&combined) {
        bail!("{combined}");
    }
    Ok(stdout)
}

fn looks_like_cli_error(msg: &str) -> bool {
    let lower = msg.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower.starts_with("error:")
        || lower.starts_with("error ")
        || lower.contains("not found")
        || lower.contains("not enabled")
        || lower.contains("not running")
        || lower.contains("unable to")
        || lower.contains("cannot ")
        || lower.contains("failed to")
        || lower.contains("invalid ")
        || lower.contains("missing ")
        || lower.contains("no active ")
        || lower.contains("does not exist")
}

pub fn list_vaults() -> Result<Vec<String>> {
    let out = run_cli(&["vaults".to_owned()])?;
    Ok(parse_vaults(&out))
}

fn parse_vaults(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            // In case a future CLI version outputs "name\tpath", take the vault name before tab.
            line.split('\t').next().unwrap_or(line).trim().to_owned()
        })
        .filter(|name| !name.is_empty())
        .collect()
}

/// Apps that render their own text buffers without exposing macOS AXTextArea
/// (so `voxtmini-ctl focus` reports `editable=false` even when a cursor is active).
const ALWAYS_EDITABLE_APPS: &[&str] = &[
    "sublime text",
    "ghostty",
    "alacritty",
    "kitty",
    "wezterm",
    "wezterm-gui",
    "iterm2",
    "terminal",
    "neovide",
    "zed",
    "emacs",
    "macvim",
    "warp",
];

pub fn is_known_editable_app(app_name: &str) -> bool {
    let lower = app_name.trim().to_ascii_lowercase();
    ALWAYS_EDITABLE_APPS.iter().any(|&known| lower == known)
}

/// Format transcript into a daily-note bullet item, optionally prefixed with `- HH:mm `.
pub fn format_entry(text: &str, timestamp_prefix: bool) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if !timestamp_prefix {
        return trimmed.to_owned();
    }
    let hhmm = local_hhmm();
    if let Some((first, rest)) = trimmed.split_once('\n') {
        let rest_indented = rest
            .lines()
            .map(|l| format!("  {l}"))
            .collect::<Vec<_>>()
            .join("\n");
        if rest_indented.is_empty() {
            format!("- {hhmm} {first}")
        } else {
            format!("- {hhmm} {first}\n{rest_indented}")
        }
    } else {
        format!("- {hhmm} {trimmed}")
    }
}

#[cfg(unix)]
fn local_hhmm() -> String {
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return "00:00".to_owned();
        }
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    }
}

#[cfg(not(unix))]
fn local_hhmm() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mins = (secs / 60) % (24 * 60);
    format!("{:02}:{:02}", mins / 60, mins % 60)
}

/// Append text to today's daily note in the configured Obsidian vault.
/// Returns the vault name actually written to (for UI feedback).
pub fn append_daily(cfg: &ObsidianConfig, text: &str) -> Result<String> {
    let content = format_entry(text, cfg.timestamp_prefix);
    if content.is_empty() {
        bail!("{}", crate::i18n::t("dictation.err_empty_draft"));
    }

    let vault = cfg.vault.trim().to_owned();
    let heading = cfg.heading.trim().trim_start_matches('#').trim();
    let mut args = Vec::new();
    if !vault.is_empty() {
        args.push(format!("vault={vault}"));
    }
    args.push("daily:append".to_owned());
    args.push(format!("content={content}"));
    if !heading.is_empty() {
        args.push(format!("heading={heading}"));
    }

    match run_cli(&args) {
        Ok(_) => Ok(if vault.is_empty() {
            crate::i18n::t("obsidian.active_vault").to_string()
        } else {
            vault
        }),
        Err(first_err) => {
            // If today's daily note doesn't exist yet, create/open it once via `daily` then retry.
            let mut ensure_args = Vec::new();
            if !vault.is_empty() {
                ensure_args.push(format!("vault={vault}"));
            }
            ensure_args.push("daily".to_owned());
            match run_cli(&ensure_args) {
                Ok(_) => {
                    run_cli(&args)?;
                    Ok(if vault.is_empty() {
                        crate::i18n::t("obsidian.active_vault").to_string()
                    } else {
                        vault
                    })
                }
                Err(ensure_err) => {
                    let first = first_err.to_string();
                    let second = ensure_err.to_string();
                    if first == second || second.is_empty() {
                        Err(first_err)
                    } else {
                        bail!("{first} ({second})")
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_vaults_strips_blank_lines_and_paths() {
        let raw = "\nobsidian_vault2\nobsidian_data\t/Users/demo/obsidian_data\n  \n";
        assert_eq!(parse_vaults(raw), vec!["obsidian_vault2", "obsidian_data"]);
    }

    #[test]
    fn format_entry_handles_single_and_multiline() {
        let single = format_entry("  remember to buy coffee  ", false);
        assert_eq!(single, "remember to buy coffee");

        let with_ts = format_entry("line one\nline two", true);
        assert!(with_ts.starts_with("- "));
        assert!(with_ts.contains(" line one\n  line two"));
    }

    #[test]
    fn detects_cli_errors_even_with_zero_exit_code() {
        assert!(looks_like_cli_error("Vault not found."));
        assert!(looks_like_cli_error(
            "Error: Daily notes plugin is not enabled."
        ));
        assert!(looks_like_cli_error(
            "Failed to create daily note: template missing"
        ));
        assert!(!looks_like_cli_error(""));
        assert!(!looks_like_cli_error("obsidian_data"));
    }
}
