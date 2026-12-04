use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use espflash::connection::{Connection, ResetAfterOperation, ResetBeforeOperation};
use espflash::flasher::Flasher;
use espflash::image_format::Segment;
use espflash::target::{Chip, ProgressCallbacks};
use serde::Deserialize;
use serialport::{SerialPortType, UsbPortInfo};
use sha2::{Digest, Sha256};

use crate::network::Command;

const RELEASES_API_URL: &str =
    "https://api.github.com/repos/tentacle-pro/stadia_wave/releases?per_page=15";
const FIRMWARE_TAG_PREFIX: &str = "firmware-v";
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, PartialEq)]
pub struct FirmwareRelease {
    pub version: String,
    pub tag: String,
    pub title: String,
    pub changelog: String,
    pub html_url: String,
    pub published_at: String,
    pub manifest_url: String,
    pub asset_urls: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlashStage {
    Idle,
    Downloading,
    EnteringBootloader,
    WaitingPort,
    Flashing,
    Done,
    Failed(String),
}

impl FlashStage {
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Downloading | Self::EnteringBootloader | Self::WaitingPort | Self::Flashing
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdapterUpdateState {
    pub checking: bool,
    pub check_error: Option<String>,
    pub latest: Option<FirmwareRelease>,
    pub stage: FlashStage,
    pub progress: f32,
    pub status_text: String,
}

impl Default for AdapterUpdateState {
    fn default() -> Self {
        Self {
            checking: false,
            check_error: None,
            latest: None,
            stage: FlashStage::Idle,
            progress: 0.0,
            status_text: String::new(),
        }
    }
}

impl AdapterUpdateState {
    pub fn is_update_available(&self, current_version: Option<&str>) -> bool {
        let Some(latest) = &self.latest else {
            return false;
        };
        let Some(cur) = current_version else {
            return false;
        };
        compare_versions(cur, &latest.version)
    }
}

pub fn compare_versions(current: &str, latest: &str) -> bool {
    let cur_clean = current.trim().trim_start_matches('v');
    let lat_clean = latest.trim().trim_start_matches('v');
    match (
        semver::Version::parse(cur_clean),
        semver::Version::parse(lat_clean),
    ) {
        (Ok(c), Ok(l)) => l > c,
        _ => false,
    }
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
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GithubAssetDto>,
}

#[derive(Debug, Deserialize)]
struct GithubAssetDto {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct FirmwareManifest {
    version: String,
    #[serde(default)]
    chip: String,
    #[serde(default)]
    preserve_nvs: bool,
    parts: Vec<FirmwareManifestPart>,
}

#[derive(Debug, Deserialize)]
struct FirmwareManifestPart {
    path: String,
    offset: String,
    size: usize,
    sha256: String,
}

pub fn parse_firmware_releases_json(json_str: &str) -> Result<Option<FirmwareRelease>> {
    let releases: Vec<GithubReleaseDto> = serde_json::from_str(json_str)
        .with_context(|| crate::i18n::t("app_update.err_parse_releases").to_string())?;
    let mut best: Option<(semver::Version, FirmwareRelease)> = None;

    for rel in releases {
        if rel.draft || rel.prerelease {
            continue;
        }
        let Some(raw_ver) = rel.tag_name.strip_prefix(FIRMWARE_TAG_PREFIX) else {
            continue;
        };
        let Ok(ver) = semver::Version::parse(raw_ver.trim()) else {
            continue;
        };
        let mut asset_urls = BTreeMap::new();
        for a in rel.assets {
            asset_urls.insert(a.name, a.browser_download_url);
        }
        let Some(manifest_url) = asset_urls.get("manifest.json").cloned() else {
            continue;
        };
        let required = [
            "bootloader.bin",
            "partition-table.bin",
            "stadia_wireless_adapter.bin",
        ];
        if !required.iter().all(|name| asset_urls.contains_key(*name)) {
            continue;
        }

        let changelog = rel
            .body
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| crate::i18n::t("app_update.no_notes"))
            .to_string();

        let candidate = FirmwareRelease {
            version: ver.to_string(),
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
            published_at: rel.published_at.unwrap_or_default(),
            manifest_url,
            asset_urls,
        };

        if best.as_ref().is_none_or(|(b, _)| ver > *b) {
            best = Some((ver, candidate));
        }
    }

    Ok(best.map(|(_, rel)| rel))
}

fn parse_hex_offset(raw: &str) -> Result<u32> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).with_context(|| {
            crate::i18n::tf("adapter_update.err_invalid_hex_offset", &[("raw", raw)])
        })
    } else {
        trimmed.parse::<u32>().with_context(|| {
            crate::i18n::tf("adapter_update.err_invalid_part_offset", &[("raw", raw)])
        })
    }
}

pub fn spawn_periodic_checker(shared: Arc<Mutex<AdapterUpdateState>>) {
    std::thread::Builder::new()
        .name("adapter-fw-check".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            loop {
                run_check_now(&shared);
                std::thread::sleep(CHECK_INTERVAL);
            }
        })
        .ok();
}

pub fn trigger_check_now(shared: Arc<Mutex<AdapterUpdateState>>) {
    {
        let mut s = shared.lock().unwrap();
        if s.checking {
            return;
        }
        s.checking = true;
        s.check_error = None;
    }
    std::thread::Builder::new()
        .name("adapter-fw-check-manual".into())
        .spawn(move || {
            run_check_now(&shared);
        })
        .ok();
}

fn run_check_now(shared: &Arc<Mutex<AdapterUpdateState>>) {
    {
        let mut s = shared.lock().unwrap();
        s.checking = true;
        s.check_error = None;
    }

    let result = fetch_latest_firmware_release();
    let mut s = shared.lock().unwrap();
    s.checking = false;
    match result {
        Ok(rel) => {
            s.latest = rel;
            s.check_error = None;
        }
        Err(err) => {
            log::warn!("检查 ESP32-S3 固件更新失败: {err:#}");
            s.check_error = Some(format!("{err:#}"));
        }
    }
}

fn build_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("StadiaWave-Companion")
        .timeout(Duration::from_secs(20))
        .build()
        .with_context(|| crate::i18n::t("app_update.err_http_client").to_string())
}

fn fetch_latest_firmware_release() -> Result<Option<FirmwareRelease>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .with_context(|| crate::i18n::t("app_update.err_async_runtime").to_string())?;
    rt.block_on(async {
        let client = build_http_client()?;
        let resp = client
            .get(RELEASES_API_URL)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .with_context(|| crate::i18n::t("app_update.err_request_api").to_string())?;
        if !resp.status().is_success() {
            bail!(
                "{}",
                crate::i18n::tf(
                    "app_update.err_api_status",
                    &[("status", &resp.status().to_string())]
                )
            );
        }
        let body = resp
            .text()
            .await
            .with_context(|| crate::i18n::t("app_update.err_read_response").to_string())?;
        parse_firmware_releases_json(&body)
    })
}

pub fn start_flash_update(
    shared: Arc<Mutex<AdapterUpdateState>>,
    cmd_tx: tokio::sync::mpsc::UnboundedSender<Command>,
    release: FirmwareRelease,
) {
    {
        let mut s = shared.lock().unwrap();
        if s.stage.is_busy() {
            return;
        }
        s.stage = FlashStage::Downloading;
        s.progress = 0.02;
        s.status_text = crate::i18n::tf(
            "adapter_update.status_downloading_manifest",
            &[("ver", &release.version.to_string())],
        );
    }

    std::thread::Builder::new()
        .name("adapter-fw-flash".into())
        .spawn(move || {
            if let Err(err) = run_flash_pipeline(&shared, &cmd_tx, &release) {
                let msg = format!("{err:#}");
                log::error!("刷写 ESP32-S3 固件失败: {msg}");
                let mut s = shared.lock().unwrap();
                s.stage = FlashStage::Failed(msg.clone());
                s.status_text =
                    crate::i18n::tf("adapter_update.err_upgrade_failed", &[("msg", &msg)]);
            }
        })
        .ok();
}

fn set_flash_status(
    shared: &Arc<Mutex<AdapterUpdateState>>,
    stage: FlashStage,
    progress: f32,
    text: impl Into<String>,
) {
    let mut s = shared.lock().unwrap();
    s.stage = stage;
    s.progress = progress.clamp(0.0, 1.0);
    s.status_text = text.into();
}

fn run_flash_pipeline(
    shared: &Arc<Mutex<AdapterUpdateState>>,
    cmd_tx: &tokio::sync::mpsc::UnboundedSender<Command>,
    release: &FirmwareRelease,
) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .with_context(|| crate::i18n::t("app_update.err_async_runtime").to_string())?;
    let client = build_http_client()?;

    // 1. Download & parse manifest.json
    let manifest_text = rt.block_on(async {
        client
            .get(&release.manifest_url)
            .send()
            .await
            .with_context(|| crate::i18n::t("adapter_update.err_download_manifest").to_string())?
            .error_for_status()
            .with_context(|| crate::i18n::t("adapter_update.err_manifest_status").to_string())?
            .text()
            .await
            .with_context(|| crate::i18n::t("adapter_update.err_read_manifest").to_string())
    })?;
    let manifest: FirmwareManifest = serde_json::from_str(&manifest_text)
        .with_context(|| crate::i18n::t("adapter_update.err_parse_manifest").to_string())?;
    if !manifest.version.is_empty() && manifest.version != release.version {
        bail!(
            "{}",
            crate::i18n::tf(
                "adapter_update.err_manifest_ver",
                &[
                    ("expected", &release.version),
                    ("actual", &manifest.version)
                ]
            )
        );
    }
    if !manifest.chip.is_empty() && manifest.chip != "esp32s3" {
        bail!(
            "{}",
            crate::i18n::tf(
                "adapter_update.err_chip_mismatch",
                &[("chip", &manifest.chip)]
            )
        );
    }
    if manifest.parts.is_empty() {
        bail!("{}", crate::i18n::t("adapter_update.err_no_parts"));
    }

    // 2. Download & SHA-256 verify each binary part (never touching NVS 0x9000)
    let mut downloaded: Vec<(u32, Vec<u8>)> = Vec::with_capacity(manifest.parts.len());
    let total_parts = manifest.parts.len();
    for (idx, part) in manifest.parts.iter().enumerate() {
        let offset = parse_hex_offset(&part.offset)?;
        if offset == 0x9000 {
            bail!("{}", crate::i18n::t("adapter_update.err_nvs_blocked"));
        }
        let Some(url) = release.asset_urls.get(&part.path) else {
            bail!(
                "{}",
                crate::i18n::tf("adapter_update.err_missing_file", &[("path", &part.path)])
            );
        };
        set_flash_status(
            shared,
            FlashStage::Downloading,
            0.05 + 0.25 * (idx as f32 / total_parts as f32),
            crate::i18n::tf(
                "adapter_update.status_downloading_part",
                &[("path", &part.path)],
            ),
        );
        let bytes = rt
            .block_on(async {
                client
                    .get(url)
                    .send()
                    .await
                    .with_context(|| {
                        crate::i18n::tf("adapter_update.err_download_part", &[("path", &part.path)])
                    })?
                    .error_for_status()
                    .with_context(|| {
                        crate::i18n::tf("adapter_update.err_part_status", &[("path", &part.path)])
                    })?
                    .bytes()
                    .await
                    .with_context(|| {
                        crate::i18n::tf("adapter_update.err_read_part", &[("path", &part.path)])
                    })
            })?
            .to_vec();

        if bytes.len() != part.size {
            bail!(
                "{}",
                crate::i18n::tf(
                    "adapter_update.err_part_size",
                    &[
                        ("path", &part.path),
                        ("expected", &part.size.to_string()),
                        ("actual", &bytes.len().to_string())
                    ]
                )
            );
        }
        let actual_sha = hex::encode(Sha256::digest(&bytes));
        if !actual_sha.eq_ignore_ascii_case(&part.sha256) {
            bail!(
                "{}",
                crate::i18n::tf(
                    "adapter_update.err_part_sha256",
                    &[
                        ("path", &part.path),
                        ("expected", &part.sha256),
                        ("actual", &actual_sha)
                    ]
                )
            );
        }
        downloaded.push((offset, bytes));
    }

    // 3. Reboot adapter into USB ROM download mode (if currently connected in HID/XInput mode)
    set_flash_status(
        shared,
        FlashStage::EnteringBootloader,
        0.34,
        crate::i18n::t("adapter_update.status_enter_bootloader"),
    );
    let _ = cmd_tx.send(Command::EnterBootloader);
    std::thread::sleep(Duration::from_millis(600));

    // 4. Wait for ESP32-S3 USB-Serial/JTAG (303A:1001) or UART bridge port
    set_flash_status(
        shared,
        FlashStage::WaitingPort,
        0.38,
        crate::i18n::t("adapter_update.status_wait_port"),
    );
    let (port_name, usb_info) = wait_for_esp32_port(Duration::from_secs(12))?;

    // 5. Connect via espflash & flash segments (preserving NVS at 0x9000)
    set_flash_status(
        shared,
        FlashStage::Flashing,
        0.42,
        crate::i18n::tf(
            "adapter_update.status_connected_port",
            &[("port", &port_name)],
        ),
    );

    let serial = serialport::new(&port_name, 115_200)
        .timeout(Duration::from_secs(3))
        .open_native()
        .with_context(|| {
            crate::i18n::tf("adapter_update.err_open_port", &[("port", &port_name)])
        })?;

    let before_reset = if usb_info.vid == 0x303A && usb_info.pid != 0x1001 {
        ResetBeforeOperation::NoResetNoSync
    } else {
        ResetBeforeOperation::DefaultReset
    };
    let connection = Connection::new(
        serial,
        usb_info,
        ResetAfterOperation::HardReset,
        before_reset,
        460_800,
    );

    let mut flasher = Flasher::connect(
        connection,
        true,
        true,
        false,
        Some(Chip::Esp32s3),
        Some(460_800),
    )
    .map_err(|e| {
        anyhow::anyhow!(
            "{}",
            crate::i18n::tf(
                "adapter_update.err_connect_bootloader",
                &[("err", &e.to_string())]
            )
        )
    })?;

    let segments: Vec<Segment<'_>> = downloaded
        .iter()
        .map(|(addr, data)| Segment::new(*addr, data.as_slice()))
        .collect();

    let total_bytes: usize = downloaded.iter().map(|(_, d)| d.len()).sum();
    let mut cb = UiProgress {
        shared: Arc::clone(shared),
        total_bytes: total_bytes.max(1),
        written_before: 0,
        current_seg_total: 0,
    };

    flasher
        .write_bins_to_flash(&segments, &mut cb)
        .map_err(|e| {
            anyhow::anyhow!(
                "{}",
                crate::i18n::tf("adapter_update.err_write_flash", &[("err", &e.to_string())])
            )
        })?;

    let keep_note = if manifest.preserve_nvs {
        crate::i18n::t("adapter_update.keep_note")
    } else {
        ""
    };
    set_flash_status(
        shared,
        FlashStage::Done,
        1.0,
        crate::i18n::tf(
            "adapter_update.status_flash_done",
            &[("ver", &release.version), ("keep_note", keep_note)],
        ),
    );
    Ok(())
}

struct UiProgress {
    shared: Arc<Mutex<AdapterUpdateState>>,
    total_bytes: usize,
    written_before: usize,
    current_seg_total: usize,
}

impl ProgressCallbacks for UiProgress {
    fn init(&mut self, addr: u32, total: usize) {
        self.current_seg_total = total;
        let pct = 0.45 + 0.50 * (self.written_before as f32 / self.total_bytes as f32);
        set_flash_status(
            &self.shared,
            FlashStage::Flashing,
            pct,
            crate::i18n::tf(
                "adapter_update.status_writing_part",
                &[
                    ("addr", &format!("{addr:X}")),
                    ("total", &total.to_string()),
                ],
            ),
        );
    }

    fn update(&mut self, current: usize) {
        let done = (self.written_before + current).min(self.total_bytes);
        let ratio = done as f32 / self.total_bytes as f32;
        let pct = 0.45 + 0.50 * ratio;
        let mut s = self.shared.lock().unwrap();
        s.progress = pct.clamp(0.0, 0.96);
        s.status_text = crate::i18n::tf(
            "adapter_update.status_flashing_pct",
            &[("pct", &((ratio * 100.0).round() as u32).to_string())],
        );
    }

    fn verifying(&mut self) {
        set_flash_status(
            &self.shared,
            FlashStage::Flashing,
            0.97,
            crate::i18n::t("adapter_update.status_verifying"),
        );
    }

    fn finish(&mut self, _skipped: bool) {
        self.written_before = self.written_before.saturating_add(self.current_seg_total);
    }
}

fn wait_for_esp32_port(timeout: Duration) -> Result<(String, UsbPortInfo)> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(found) = find_esp32_serial_port() {
            return Ok(found);
        }
        if Instant::now() >= deadline {
            bail!("{}", crate::i18n::t("adapter_update.err_port_timeout"));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn find_esp32_serial_port() -> Option<(String, UsbPortInfo)> {
    let ports = serialport::available_ports().ok()?;
    let mut best: Option<(u8, String, UsbPortInfo)> = None;

    for port in ports {
        let SerialPortType::UsbPort(info) = port.port_type else {
            continue;
        };
        // On macOS, /dev/tty.* blocks on DCD; always prefer /dev/cu.*
        #[cfg(target_os = "macos")]
        if port.port_name.starts_with("/dev/tty.") {
            continue;
        }
        let priority = match info.vid {
            0x303A => 0,                   // Espressif native USB-Serial/JTAG or ROM Download
            0x1A86 | 0x10C4 | 0x0403 => 1, // CH343/CH340, CP210x, FTDI UART bridges
            _ => continue,
        };
        if best.as_ref().is_none_or(|(p, _, _)| priority < *p) {
            best = Some((priority, port.port_name, info));
        }
    }

    best.map(|(_, name, info)| (name, info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_releases_filters_firmware_tags_and_picks_highest() {
        let json = r#"[
          {
            "tag_name": "app-v1.0.0",
            "name": "Companion v1.0.0",
            "body": "desktop release",
            "draft": false,
            "prerelease": false,
            "html_url": "https://example.com/app",
            "assets": []
          },
          {
            "tag_name": "firmware-v0.1.2-rc1",
            "name": "Pre",
            "body": "pre",
            "draft": false,
            "prerelease": true,
            "html_url": "https://example.com/pre",
            "assets": [
              {"name": "manifest.json", "browser_download_url": "https://example.com/m"},
              {"name": "bootloader.bin", "browser_download_url": "https://example.com/b"},
              {"name": "partition-table.bin", "browser_download_url": "https://example.com/p"},
              {"name": "stadia_wireless_adapter.bin", "browser_download_url": "https://example.com/a"}
            ]
          },
          {
            "tag_name": "firmware-v0.1.1",
            "name": "Firmware v0.1.1",
            "body": "- feat: version telemetry\n- feat: bootloader cmd",
            "draft": false,
            "prerelease": false,
            "html_url": "https://example.com/fw",
            "assets": [
              {"name": "manifest.json", "browser_download_url": "https://example.com/m1"},
              {"name": "bootloader.bin", "browser_download_url": "https://example.com/b1"},
              {"name": "partition-table.bin", "browser_download_url": "https://example.com/p1"},
              {"name": "stadia_wireless_adapter.bin", "browser_download_url": "https://example.com/a1"}
            ]
          }
        ]"#;

        let rel = parse_firmware_releases_json(json)
            .expect("valid json")
            .expect("should pick firmware-v0.1.1");
        assert_eq!(rel.version, "0.1.1");
        assert_eq!(rel.tag, "firmware-v0.1.1");
        assert!(rel.changelog.contains("bootloader cmd"));
    }

    #[test]
    fn compare_versions_handles_semver() {
        assert!(compare_versions("0.1.0", "0.1.1"));
        assert!(compare_versions("v0.1.0", "0.2.0"));
        assert!(!compare_versions("0.1.1", "0.1.1"));
        assert!(!compare_versions("0.2.0", "0.1.9"));
    }

    #[test]
    fn parse_hex_offset_works() {
        assert_eq!(parse_hex_offset("0x0").unwrap(), 0);
        assert_eq!(parse_hex_offset("0x8000").unwrap(), 0x8000);
        assert_eq!(parse_hex_offset("0x10000").unwrap(), 0x10000);
    }
}
