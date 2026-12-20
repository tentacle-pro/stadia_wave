use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use nusb::transfer::{Control, ControlType, Recipient};

use crate::catalog::FirmwareTarget;

pub const GOOGLE_VID: u16 = 0x18D1;
pub const STADIA_OEM_PID: u16 = 0x9400;
pub const STADIA_ALT_PID: u16 = 0x946B;

pub const NXP_SDP_VID: u16 = 0x1FC9;
pub const NXP_SDP_PID: u16 = 0x0135;

pub const NXP_MBOOT_VID: u16 = 0x15A2;
pub const NXP_MBOOT_PID: u16 = 0x0073;

/// Build numbers at or below this threshold are Wi-Fi (Gotham); above are Bluetooth (Bruce).
pub const GOTHAM_MAX_BUILD: u32 = 320_480;
pub const MIN_BATTERY_PERCENT: u16 = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsbDeviceState {
    Disconnected,
    OemController {
        serial_number: Option<String>,
        product: Option<String>,
    },
    /// Unlocked NXP Serial Download Protocol mode (`1FC9:0135`).
    NxpSdp,
    /// Active NXP Flashloader / mboot mode (`15A2:0073`).
    NxpFlashloader,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HardwareRevision {
    Pvt,
    Dvt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirmwareMode {
    WifiGotham,
    BluetoothBruce,
}

impl FirmwareMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::WifiGotham => "Wi-Fi 模式 (Gotham)",
            Self::BluetoothBruce => "蓝牙模式 (Bruce)",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyReport {
    pub serial_number: String,
    pub hardware: HardwareRevision,
    pub build_number: u32,
    pub mode: FirmwareMode,
    pub battery_percent: Option<u16>,
}

impl VerifyReport {
    /// Whether the controller's battery was read and meets the minimum flashing threshold.
    pub fn is_battery_ready(&self) -> bool {
        self.battery_percent
            .is_some_and(|pct| pct >= MIN_BATTERY_PERCENT)
    }

    /// Check whether flashing `target` is permitted under all safety guardrails.
    pub fn check_allowed(&self, target: FirmwareTarget) -> Result<()> {
        if self.hardware == HardwareRevision::Dvt && target == FirmwareTarget::WifiGotham282115 {
            bail!(
                "检测到 DVT 工程版手柄（序列号 {}）：社区无对应 DVT Wi-Fi 镜像，为防止变砖已拦截刷写 Wi-Fi 固件。",
                self.serial_number
            );
        }
        if let Some(pct) = self.battery_percent {
            ensure!(
                pct >= MIN_BATTERY_PERCENT,
                "手柄当前电量仅 {pct}%（低于 {MIN_BATTERY_PERCENT}% 安全阈值），请先充电至少 30 分钟后再刷写。"
            );
        }
        Ok(())
    }
}

/// Classify a Stadia Controller serial number into PVT/DVT, rejecting unsupported `91–94` units.
pub fn classify_serial(serial: &str) -> Result<HardwareRevision> {
    let s = serial.trim();
    ensure!(s.len() >= 4, "手柄序列号格式异常（过短）：'{s}'");
    let prefix2 = &s[..2];
    if matches!(prefix2, "91" | "92" | "93" | "94") {
        bail!("检测到早期工程样机（序列号前缀 {prefix2}），官方刷写器禁止刷写，已自动拦截防变砖。");
    }
    if matches!(prefix2, "95" | "96" | "97") || (prefix2 == "98" && &s[..4] < "9809") {
        Ok(HardwareRevision::Dvt)
    } else {
        Ok(HardwareRevision::Pvt)
    }
}

pub fn classify_build(build: u32) -> FirmwareMode {
    if build <= GOTHAM_MAX_BUILD {
        FirmwareMode::WifiGotham
    } else {
        FirmwareMode::BluetoothBruce
    }
}

/// Non-intrusively scan USB devices to detect whether a Stadia Controller is connected
/// directly via USB data cable and which mode it is currently in.
pub fn detect_usb_state() -> UsbDeviceState {
    let Ok(devices) = nusb::list_devices() else {
        return UsbDeviceState::Disconnected;
    };
    let mut oem = None;
    for dev in devices {
        let vid = dev.vendor_id();
        let pid = dev.product_id();
        if vid == NXP_MBOOT_VID && pid == NXP_MBOOT_PID {
            return UsbDeviceState::NxpFlashloader;
        }
        if vid == NXP_SDP_VID && pid == NXP_SDP_PID {
            return UsbDeviceState::NxpSdp;
        }
        if vid == GOOGLE_VID && (pid == STADIA_OEM_PID || pid == STADIA_ALT_PID) {
            oem = Some(UsbDeviceState::OemController {
                serial_number: dev.serial_number().map(str::to_owned),
                product: dev.product_string().map(str::to_owned),
            });
        }
    }
    oem.unwrap_or(UsbDeviceState::Disconnected)
}

/// Perform the official read-only Verify step over USB on a directly connected
/// Stadia Controller (`18D1:9400`): reads serial number, hardware revision,
/// current firmware build number (`bRequest=0x81`), and battery percentage
/// (`bRequest=0x83` + 500 ms + `bRequest=0x84`).
pub fn verify_oem_controller() -> Result<VerifyReport> {
    let dev_info = nusb::list_devices()
        .context("枚举 USB 设备失败")?
        .find(|d| d.vendor_id() == GOOGLE_VID && d.product_id() == STADIA_OEM_PID)
        .context("未检测到 USB 直连的 Stadia 手柄（18D1:9400）。请确认使用 USB 数据线直连电脑（不要接在适配器上）。")?;

    let serial_number = dev_info
        .serial_number()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .context("无法读取 Stadia 手柄 USB 序列号")?
        .to_owned();
    let hardware = classify_serial(&serial_number)?;

    let device = dev_info
        .open()
        .context("无法打开 Stadia 手柄 USB 设备（请关闭占用手柄的网页或软件后重试）")?;
    let cfg = device
        .active_configuration()
        .context("读取 Stadia 手柄 USB 配置描述符失败")?;
    let vendor_iface_num = cfg
        .interfaces()
        .find(|iface| iface.alt_settings().any(|alt| alt.class() == 0xFF))
        .map(|iface| iface.interface_number())
        .context("未在 Stadia 手柄中找到 Vendor-Specific Verify 接口（Class 0xFF）")?;

    let iface = device
        .claim_interface(vendor_iface_num)
        .context("占用 Stadia 手柄 Verify 接口失败")?;

    let timeout = Duration::from_secs(2);
    // 1. Read Build Number (bRequest = 129 / 0x81, Class, Interface, IN 64 bytes)
    let mut build_buf = [0u8; 64];
    let build_len = iface
        .control_in_blocking(
            Control {
                control_type: ControlType::Class,
                recipient: Recipient::Interface,
                request: 129,
                value: 0,
                index: vendor_iface_num as u16,
            },
            &mut build_buf,
            timeout,
        )
        .context("读取手柄固件 Build 号失败")?;
    ensure!(build_len >= 4, "固件 Build 号返回长度不足");
    let build_number = u32::from_le_bytes([build_buf[0], build_buf[1], build_buf[2], build_buf[3]]);
    let mode = classify_build(build_number);

    // 2. Trigger battery measurement (bRequest = 131 / 0x83, OUT), wait 500ms, read (bRequest = 132 / 0x84, IN)
    let battery_percent = match iface.control_out_blocking(
        Control {
            control_type: ControlType::Class,
            recipient: Recipient::Interface,
            request: 131,
            value: 0,
            index: vendor_iface_num as u16,
        },
        &[],
        timeout,
    ) {
        Ok(_) => {
            std::thread::sleep(Duration::from_millis(500));
            let mut batt_buf = [0u8; 64];
            match iface.control_in_blocking(
                Control {
                    control_type: ControlType::Class,
                    recipient: Recipient::Interface,
                    request: 132,
                    value: 0,
                    index: vendor_iface_num as u16,
                },
                &mut batt_buf,
                timeout,
            ) {
                Ok(n) if n >= 2 => {
                    let pct = u16::from_le_bytes([batt_buf[0], batt_buf[1]]);
                    (pct <= 100).then_some(pct)
                }
                Ok(_) => None,
                Err(err) => {
                    log::warn!("读取手柄电量失败（将降级为人工确认）：{err}");
                    None
                }
            }
        }
        Err(err) => {
            log::warn!("触发手柄电量采样失败（将降级为人工确认）：{err}");
            None
        }
    };

    Ok(VerifyReport {
        serial_number,
        hardware,
        build_number,
        mode,
        battery_percent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_prefix_safety_gates_match_official_flasher() {
        assert!(classify_serial("9101000001").is_err());
        assert!(classify_serial("9412000001").is_err());
        assert_eq!(
            classify_serial("9501000001").unwrap(),
            HardwareRevision::Dvt
        );
        assert_eq!(
            classify_serial("9701000001").unwrap(),
            HardwareRevision::Dvt
        );
        assert_eq!(
            classify_serial("9808000001").unwrap(),
            HardwareRevision::Dvt
        );
        assert_eq!(
            classify_serial("9809000001").unwrap(),
            HardwareRevision::Pvt
        );
        assert_eq!(
            classify_serial("9910000001").unwrap(),
            HardwareRevision::Pvt
        );
    }

    #[test]
    fn build_classification_and_safety_checks_work() {
        assert_eq!(classify_build(282_115), FirmwareMode::WifiGotham);
        assert_eq!(classify_build(316_382), FirmwareMode::WifiGotham);
        assert_eq!(classify_build(320_480), FirmwareMode::WifiGotham);
        assert_eq!(classify_build(337_784), FirmwareMode::BluetoothBruce);

        let dvt = VerifyReport {
            serial_number: "9601000001".into(),
            hardware: HardwareRevision::Dvt,
            build_number: 337_784,
            mode: FirmwareMode::BluetoothBruce,
            battery_percent: Some(80),
        };
        assert!(dvt.check_allowed(FirmwareTarget::WifiGotham282115).is_err());
        assert!(
            dvt.check_allowed(FirmwareTarget::BluetoothBruce337784)
                .is_ok()
        );

        let low_batt = VerifyReport {
            serial_number: "9910000001".into(),
            hardware: HardwareRevision::Pvt,
            build_number: 337_784,
            mode: FirmwareMode::BluetoothBruce,
            battery_percent: Some(19),
        };
        assert!(!low_batt.is_battery_ready());
        assert!(
            low_batt
                .check_allowed(FirmwareTarget::WifiGotham282115)
                .is_err()
        );

        let ready_batt = VerifyReport {
            battery_percent: Some(20),
            ..low_batt
        };
        assert!(ready_batt.is_battery_ready());
        assert!(
            ready_batt
                .check_allowed(FirmwareTarget::WifiGotham282115)
                .is_ok()
        );
    }
}
