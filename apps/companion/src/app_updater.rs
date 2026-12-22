use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use nsh_updater::install::Installation;
use nsh_updater::{Available, Config, Download};
use serde::Deserialize;
use wave_flasher::download::{fetch_github_ordered, ordered_sources};

const RELEASES_API_URL: &str =
    "https://api.github.com/repos/tentacle-pro/stadia_wave/releases?per_page=15";
const APP_TAG_PREFIX: &str = "app-v";
const APP_ID: &str = "dev.stadiawave.companion";
const PUBLIC_KEY: &str = "mgMX+s1dSqwG2OyIRT2MsZXiGjZwXCDT7u1MUVG8oec=";
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, PartialEq)]
pub struct AppRelease {
    pub version: String,
    pub tag: String,
    pub title: String,
    pub changelog: String,
    pub html_url: String,
    pub download_url: String,
    pub sha256: Option<String>,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppUpdateStage {
    Idle,
    Downloading,
    Installing,
    Installed(InstalledUpdate),
    Restarting(InstalledUpdate, Instant),
    RestartNeeded(InstalledUpdate),
    Failed(String),
}

impl AppUpdateStage {
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Downloading | Self::Installing | Self::Installed(_) | Self::Restarting(..)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledUpdate {
    executable: PathBuf,
    version: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppUpdateState {
    pub checking: bool,
    pub check_error: Option<String>,
    pub latest: Option<AppRelease>,
    pub stage: AppUpdateStage,
    pub progress: f32,
    pub status_text: String,
    pub can_install: bool,
}

impl Default for AppUpdateState {
    fn default() -> Self {
        Self {
            checking: false,
            check_error: None,
            latest: None,
            stage: AppUpdateStage::Idle,
            progress: 0.0,
            status_text: String::new(),
            can_install: detect_installation().is_some_and(|i| i.can_install()),
        }
    }
}

impl AppUpdateState {
    pub fn is_update_available(&self) -> bool {
        self.latest.is_some()
    }

    /// Claims an installed update on the UI runtime before requesting app quit.
    pub(crate) fn poll_restart(&mut self, now: Instant) -> Option<PathBuf> {
        match &self.stage {
            AppUpdateStage::Installed(update) => {
                let executable = update.executable.clone();
                self.status_text =
                    crate::i18n::tf("app_update.status_done", &[("ver", &update.version)]);
                self.stage = AppUpdateStage::Restarting(update.clone(), now);
                Some(executable)
            }
            AppUpdateStage::Restarting(_, started)
                if now.duration_since(*started)
                    >= nsh_core::restart::WAIT_LIMIT + Duration::from_secs(2) =>
            {
                self.restart_failed();
                None
            }
            _ => None,
        }
    }

    pub(crate) fn restart_failed(&mut self) {
        if let AppUpdateStage::Restarting(update, _) = &self.stage {
            self.status_text = crate::i18n::tf(
                "app_update.status_restart_needed",
                &[("ver", &update.version)],
            );
            self.stage = AppUpdateStage::RestartNeeded(update.clone());
        }
    }

    pub(crate) fn retry_restart(&mut self) {
        if let AppUpdateStage::RestartNeeded(update) = &self.stage {
            self.stage = AppUpdateStage::Installed(update.clone());
        }
    }
}

pub fn current_app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn current_platform() -> &'static str {
    let os = if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    };
    let arch = if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86_64"
    };
    match (os, arch) {
        ("macos", "aarch64") => "macos-aarch64",
        ("macos", _) => "macos-x86_64",
        ("windows", "aarch64") => "windows-aarch64",
        ("windows", _) => "windows-x86_64",
        ("linux", "aarch64") => "linux-aarch64",
        _ => "linux-x86_64",
    }
}

fn updater_config(manifest_url: Option<&str>) -> Config {
    let mut cfg = Config::default();
    cfg.id = APP_ID.to_string();
    cfg.version = current_app_version().to_string();
    cfg.public_key = Some(PUBLIC_KEY.to_string());
    if let Some(url) = manifest_url {
        cfg.url = Some(url.to_string());
    } else {
        cfg.github = Some("tentacle-pro/stadia_wave".to_string());
    }
    cfg
}

#[cfg(any(not(target_os = "macos"), test))]
fn detect_packaged_directory(exe: &std::path::Path) -> Option<Installation> {
    let exe_dir = exe.parent()?;
    let app_json = exe_dir.join("nsh").join("app.json");
    let text = std::fs::read_to_string(app_json).ok()?;
    let info: serde_json::Value = serde_json::from_str(&text).ok()?;
    if info.get("id").and_then(|v| v.as_str()) == Some(APP_ID) {
        return Installation::directory(exe_dir, exe);
    }
    None
}

fn detect_installation() -> Option<Installation> {
    let cfg_bytes = serde_json::to_vec(&updater_config(None)).ok()?;
    if let Some(inst) = Installation::current(APP_ID, &cfg_bytes) {
        return Some(inst);
    }
    #[cfg(target_os = "macos")]
    {
        let exe = std::env::current_exe().ok()?;
        let macos_dir = exe.parent()?;
        let contents_dir = macos_dir.parent()?;
        let app_dir = contents_dir.parent()?;
        if macos_dir.file_name().and_then(|n| n.to_str()) == Some("MacOS")
            && contents_dir.file_name().and_then(|n| n.to_str()) == Some("Contents")
            && app_dir
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("app"))
        {
            return Installation::directory(app_dir, &exe);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let exe = std::env::current_exe().ok()?;
        if let Some(inst) = detect_packaged_directory(&exe) {
            return Some(inst);
        }
    }
    None
}

#[derive(Debug, Deserialize)]
struct GithubReleaseDto {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GithubAssetDto>,
}

#[derive(Debug, Deserialize)]
struct GithubAssetDto {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Clone)]
pub struct CandidateRelease {
    pub version: semver::Version,
    pub tag: String,
    pub title: String,
    pub changelog: String,
    pub html_url: String,
    pub manifest_url: String,
    pub sig_url: String,
}

pub fn pick_latest_app_release(json_str: &str) -> Result<Option<CandidateRelease>> {
    let releases: Vec<GithubReleaseDto> = serde_json::from_str(json_str)
        .with_context(|| crate::i18n::t("app_update.err_parse_releases").to_string())?;
    let mut best: Option<CandidateRelease> = None;

    for rel in releases {
        if rel.draft || rel.prerelease {
            continue;
        }
        let Some(raw_ver) = rel.tag_name.strip_prefix(APP_TAG_PREFIX) else {
            continue;
        };
        let Ok(ver) = semver::Version::parse(raw_ver.trim()) else {
            continue;
        };
        let mut assets = BTreeMap::new();
        for a in rel.assets {
            assets.insert(a.name, a.browser_download_url);
        }
        let Some(manifest_url) = assets.get("latest.json").cloned() else {
            continue;
        };
        let Some(sig_url) = assets.get("latest.json.sig").cloned() else {
            continue;
        };
        let changelog = rel
            .body
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| crate::i18n::t("app_update.no_notes"))
            .to_string();
        let candidate = CandidateRelease {
            version: ver.clone(),
            tag: rel.tag_name.clone(),
            title: rel
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&rel.tag_name)
                .to_string(),
            changelog,
            html_url: rel.html_url,
            manifest_url,
            sig_url,
        };
        if best.as_ref().is_none_or(|b| ver > b.version) {
            best = Some(candidate);
        }
    }

    Ok(best)
}

pub fn verify_manifest_with_nsh(
    manifest_bytes: &[u8],
    sig_bytes: &[u8],
    manifest_url: &str,
    platform: &str,
) -> Result<Option<Available>> {
    let cfg = updater_config(Some(manifest_url));
    cfg.check(manifest_bytes, Some(sig_bytes), platform)
        .map_err(|e| {
            anyhow::anyhow!(
                "{}",
                crate::i18n::tf("app_update.err_verify_manifest", &[("err", &e.to_string())])
            )
        })
}

pub fn spawn_periodic_checker(shared: Arc<Mutex<AppUpdateState>>) {
    std::thread::Builder::new()
        .name("app-update-check".into())
        .spawn(move || {
            if let Some(installation) = detect_installation() {
                installation.remove_leftovers();
            }
            std::thread::sleep(Duration::from_secs(4));
            loop {
                if begin_check(&shared) {
                    run_check_now(&shared);
                }
                std::thread::sleep(CHECK_INTERVAL);
            }
        })
        .ok();
}

pub fn trigger_check_now(shared: Arc<Mutex<AppUpdateState>>) {
    if !begin_check(&shared) {
        return;
    }
    let worker_state = Arc::clone(&shared);
    if let Err(error) = std::thread::Builder::new()
        .name("app-update-check-manual".into())
        .spawn(move || run_check_now(&worker_state))
    {
        log::warn!("Failed to start update check: {error}");
        let mut state = shared.lock().unwrap();
        state.checking = false;
        state.check_error = Some(crate::i18n::t("app_update.err_start_check").to_string());
    }
}

fn begin_check(shared: &Mutex<AppUpdateState>) -> bool {
    let mut state = shared.lock().unwrap();
    if state.checking {
        return false;
    }
    state.checking = true;
    state.check_error = None;
    true
}

fn run_check_now(shared: &Mutex<AppUpdateState>) {
    let result = fetch_latest_app_release();
    let mut s = shared.lock().unwrap();
    s.checking = false;
    match result {
        Ok(rel) => {
            s.latest = rel;
            s.check_error = None;
        }
        Err(err) => {
            log::warn!("检查 Wave Companion 更新失败: {err:#}");
            s.check_error = Some(format!("{err:#}"));
        }
    }
}

fn build_http_client() -> Result<reqwest::Client> {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::ACCEPT,
        reqwest::header::HeaderValue::from_static("application/vnd.github+json"),
    );
    reqwest::Client::builder()
        .user_agent("StadiaWave-Companion")
        .default_headers(headers)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .with_context(|| crate::i18n::t("app_update.err_http_client").to_string())
}

fn build_download_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("StadiaWave-Companion")
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(600))
        .build()
        .with_context(|| crate::i18n::t("app_update.err_http_client").to_string())
}

fn prefer_mirror_for_locale() -> bool {
    crate::i18n::current_locale() == crate::i18n::Locale::ZhHans
}

fn fetch_latest_app_release() -> Result<Option<AppRelease>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .with_context(|| crate::i18n::t("app_update.err_async_runtime").to_string())?;

    rt.block_on(async {
        let client = build_http_client()?;
        let prefer_mirror = prefer_mirror_for_locale();
        let Some(cand) = fetch_github_ordered(
            &client,
            &[RELEASES_API_URL],
            prefer_mirror,
            4 * 1024 * 1024,
            |bytes| pick_latest_app_release(std::str::from_utf8(&bytes)?),
        )
        .await
        .with_context(|| crate::i18n::t("app_update.err_request_api").to_string())?
        else {
            return Ok(None);
        };

        let cur =
            semver::Version::parse(current_app_version()).unwrap_or(semver::Version::new(0, 0, 0));
        if cand.version <= cur {
            return Ok(None);
        }

        let manifest_bytes = fetch_github_ordered(
            &client,
            &[&cand.manifest_url],
            prefer_mirror,
            256 * 1024,
            Ok,
        )
        .await
        .with_context(|| crate::i18n::t("app_update.err_download_latest").to_string())?;

        let sig_bytes =
            fetch_github_ordered(&client, &[&cand.sig_url], prefer_mirror, 16 * 1024, Ok)
                .await
                .with_context(|| crate::i18n::t("app_update.err_download_sig").to_string())?;

        let Some(avail) = verify_manifest_with_nsh(
            &manifest_bytes,
            &sig_bytes,
            &cand.manifest_url,
            current_platform(),
        )?
        else {
            return Ok(None);
        };

        let changelog = avail
            .notes
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or(cand.changelog);

        Ok(Some(AppRelease {
            version: avail.version,
            tag: cand.tag,
            title: cand.title,
            changelog,
            html_url: cand.html_url,
            download_url: avail.url,
            sha256: avail.sha256,
            size: avail.size,
        }))
    })
}

pub fn start_app_update(shared: Arc<Mutex<AppUpdateState>>, release: AppRelease) {
    {
        let mut s = shared.lock().unwrap();
        if s.stage.is_busy() || matches!(s.stage, AppUpdateStage::RestartNeeded(_)) {
            return;
        }
        s.stage = AppUpdateStage::Downloading;
        s.progress = 0.02;
        s.status_text = crate::i18n::tf(
            "app_update.status_downloading_ver",
            &[("ver", &release.version.to_string())],
        );
    }

    let worker_state = shared.clone();
    if let Err(error) = std::thread::Builder::new()
        .name("app-update-install".into())
        .spawn(move || {
            if let Err(error) = run_install_pipeline(&worker_state, &release) {
                set_install_error(&worker_state, format!("{error:#}"));
            }
        })
    {
        set_install_error(&shared, error.to_string());
    }
}

fn set_install_error(shared: &Mutex<AppUpdateState>, message: String) {
    log::error!("Wave Companion 自动更新失败: {message}");
    let mut state = shared.lock().unwrap();
    state.status_text = crate::i18n::tf("app_update.err_update_failed", &[("msg", &message)]);
    state.stage = AppUpdateStage::Failed(message);
}

fn set_status(
    shared: &Arc<Mutex<AppUpdateState>>,
    stage: AppUpdateStage,
    progress: f32,
    text: impl Into<String>,
) {
    let mut s = shared.lock().unwrap();
    s.stage = stage;
    s.progress = progress.clamp(0.0, 1.0);
    s.status_text = text.into();
}

fn archive_extension(url: &str) -> &'static str {
    if url.ends_with(".zip") {
        "zip"
    } else {
        "tar.gz"
    }
}

fn run_install_pipeline(shared: &Arc<Mutex<AppUpdateState>>, release: &AppRelease) -> Result<()> {
    let Some(installation) = detect_installation() else {
        bail!("{}", crate::i18n::t("app_update.err_dev_run"));
    };
    if !installation.can_install() {
        bail!("{}", crate::i18n::t("app_update.err_no_write_perm"));
    }
    installation.remove_leftovers();

    let temp_dir =
        std::env::temp_dir().join(format!("stadiawave-app-update-{}", std::process::id()));
    std::fs::create_dir_all(&temp_dir)
        .with_context(|| crate::i18n::t("app_update.err_temp_dir").to_string())?;
    let archive_path: PathBuf = temp_dir.join(format!(
        "wave-companion-{}.{}",
        release.version,
        archive_extension(&release.download_url)
    ));

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .with_context(|| crate::i18n::t("app_update.err_async_runtime").to_string())?;

    rt.block_on(async {
        let client = build_download_client()?;
        let prefer_mirror = prefer_mirror_for_locale();
        let candidate_urls = ordered_sources(&[&release.download_url], prefer_mirror);
        let mut last_err: Option<anyhow::Error> = None;

        for url in candidate_urls {
            let attempt: Result<()> = async {
                let mut resp = client
                    .get(&url)
                    .send()
                    .await
                    .with_context(|| crate::i18n::t("app_update.err_download_pkg").to_string())?
                    .error_for_status()
                    .with_context(|| crate::i18n::t("app_update.err_pkg_status").to_string())?;

                let total = release.size.or_else(|| resp.content_length());
                let mut dl = release
                    .sha256
                    .as_deref()
                    .map(|sha| Download::new(sha, total));
                let mut file = std::fs::File::create(&archive_path)
                    .with_context(|| crate::i18n::t("app_update.err_create_file").to_string())?;
                let mut received_total: u64 = 0;

                while let Some(chunk) = resp
                    .chunk()
                    .await
                    .with_context(|| crate::i18n::t("app_update.err_read_stream").to_string())?
                {
                    if let Some(d) = dl.as_mut() {
                        received_total = d.update(&chunk).map_err(|e| {
                            anyhow::anyhow!(
                                "{}",
                                crate::i18n::tf(
                                    "app_update.err_verify_pkg",
                                    &[("err", &e.to_string())]
                                )
                            )
                        })?;
                    } else {
                        received_total = received_total.saturating_add(chunk.len() as u64);
                    }
                    file.write_all(&chunk)
                        .with_context(|| crate::i18n::t("app_update.err_write_pkg").to_string())?;
                    if let Some(t) = total.filter(|&v| v > 0) {
                        let ratio = (received_total as f64 / t as f64).clamp(0.0, 1.0) as f32;
                        set_status(
                            shared,
                            AppUpdateStage::Downloading,
                            0.05 + 0.75 * ratio,
                            crate::i18n::tf(
                                "app_update.status_downloading_pct",
                                &[("pct", &((ratio * 100.0).round() as u32).to_string())],
                            ),
                        );
                    }
                }
                file.flush()
                    .with_context(|| crate::i18n::t("app_update.err_flush_pkg").to_string())?;
                if let Some(d) = dl {
                    d.finish().map_err(|e| {
                        anyhow::anyhow!(
                            "{}",
                            crate::i18n::tf("app_update.err_sha256", &[("err", &e.to_string())])
                        )
                    })?;
                }
                Ok(())
            }
            .await;

            match attempt {
                Ok(()) => return Ok::<(), anyhow::Error>(()),
                Err(err) => {
                    log::warn!("App update download failed from {url}: {err:#}");
                    let _ = std::fs::remove_file(&archive_path);
                    last_err = Some(err);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("No download sources configured")))
    })?;

    set_status(
        shared,
        AppUpdateStage::Installing,
        0.88,
        crate::i18n::t("app_update.status_replacing"),
    );
    let executable = installation.install(&archive_path).map_err(|e| {
        anyhow::anyhow!(
            "{}",
            crate::i18n::tf("app_update.err_replace", &[("err", &e.to_string())])
        )
    })?;

    let _ = std::fs::remove_dir_all(&temp_dir);
    set_status(
        shared,
        AppUpdateStage::Installed(InstalledUpdate {
            executable,
            version: release.version.clone(),
        }),
        1.0,
        crate::i18n::t("app_update.status_restart_ready"),
    );
    Ok(())
}

pub(crate) fn launch_after_exit(executable: &Path) -> std::io::Result<()> {
    if !executable.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Installed executable is missing: {}", executable.display()),
        ));
    }
    let mut command = relaunch_command(executable, std::process::id());
    command.args(std::env::args_os().skip(1));
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command.spawn().map(drop)
}

#[cfg(unix)]
fn relaunch_command(executable: &Path, old_pid: u32) -> std::process::Command {
    use std::os::unix::process::CommandExt;

    // Keep the installed path and arguments out of the script source. The
    // helper exits if shutdown stalls, so a retry cannot open a second app.
    let script = r#"
        pid="$1"
        remaining="$2"
        shift 2
        while kill -0 "$pid" 2>/dev/null; do
            [ "$remaining" -gt 0 ] || exit 1
            sleep 0.1
            remaining=$((remaining - 1))
        done
        exec "$@"
    "#;
    let mut command = std::process::Command::new("/bin/sh");
    command
        .args(["-c", script, "stadiawave-relaunch"])
        .arg(old_pid.to_string())
        .arg((nsh_core::restart::WAIT_LIMIT.as_millis() / 100).to_string());
    if let Some(bundle) = mac_app_bundle(executable) {
        command
            .args(["/usr/bin/open", "-n"])
            .arg(bundle)
            .arg("--args");
    } else {
        command.arg(executable);
    }
    command.process_group(0);
    command
}

#[cfg(unix)]
fn mac_app_bundle(executable: &Path) -> Option<&Path> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension()?.eq_ignore_ascii_case("app"))
    .then_some(bundle)
}

#[cfg(target_os = "windows")]
fn relaunch_command(executable: &Path, old_pid: u32) -> std::process::Command {
    let mut command = std::process::Command::new(executable);
    command.env(nsh_core::restart::WAIT_FOR_ENV, old_pid.to_string());
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_update_is_restarted_once_and_can_retry_without_reinstalling() {
        let update = InstalledUpdate {
            executable: PathBuf::from("new-installation").join("Wave Companion"),
            version: "1.2.3".into(),
        };
        let mut state = AppUpdateState {
            stage: AppUpdateStage::Installed(update.clone()),
            ..Default::default()
        };
        let now = Instant::now();

        assert_eq!(state.poll_restart(now), Some(update.executable.clone()));
        assert!(state.stage.is_busy());
        assert_eq!(state.poll_restart(now), None);

        let timed_out = now + nsh_core::restart::WAIT_LIMIT + Duration::from_secs(2);
        assert_eq!(state.poll_restart(timed_out), None);
        assert_eq!(state.stage, AppUpdateStage::RestartNeeded(update.clone()));
        assert!(!state.stage.is_busy());
        state.retry_restart();
        assert_eq!(
            state.poll_restart(timed_out),
            Some(update.executable.clone())
        );
        state.restart_failed();
        assert_eq!(state.stage, AppUpdateStage::RestartNeeded(update));
    }

    #[cfg(unix)]
    #[test]
    fn relaunch_helper_waits_for_old_process_and_preserves_arguments() {
        use std::process::{Command, Stdio};

        let mut old = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let argument = "updated app's argument with spaces";
        let mut helper = relaunch_command(Path::new("/usr/bin/printf"), old.id())
            .args(["%s", argument])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        std::thread::sleep(Duration::from_millis(150));
        let premature_exit = helper.try_wait().unwrap();
        drop(old.stdin.take());
        old.wait().unwrap();
        let output = helper.wait_with_output().unwrap();
        assert!(premature_exit.is_none());
        assert!(output.status.success());
        assert_eq!(output.stdout, argument.as_bytes());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn relaunch_uses_the_installed_bundle_even_if_it_was_renamed() {
        let executable = Path::new("/Applications/New Companion.app/Contents/MacOS/New Companion");
        let command = relaunch_command(executable, 42);
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args[args.len() - 2], "/Applications/New Companion.app");
        assert_eq!(args[args.len() - 1], "--args");
    }

    #[test]
    fn update_check_rejects_overlap_and_can_retry() {
        let shared = Mutex::new(AppUpdateState {
            check_error: Some("previous failure".into()),
            ..Default::default()
        });

        assert!(begin_check(&shared));
        assert!(!begin_check(&shared));

        let mut state = shared.lock().unwrap();
        assert!(state.checking);
        assert!(state.check_error.is_none());
        state.checking = false;
        drop(state);

        assert!(begin_check(&shared));
    }

    #[test]
    fn pick_latest_app_release_ignores_firmware_tags() {
        let json = r#"[
          {
            "tag_name": "firmware-v9.9.9",
            "name": "Firmware v9.9.9",
            "body": "fw",
            "draft": false,
            "prerelease": false,
            "html_url": "https://example.com/fw",
            "assets": [
              {"name": "manifest.json", "browser_download_url": "https://example.com/m"}
            ]
          },
          {
            "tag_name": "app-v0.2.0",
            "name": "Wave Companion v0.2.0",
            "body": "- feat: auto update",
            "draft": false,
            "prerelease": false,
            "html_url": "https://example.com/app",
            "assets": [
              {"name": "latest.json", "browser_download_url": "https://example.com/latest.json"},
              {"name": "latest.json.sig", "browser_download_url": "https://example.com/latest.json.sig"}
            ]
          }
        ]"#;

        let cand = pick_latest_app_release(json)
            .expect("valid json")
            .expect("should pick app-v0.2.0");
        assert_eq!(cand.version, semver::Version::new(0, 2, 0));
        assert_eq!(cand.tag, "app-v0.2.0");
        assert!(cand.changelog.contains("auto update"));
    }

    #[test]
    fn detect_packaged_dir_matches_matching_app_json_id() {
        let root = std::env::temp_dir().join(format!("stadiawave-upd-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let nsh_dir = root.join("nsh");
        std::fs::create_dir_all(&nsh_dir).unwrap();
        let exe = root.join("StadiaWave Companion.exe");
        std::fs::write(&exe, b"").unwrap();

        // Missing app.json -> None
        assert!(detect_packaged_directory(&exe).is_none());

        // Mismatched id -> None
        std::fs::write(nsh_dir.join("app.json"), r#"{"id":"other.app"}"#).unwrap();
        assert!(detect_packaged_directory(&exe).is_none());

        // Matching id -> Some(Installation)
        std::fs::write(
            nsh_dir.join("app.json"),
            format!(r#"{{"id":"{APP_ID}","version":"0.1.5"}}"#),
        )
        .unwrap();
        let inst = detect_packaged_directory(&exe).expect("packaged dir should match");
        assert!(inst.can_install());

        let _ = std::fs::remove_dir_all(&root);
    }
}
