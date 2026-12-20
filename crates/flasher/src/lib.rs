//! Cross-platform Google Stadia Controller official firmware verifier and flasher.
//!
//! Supports:
//! - Community firmware catalog with strict SHA-256 verification & local `.bin` import
//! - Stadia OTA header, IVT, and A/B FlexSPI partition parser
//! - Direct USB OEM Verify (`18D1:9400`: serial, PVT/DVT, build number, battery %)
//! - NXP SDP (`1FC9:0135`) flashloader upload & NXP mboot (`15A2:0073`) FlexSPI flash engine

pub mod catalog;
pub mod download;
pub mod mboot;
pub mod probe;
pub mod sdp;

use std::time::Duration;

use anyhow::{Result, bail};

pub use catalog::{
    ArtifactSpec, FLASHLOADER_FCB_GET_VENDOR_ID, FLASHLOADER_FCB_W25Q128JW, FirmwareTarget,
    OtaImageInfo, Partition, PartitionSlot, RESTRICTED_IVT_FLASHLOADER, fetch_or_load,
    firmware_cache_dir, load_local_firmware, parse_ota_image, sha256_hex, verify_artifact,
};
pub use mboot::{FlashChip, FlashProgress, flash_firmware_image, wait_for_flashloader};
pub use probe::{
    FirmwareMode, HardwareRevision, MIN_BATTERY_PERCENT, UsbDeviceState, VerifyReport,
    classify_build, classify_serial, detect_usb_state, verify_oem_controller,
};
pub use sdp::upload_flashloader;

/// Complete flash payload bundle (all verified by SHA-256 or OTA header check).
pub struct FlashBundle {
    pub firmware: Vec<u8>,
    pub flashloader: Vec<u8>,
    pub fcb_get_vendor_id: Vec<u8>,
    pub fcb_w25q128jw: Vec<u8>,
}

/// Prepare a flash bundle directly from in-app bundled firmware and NXP helper bytes (100% offline).
pub fn prepare_bundled_bundle(
    firmware: &[u8],
    flashloader: &[u8],
    fcb_get_vendor_id: &[u8],
    fcb_w25q128jw: &[u8],
) -> Result<FlashBundle> {
    parse_ota_image(firmware)?;
    Ok(FlashBundle {
        firmware: firmware.to_vec(),
        flashloader: flashloader.to_vec(),
        fcb_get_vendor_id: fcb_get_vendor_id.to_vec(),
        fcb_w25q128jw: fcb_w25q128jw.to_vec(),
    })
}

/// Download (or load from verified local cache) all required binaries for `target`.
pub async fn prepare_target_bundle(
    target: FirmwareTarget,
    mut on_status: impl FnMut(&str),
) -> Result<FlashBundle> {
    on_status("正在校验/拉取目标固件镜像…");
    let firmware = fetch_or_load(target.entry()).await?;
    parse_ota_image(&firmware)?;

    on_status("正在校验/拉取 NXP Flashloader 引导组件…");
    let flashloader = fetch_or_load(&RESTRICTED_IVT_FLASHLOADER).await?;
    let fcb_get_vendor_id = fetch_or_load(&FLASHLOADER_FCB_GET_VENDOR_ID).await?;
    let fcb_w25q128jw = fetch_or_load(&FLASHLOADER_FCB_W25Q128JW).await?;

    Ok(FlashBundle {
        firmware,
        flashloader,
        fcb_get_vendor_id,
        fcb_w25q128jw,
    })
}

/// Prepare a flash bundle using a user-supplied local `.bin` file + verified NXP helpers.
pub async fn prepare_local_bundle(
    firmware: Vec<u8>,
    mut on_status: impl FnMut(&str),
) -> Result<FlashBundle> {
    parse_ota_image(&firmware)?;
    on_status("正在校验/拉取 NXP Flashloader 引导组件…");
    let flashloader = fetch_or_load(&RESTRICTED_IVT_FLASHLOADER).await?;
    let fcb_get_vendor_id = fetch_or_load(&FLASHLOADER_FCB_GET_VENDOR_ID).await?;
    let fcb_w25q128jw = fetch_or_load(&FLASHLOADER_FCB_W25Q128JW).await?;

    Ok(FlashBundle {
        firmware,
        flashloader,
        fcb_get_vendor_id,
        fcb_w25q128jw,
    })
}

/// Flash an already-unlocked Stadia Controller (in `1FC9:0135` SDP or `15A2:0073` mboot mode).
pub fn flash_unlocked_controller(
    bundle: &FlashBundle,
    mut on_progress: impl FnMut(FlashProgress),
) -> Result<()> {
    match detect_usb_state() {
        UsbDeviceState::NxpSdp => {
            on_progress(FlashProgress {
                percent: 0,
                message: "正在向手柄上传 NXP Flashloader…".into(),
            });
            upload_flashloader(&bundle.flashloader)?;
            on_progress(FlashProgress {
                percent: 1,
                message: "等待手柄切换至 Flashloader 模式…".into(),
            });
            wait_for_flashloader(Duration::from_secs(12))?;
            flash_firmware_image(
                &bundle.firmware,
                &bundle.fcb_get_vendor_id,
                &bundle.fcb_w25q128jw,
                on_progress,
            )
        }
        UsbDeviceState::NxpFlashloader => flash_firmware_image(
            &bundle.firmware,
            &bundle.fcb_get_vendor_id,
            &bundle.fcb_w25q128jw,
            on_progress,
        ),
        UsbDeviceState::OemController { .. } => {
            bail!(
                "手柄仍处于普通模式 (18D1:9400)，请先按指引解锁进入刷机模式（拔线关机 → 按住 Options(•••) 插线 → 同按 Options+Assistant+A+Y）。"
            )
        }
        UsbDeviceState::Disconnected => {
            bail!("未检测到已解锁的 Stadia 手柄，请确认 USB 数据线连接牢固。")
        }
    }
}
