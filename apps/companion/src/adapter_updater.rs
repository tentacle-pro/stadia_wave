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
use wave_flasher::{download::fetch_github_ordered, sha256_hex};

use crate::network::Command;

const RELEASES_API_URL: &str =
    "https://api.github.com/repos/tentacle-pro/stadia_wave/releases?per_page=15";
const FIRMWARE_TAG_PREFIX: &str = "firmware-v";
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const MAX_RELEASES_BYTES: usize = 8 * 1024 * 1024;
const MAX_MANIFEST_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct FirmwareRelease {
    pub version: String,
    pub tag: String,
    pub title: String,
    pub changelog: String,
    pub html_url: String,
    pub published_at: String,
    pub manifest_url: String,
    pub manifest_sha256: Option<String>,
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
    pub logs: Vec<String>,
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
            logs: Vec::new(),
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
    digest: Option<String>,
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
        let mut manifest_sha256 = None;
        for a in rel.assets {
            if a.name == "manifest.json" {
                manifest_sha256 = a
                    .digest
                    .as_deref()
                    .and_then(|digest| digest.strip_prefix("sha256:"))
                    .map(str::to_owned);
            }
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
            manifest_sha256,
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

pub fn reset_if_finished(shared: &Arc<Mutex<AdapterUpdateState>>) {
    let mut s = shared.lock().unwrap();
    if matches!(s.stage, FlashStage::Done | FlashStage::Failed(_)) {
        s.stage = FlashStage::Idle;
        s.progress = 0.0;
        s.status_text.clear();
        s.logs.clear();
    }
}

pub fn spawn_periodic_checker(shared: Arc<Mutex<AdapterUpdateState>>) {
    std::thread::Builder::new()
        .name("adapter-fw-check".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            loop {
                if begin_check(&shared) {
                    run_check_now(&shared);
                }
                std::thread::sleep(CHECK_INTERVAL);
            }
        })
        .ok();
}

pub fn trigger_check_now(shared: Arc<Mutex<AdapterUpdateState>>) {
    if !begin_check(&shared) {
        return;
    }
    let worker_state = Arc::clone(&shared);
    if let Err(error) = std::thread::Builder::new()
        .name("adapter-fw-check-manual".into())
        .spawn(move || run_check_now(&worker_state))
    {
        log::warn!("Failed to start update check: {error}");
        let mut state = shared.lock().unwrap();
        state.checking = false;
        state.check_error = Some(crate::i18n::t("app_update.err_start_check").to_string());
    }
}

fn begin_check(shared: &Mutex<AdapterUpdateState>) -> bool {
    let mut state = shared.lock().unwrap();
    if state.checking {
        return false;
    }
    state.checking = true;
    state.check_error = None;
    true
}

fn run_check_now(shared: &Mutex<AdapterUpdateState>) {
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
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::ACCEPT,
        reqwest::header::HeaderValue::from_static("application/vnd.github+json"),
    );
    reqwest::Client::builder()
        .user_agent("StadiaWave-Companion")
        .default_headers(headers)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .with_context(|| crate::i18n::t("app_update.err_http_client").to_string())
}

fn build_download_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("StadiaWave-Companion")
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(180))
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
        let prefer_mirror = crate::i18n::current_locale() == crate::i18n::Locale::ZhHans;
        fetch_github_ordered(
            &client,
            &[RELEASES_API_URL],
            prefer_mirror,
            MAX_RELEASES_BYTES,
            |bytes| parse_firmware_releases_json(std::str::from_utf8(&bytes)?),
        )
        .await
        .with_context(|| crate::i18n::t("app_update.err_request_api").to_string())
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
        s.logs.clear();
        s.status_text = crate::i18n::tf(
            "adapter_update.status_downloading_manifest",
            &[("ver", &release.version.to_string())],
        );
    }

    std::thread::Builder::new()
        .name("adapter-fw-flash".into())
        .spawn(move || {
            push_flash_log(&shared, format!("开始升级至 v{}", release.version));
            if let Err(err) = run_flash_pipeline(&shared, &cmd_tx, &release) {
                let msg = format!("{err:#}");
                push_flash_log(&shared, format!("ERROR: {msg}"));
                log::error!("刷写 ESP32-S3 固件失败: {msg}");
                let mut s = shared.lock().unwrap();
                s.stage = FlashStage::Failed(msg.clone());
                s.status_text =
                    crate::i18n::tf("adapter_update.err_upgrade_failed", &[("msg", &msg)]);
            }
        })
        .ok();
}

fn push_flash_log(shared: &Arc<Mutex<AdapterUpdateState>>, msg: impl Into<String>) {
    let line = msg.into();
    crate::diag_log::push("FLASH", line.clone());
    let mut s = shared.lock().unwrap();
    if s.logs.len() >= 120 {
        s.logs.remove(0);
    }
    s.logs.push(line);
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

fn parse_firmware_manifest(bytes: &[u8], release: &FirmwareRelease) -> Result<FirmwareManifest> {
    if let Some(expected) = &release.manifest_sha256 {
        let actual = sha256_hex(bytes);
        anyhow::ensure!(
            actual.eq_ignore_ascii_case(expected),
            "{}",
            crate::i18n::tf(
                "adapter_update.err_part_sha256",
                &[
                    ("path", "manifest.json"),
                    ("expected", expected),
                    ("actual", &actual)
                ]
            )
        );
    }
    let manifest: FirmwareManifest = serde_json::from_slice(bytes)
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
    Ok(manifest)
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
    let client = build_download_client()?;
    let prefer_mirror = crate::i18n::current_locale() == crate::i18n::Locale::ZhHans;

    let manifest = rt
        .block_on(fetch_github_ordered(
            &client,
            &[&release.manifest_url],
            prefer_mirror,
            MAX_MANIFEST_BYTES,
            |bytes| parse_firmware_manifest(&bytes, release),
        ))
        .with_context(|| crate::i18n::t("adapter_update.err_download_manifest").to_string())?;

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
            .block_on(fetch_github_ordered(
                &client,
                &[url],
                prefer_mirror,
                part.size,
                |bytes| {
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
                    let actual_sha = sha256_hex(&bytes);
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
                    Ok(bytes)
                },
            ))
            .with_context(|| {
                crate::i18n::tf("adapter_update.err_download_part", &[("path", &part.path)])
            })?;
        downloaded.push((offset, bytes));
    }

    // 3. Reboot adapter into USB ROM download mode (skip if 0x303A download port is already present)
    if find_esp32_serial_port(true).is_none() {
        push_flash_log(
            shared,
            "未检测到 0x303A 下载口，发送 EnterBootloader 软重启指令",
        );
        set_flash_status(
            shared,
            FlashStage::EnteringBootloader,
            0.34,
            crate::i18n::t("adapter_update.status_enter_bootloader"),
        );
        let _ = cmd_tx.send(Command::EnterBootloader);
        std::thread::sleep(Duration::from_millis(600));
    } else {
        push_flash_log(shared, "已检测到 0x303A 下载口，跳过 EnterBootloader 指令");
    }

    // 4. Wait for ESP32-S3 native USB download port (0x303A) first so we never prematurely
    // grab an unrelated/dev-board UART bridge while the chip is still re-enumerating.
    set_flash_status(
        shared,
        FlashStage::WaitingPort,
        0.38,
        crate::i18n::t("adapter_update.status_wait_port"),
    );
    let (port_name, usb_info) = wait_for_esp32_port(Duration::from_secs(12))?;
    push_flash_log(
        shared,
        format!(
            "选中串口: {port_name} (VID={:04X}, PID={:04X})",
            usb_info.vid, usb_info.pid
        ),
    );
    // Give macOS/Windows USB CDC ACM driver a brief settle window after enumeration.
    if usb_info.vid == 0x303A {
        std::thread::sleep(Duration::from_millis(400));
    }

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

    let mut flasher = connect_esp32s3_flasher(shared, &port_name, &usb_info)?;

    // On ESP32-S3 USB-OTG ROM Download (303A:0009), the ROM USB stack is CPU-polled;
    // erasing a 1.3MB app partition in one FLASH_BEGIN call blocks USB polling for ~5s and
    // triggers macOS EPIPE (Broken pipe). Split segments into 128KB (0x20000) sector-aligned
    // chunks so every erase finishes in <0.4s and USB-OTG stays alive.
    let mut segments: Vec<Segment<'_>> = Vec::new();
    let chunk_limit: usize = if usb_info.vid == 0x303A && usb_info.pid != 0x1001 {
        0x20000 // 128 KiB (4 KiB sector-aligned)
    } else {
        usize::MAX
    };
    for (addr, data) in &downloaded {
        if data.len() <= chunk_limit {
            segments.push(Segment::new(*addr, data.as_slice()));
        } else {
            let mut off = 0usize;
            while off < data.len() {
                let end = (off + chunk_limit).min(data.len());
                segments.push(Segment::new(*addr + off as u32, &data[off..end]));
                off = end;
            }
        }
    }

    let total_bytes: usize = downloaded.iter().map(|(_, d)| d.len()).sum();
    let segment_sizes: Vec<usize> = segments.iter().map(|s| s.data.len()).collect();
    let mut cb = UiProgress {
        shared: Arc::clone(shared),
        total_bytes: total_bytes.max(1),
        segment_sizes,
        seg_idx: 0,
        written_before: 0,
        current_seg_bytes: 0,
        current_seg_chunks: 1,
        last_ui_update: Instant::now() - Duration::from_secs(1),
    };

    // Immediately disable ESP32-S3 RTC WDT and enable SWD (Super Watchdog) auto-feed.
    // espflash 4.7.0 only disables RTC WDT and misses SWD, so on USB-Serial/JTAG (303A:1001)
    // SWD fires ~2-3s into flashing and resets the chip mid-transfer (Broken pipe).
    if usb_info.vid == 0x303A {
        const RTC_CNTL_WDTCONFIG0_REG: u32 = 0x6000_8098;
        const RTC_CNTL_WDTWPROTECT_REG: u32 = 0x6000_80B0;
        const RTC_CNTL_WDT_WKEY: u32 = 0x50D8_3AA1;
        const RTC_CNTL_SWD_CONF_REG: u32 = 0x6000_80B4;
        const RTC_CNTL_SWD_WPROTECT_REG: u32 = 0x6000_80B8;
        const RTC_CNTL_SWD_WKEY: u32 = 0x8F1D_312A;
        const RTC_CNTL_SWD_AUTO_FEED_EN: u32 = 1 << 31;

        let conn = flasher.connection();
        let _ = conn.write_reg(RTC_CNTL_WDTWPROTECT_REG, RTC_CNTL_WDT_WKEY, None);
        let _ = conn.write_reg(RTC_CNTL_WDTCONFIG0_REG, 0, None);
        let _ = conn.write_reg(RTC_CNTL_WDTWPROTECT_REG, 0, None);

        let _ = conn.write_reg(RTC_CNTL_SWD_WPROTECT_REG, RTC_CNTL_SWD_WKEY, None);
        let swd_res = conn.read_reg(RTC_CNTL_SWD_CONF_REG).and_then(|val| {
            conn.write_reg(RTC_CNTL_SWD_CONF_REG, val | RTC_CNTL_SWD_AUTO_FEED_EN, None)
        });
        let _ = conn.write_reg(RTC_CNTL_SWD_WPROTECT_REG, 0, None);
        push_flash_log(
            shared,
            format!("关闭 RTC WDT 并开启 SWD 自动喂狗: {swd_res:?}"),
        );
    }

    push_flash_log(
        shared,
        format!(
            "开始写入 {} 个分区（共 {} 字节）...",
            segments.len(),
            total_bytes
        ),
    );
    flasher
        .write_bins_to_flash(&segments, &mut cb)
        .map_err(|e| {
            push_flash_log(shared, format!("write_bins_to_flash 失败: {e:?}"));
            anyhow::anyhow!(
                "{}",
                crate::i18n::tf(
                    "adapter_update.err_write_flash",
                    &[("err", &format!("{e:?}"))]
                )
            )
        })?;
    push_flash_log(shared, "write_bins_to_flash 全部写入完成！");

    // Clear RTC_CNTL_OPTION1_REG (RTC_CNTL_FORCE_DOWNLOAD_BOOT) AFTER all partitions are
    // safely written, then trigger an RTC WDT full-chip reset (same as esptool watchdog_reset)
    // so the adapter cleanly re-enumerates straight into the newly flashed firmware.
    if usb_info.vid == 0x303A {
        const ESP32S3_RTC_CNTL_OPTION1_REG: u32 = 0x6000_812C;
        const RTC_CNTL_WDTCONFIG0_REG: u32 = 0x6000_8098;
        const RTC_CNTL_WDTCONFIG1_REG: u32 = 0x6000_809C;
        const RTC_CNTL_WDTWPROTECT_REG: u32 = 0x6000_80B0;
        const RTC_CNTL_WDT_WKEY: u32 = 0x50D8_3AA1;

        let conn = flasher.connection();
        let clr_res = conn.write_reg(ESP32S3_RTC_CNTL_OPTION1_REG, 0, None);
        push_flash_log(
            shared,
            format!("清除 RTC_CNTL_FORCE_DOWNLOAD_BOOT: {clr_res:?}"),
        );
        push_flash_log(shared, "触发 RTC WDT 硬件复位进入新固件...");
        let _ = conn.write_reg(RTC_CNTL_WDTWPROTECT_REG, RTC_CNTL_WDT_WKEY, None);
        let _ = conn.write_reg(RTC_CNTL_WDTCONFIG1_REG, 2000, None);
        let _ = conn.write_reg(
            RTC_CNTL_WDTCONFIG0_REG,
            (1u32 << 31) | (5u32 << 28) | (1u32 << 8) | 2,
            None,
        );
        let _ = conn.write_reg(RTC_CNTL_WDTWPROTECT_REG, 0, None);
    }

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
    segment_sizes: Vec<usize>,
    seg_idx: usize,
    written_before: usize,
    current_seg_bytes: usize,
    current_seg_chunks: usize,
    last_ui_update: Instant,
}

impl ProgressCallbacks for UiProgress {
    fn init(&mut self, addr: u32, total: usize) {
        self.current_seg_chunks = total.max(1);
        self.current_seg_bytes = self.segment_sizes.get(self.seg_idx).copied().unwrap_or(0);
        push_flash_log(
            &self.shared,
            format!(
                "分区 0x{addr:X} 开始写入 ({} 字节 / {total} 块)",
                self.current_seg_bytes
            ),
        );
        let pct = 0.45 + 0.50 * (self.written_before as f32 / self.total_bytes as f32);
        set_flash_status(
            &self.shared,
            FlashStage::Flashing,
            pct,
            crate::i18n::tf(
                "adapter_update.status_writing_part",
                &[
                    ("addr", &format!("{addr:X}")),
                    ("total", &self.current_seg_bytes.to_string()),
                ],
            ),
        );
    }

    fn update(&mut self, current: usize) {
        if self.last_ui_update.elapsed() < Duration::from_millis(120) {
            return;
        }
        self.last_ui_update = Instant::now();
        let seg_done = ((current.min(self.current_seg_chunks) as f64
            / self.current_seg_chunks as f64)
            * self.current_seg_bytes as f64) as usize;
        let done = (self.written_before + seg_done).min(self.total_bytes);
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
        push_flash_log(&self.shared, "进入校验阶段 verifying()...");
        let done = (self.written_before + self.current_seg_bytes).min(self.total_bytes);
        let pct = (0.45 + 0.52 * (done as f32 / self.total_bytes as f32)).clamp(0.45, 0.97);
        set_flash_status(
            &self.shared,
            FlashStage::Flashing,
            pct,
            crate::i18n::t("adapter_update.status_verifying"),
        );
    }

    fn finish(&mut self, skipped: bool) {
        push_flash_log(
            &self.shared,
            format!(
                "分区完成 (skipped={skipped}, bytes={})",
                self.current_seg_bytes
            ),
        );
        self.written_before = self.written_before.saturating_add(self.current_seg_bytes);
        self.seg_idx = self.seg_idx.saturating_add(1);
    }
}

fn connect_esp32s3_flasher(
    shared: &Arc<Mutex<AdapterUpdateState>>,
    port_name: &str,
    usb_info: &UsbPortInfo,
) -> Result<Flasher> {
    // When the chip was rebooted into ROM download mode via SWAV_CMD_ENTER_BOOTLOADER,
    // it is already waiting for SLIP SYNC on 0x303A (303A:0009 USB-OTG or 303A:1001 JTAG).
    // For 303A:0009 (USB-OTG ROM CDC), prefer use_stub=false (direct ROM bootloader) first
    // because uploading the RAM stub over USB-OTG CDC can disrupt the active USB endpoint.
    let attempts: &[(ResetBeforeOperation, bool)] = if usb_info.vid == 0x303A {
        if usb_info.pid == 0x1001 {
            &[
                (ResetBeforeOperation::NoReset, true),
                (ResetBeforeOperation::NoReset, false),
                (ResetBeforeOperation::DefaultReset, true),
            ]
        } else {
            &[
                (ResetBeforeOperation::NoReset, false),
                (ResetBeforeOperation::NoReset, true),
            ]
        }
    } else {
        &[(ResetBeforeOperation::DefaultReset, true)]
    };

    let mut last_err = String::new();
    for (idx, &(before_reset, use_stub)) in attempts.iter().enumerate() {
        if idx > 0 {
            std::thread::sleep(Duration::from_millis(350));
        }
        let serial = match serialport::new(port_name, 115_200)
            .timeout(Duration::from_secs(3))
            .open_native()
        {
            Ok(s) => s,
            Err(err) => {
                last_err = format!("{port_name}: {err}");
                continue;
            }
        };
        let target_baud = if usb_info.vid == 0x303A {
            None
        } else {
            Some(460_800)
        };
        let after_reset = if usb_info.vid == 0x303A {
            ResetAfterOperation::NoReset
        } else {
            ResetAfterOperation::HardReset
        };
        let connection = Connection::new(
            serial,
            usb_info.clone(),
            after_reset,
            before_reset,
            target_baud.unwrap_or(115_200),
        );
        match Flasher::connect(
            connection,
            use_stub,
            use_stub, // ROM bootloader does not implement stub-only FLASH_MD5 verify
            false,
            Some(Chip::Esp32s3),
            target_baud,
        ) {
            Ok(flasher) => {
                push_flash_log(
                    shared,
                    format!("espflash 连接成功: {port_name} ({before_reset:?}, stub={use_stub})"),
                );
                return Ok(flasher);
            }
            Err(err) => {
                push_flash_log(
                    shared,
                    format!(
                        "espflash 连接失败: {port_name} ({before_reset:?}, stub={use_stub}) -> {err:?}"
                    ),
                );
                log::warn!(
                    "espflash connect on {port_name} ({before_reset:?}, stub={use_stub}) failed: {err:?}"
                );
                last_err = format!(
                    "{port_name} ({:04X}:{:04X}, stub={use_stub}): {err:?}",
                    usb_info.vid, usb_info.pid
                );
            }
        }
    }

    bail!(
        "{}",
        crate::i18n::tf(
            "adapter_update.err_connect_bootloader",
            &[("err", &last_err)]
        )
    )
}

fn wait_for_esp32_port(timeout: Duration) -> Result<(String, UsbPortInfo)> {
    let start = Instant::now();
    let deadline = start + timeout;
    // Wait up to 8s exclusively for Espressif native USB (0x303A) before falling back to UART bridges
    let native_only_until = start + Duration::from_secs(8).min(timeout);
    loop {
        let native_only = Instant::now() < native_only_until;
        if let Some(found) = find_esp32_serial_port(native_only) {
            return Ok(found);
        }
        if Instant::now() >= deadline {
            bail!("{}", crate::i18n::t("adapter_update.err_port_timeout"));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn find_esp32_serial_port(native_only: bool) -> Option<(String, UsbPortInfo)> {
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
            0x303A => 0, // Espressif native USB-Serial/JTAG or ROM Download
            0x1A86 | 0x10C4 | 0x0403 if !native_only => 1, // CH343/CH340, CP210x, FTDI UART bridges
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
    fn update_check_rejects_overlap_and_can_retry() {
        let shared = Mutex::new(AdapterUpdateState {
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
