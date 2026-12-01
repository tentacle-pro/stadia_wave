pub mod audio;
#[cfg(target_os = "macos")]
mod macos_hid;

use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
pub use hidapi::HidApi;
use hidapi::HidDevice;

pub const VID_DS4: u16 = 0x054C;
pub const PID_DS4: u16 = 0x09CC;
pub const VID_STADIAWAVE: u16 = 0x1209;
pub const PID_XINPUT: u16 = 0x57A1;
pub const PID_REMOTE: u16 = 0x57A2;

const REPORT_ID_REMOTE_IN: u8 = 0x10;
const REPORT_ID_REMOTE_OUT: u8 = 0x20;
const REPORT_ID_FEATURE_CTRL: u8 = 0xF0;

const SWAV_MAGIC: &[u8; 4] = b"SWAV";
const CMD_ENTER_REMOTE: u8 = 0x01;
const CMD_RETURN_GAMEPAD: u8 = 0x02;
const CMD_RUMBLE: u8 = 0x03;
const CMD_MIC_MODE: u8 = 0x04;
const CMD_BLE_PROV: u8 = 0x05;
const CMD_HID_KEYBOARD: u8 = 0x06;
const CMD_HID_MOUSE: u8 = 0x07;
const CMD_ENTER_BOOTLOADER: u8 = 0x08;

const USAGE_PAGE_VENDOR: u16 = 0xFF00;

/// Stadia raw 32-bit button bitmask mapped to lowercase canonical names used by
/// `wave-companion` (`mapping.rs` / `dictation.rs`).
pub const BUTTON_MAP: [(u32, &str); 17] = [
    (0, "dpad_up"),
    (1, "dpad_down"),
    (2, "dpad_left"),
    (3, "dpad_right"),
    (4, "menu"),
    (5, "options"),
    (6, "l3"),
    (7, "r3"),
    (8, "l1"),
    (9, "r1"),
    (10, "assistant"),
    (11, "capture"),
    (12, "a"),
    (13, "b"),
    (14, "x"),
    (15, "y"),
    (16, "stadia"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AdapterMode {
    #[default]
    Disconnected,
    GamepadDs4,
    GamepadXInput,
    Remote,
}

impl AdapterMode {
    pub fn is_connected(self) -> bool {
        !matches!(self, Self::Disconnected)
    }

    pub fn is_gamepad(self) -> bool {
        matches!(self, Self::GamepadDs4 | Self::GamepadXInput)
    }

    pub fn is_remote(self) -> bool {
        matches!(self, Self::Remote)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Disconnected => "未检测到适配器",
            Self::GamepadDs4 => "手柄模式（DS4）",
            Self::GamepadXInput => "手柄模式（Xbox 360）",
            Self::Remote => "遥控模式（Companion）",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteTelemetry {
    pub proto_ver: u8,
    pub seq: u8,
    pub ready: bool,
    pub headset: bool,
    pub mic_on: bool,
    pub charging: bool,
    pub rumble_ready: bool,
    pub battery_percent: Option<u8>,
    pub fallback_xinput: bool,
    pub buttons_mask: u32,
    pub held: Vec<String>,
    pub axes: [i32; 4],
    pub triggers: [u8; 2],
}

impl RemoteTelemetry {
    pub fn parse(buf: &[u8]) -> Option<Self> {
        if buf.len() < 20 || buf[0] != REPORT_ID_REMOTE_IN {
            return None;
        }
        let flags = buf[3];
        let buttons_mask = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
        let lx = i16::from_le_bytes([buf[8], buf[9]]) as i32;
        let ly = i16::from_le_bytes([buf[10], buf[11]]) as i32;
        let rx = i16::from_le_bytes([buf[12], buf[13]]) as i32;
        let ry = i16::from_le_bytes([buf[14], buf[15]]) as i32;
        let l2 = buf[16];
        let r2 = buf[17];
        let battery_percent = (buf[18] <= 100).then_some(buf[18]);
        let fallback_xinput = buf[19] == 1;

        let mut held = Vec::new();
        for &(bit, name) in &BUTTON_MAP {
            if (buttons_mask & (1u32 << bit)) != 0 {
                held.push(name.to_owned());
            }
        }

        Some(Self {
            proto_ver: buf[1],
            seq: buf[2],
            ready: (flags & 0x01) != 0,
            headset: (flags & 0x02) != 0,
            mic_on: (flags & 0x04) != 0,
            charging: (flags & 0x08) != 0,
            rumble_ready: (flags & 0x10) != 0,
            battery_percent,
            fallback_xinput,
            buttons_mask,
            held,
            axes: [lx, ly, rx, ry],
            triggers: [l2, r2],
        })
    }
}

pub fn diff_buttons(prev_mask: u32, next_mask: u32) -> (Vec<String>, Vec<String>) {
    let mut pressed = Vec::new();
    let mut released = Vec::new();
    let changed = prev_mask ^ next_mask;
    if changed == 0 {
        return (pressed, released);
    }
    for &(bit, name) in &BUTTON_MAP {
        let m = 1u32 << bit;
        if (changed & m) != 0 {
            if (next_mask & m) != 0 {
                pressed.push(name.to_owned());
            } else {
                released.push(name.to_owned());
            }
        }
    }
    (pressed, released)
}

fn build_cmd_report(report_id: u8, cmd: u8, args: &[u8]) -> [u8; 64] {
    let mut buf = [0u8; 64];
    buf[0] = report_id;
    buf[1..5].copy_from_slice(SWAV_MAGIC);
    buf[5] = cmd;
    let copy_len = args.len().min(64 - 6);
    buf[6..6 + copy_len].copy_from_slice(&args[..copy_len]);
    buf
}

fn is_stadiawave_ds4(info: &hidapi::DeviceInfo) -> bool {
    if info.vendor_id() != VID_DS4 || info.product_id() != PID_DS4 {
        return false;
    }
    let product = info.product_string().unwrap_or("");
    let mfg = info.manufacturer_string().unwrap_or("");
    product.contains("StadiaWave") || mfg.contains("StadiaWave")
}

fn is_stadiawave_remote_vendor(info: &hidapi::DeviceInfo) -> bool {
    info.vendor_id() == VID_STADIAWAVE
        && info.product_id() == PID_REMOTE
        && (info.usage_page() == USAGE_PAGE_VENDOR || info.usage_page() == 0)
}

/// Detect which mode the StadiaWave ESP32-S3 adapter is currently enumerating as.
pub fn detect_mode(api: &mut HidApi) -> AdapterMode {
    let _ = api.refresh_devices();
    for info in api.device_list() {
        if is_stadiawave_remote_vendor(info) {
            return AdapterMode::Remote;
        }
    }
    for info in api.device_list() {
        if is_stadiawave_ds4(info) {
            return AdapterMode::GamepadDs4;
        }
    }
    if let Ok(devices) = nusb::list_devices() {
        for info in devices {
            if info.vendor_id() == VID_STADIAWAVE && info.product_id() == PID_XINPUT {
                return AdapterMode::GamepadXInput;
            }
        }
    }
    AdapterMode::Disconnected
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GamepadTelemetry {
    pub ready: bool,
    pub headset: bool,
    pub mic_on: bool,
    pub charging: bool,
    pub rumble_ready: bool,
    pub battery_percent: Option<u8>,
    pub firmware_version: Option<String>,
}

fn parse_status_payload(payload: &[u8]) -> Option<GamepadTelemetry> {
    // payload starts at "SWAV" magic:
    // [0..4]="SWAV", [4]=ver, [5]=cur_mode, [6]=fallback, [7]=flags, [8]=battery_pct, [9..41]=firmware_version
    if payload.len() < 9 || &payload[0..4] != SWAV_MAGIC {
        return None;
    }
    let flags = payload[7];
    let batt = payload[8];
    let firmware_version = if payload.len() > 9 {
        let end = payload.len().min(41);
        let slice = &payload[9..end];
        let nul = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        let ver = std::str::from_utf8(&slice[..nul]).ok()?.trim();
        (!ver.is_empty()).then(|| ver.to_string())
    } else {
        None
    };
    Some(GamepadTelemetry {
        ready: (flags & 0x01) != 0,
        headset: (flags & 0x02) != 0,
        mic_on: (flags & 0x04) != 0,
        charging: (flags & 0x08) != 0,
        rumble_ready: (flags & 0x10) != 0,
        battery_percent: (batt <= 100).then_some(batt),
        firmware_version,
    })
}

/// Handle to a StadiaWave adapter in Gamepad mode (DS4 or XInput).
/// - On macOS DS4 mode, uses non-exclusive IOKit `IOHIDDeviceGetReport` /
///   `IOHIDDeviceSetReport` without scheduling any `CFRunLoop` input callbacks,
///   so browsers (`hardwaretester.com/gamepad`) and games keep full DS4 access
///   with zero close-race crashes.
/// - On non-macOS DS4 / Windows XInput, keeps a persistent handle.
pub enum GamepadConnection {
    #[cfg(target_os = "macos")]
    Ds4,
    #[cfg(not(target_os = "macos"))]
    Ds4(HidDevice),
    XInput(nusb::Interface),
}

impl GamepadConnection {
    pub fn open(api: &mut HidApi, mode: AdapterMode) -> Result<Option<Self>> {
        match mode {
            AdapterMode::GamepadDs4 => {
                #[cfg(target_os = "macos")]
                {
                    let _ = api.refresh_devices();
                    if api.device_list().any(is_stadiawave_ds4) {
                        return Ok(Some(Self::Ds4));
                    }
                    Ok(None)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = api.refresh_devices();
                    for info in api.device_list() {
                        if is_stadiawave_ds4(info) {
                            let dev = info
                                .open_device(api)
                                .context("打开 StadiaWave DS4 设备失败")?;
                            return Ok(Some(Self::Ds4(dev)));
                        }
                    }
                    Ok(None)
                }
            }
            AdapterMode::GamepadXInput => {
                for info in nusb::list_devices().context("枚举 USB 设备失败")? {
                    if info.vendor_id() == VID_STADIAWAVE && info.product_id() == PID_XINPUT {
                        let dev = info.open().context("打开 XInput 适配器失败")?;
                        let itf = dev
                            .claim_interface(5)
                            .context("声明 WinUSB 控制接口 (MI_05) 失败")?;
                        return Ok(Some(Self::XInput(itf)));
                    }
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    pub fn mode(&self) -> AdapterMode {
        match self {
            #[cfg(target_os = "macos")]
            Self::Ds4 => AdapterMode::GamepadDs4,
            #[cfg(not(target_os = "macos"))]
            Self::Ds4(_) => AdapterMode::GamepadDs4,
            Self::XInput(_) => AdapterMode::GamepadXInput,
        }
    }

    pub fn read_telemetry(&self) -> Result<GamepadTelemetry> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Ds4 => {
                let buf = macos_hid::get_feature_report(VID_DS4, PID_DS4, REPORT_ID_FEATURE_CTRL)?;
                if buf.len() < 10 {
                    bail!("Feature 0xF0 响应长度不足 ({})", buf.len());
                }
                let payload = if buf[0] == REPORT_ID_FEATURE_CTRL {
                    &buf[1..]
                } else {
                    &buf[..]
                };
                parse_status_payload(payload).context("解析 Feature 0xF0 遥测失败")
            }
            #[cfg(not(target_os = "macos"))]
            Self::Ds4(dev) => {
                let mut buf = [0u8; 64];
                buf[0] = REPORT_ID_FEATURE_CTRL;
                let n = dev
                    .get_feature_report(&mut buf)
                    .context("读取 DS4 Feature 0xF0 遥测失败")?;
                if n < 10 {
                    bail!("Feature 0xF0 响应长度不足 ({n})");
                }
                let payload = if buf[0] == REPORT_ID_FEATURE_CTRL {
                    &buf[1..n]
                } else {
                    &buf[..n]
                };
                parse_status_payload(payload).context("解析 Feature 0xF0 遥测失败")
            }
            Self::XInput(itf) => {
                let ctrl = nusb::transfer::Control {
                    control_type: nusb::transfer::ControlType::Vendor,
                    recipient: nusb::transfer::Recipient::Interface,
                    request: 0x57,
                    value: 0x0002,
                    index: 5,
                };
                let mut buf = [0u8; 63];
                let n = itf
                    .control_in_blocking(ctrl, &mut buf, Duration::from_millis(500))
                    .context("读取 WinUSB 0x57/0x02 遥测失败")?;
                parse_status_payload(&buf[..n]).context("解析 WinUSB 遥测失败")
            }
        }
    }

    pub fn trigger_ble_prov(&self) -> Result<()> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Ds4 => {
                let rep = build_cmd_report(REPORT_ID_FEATURE_CTRL, CMD_BLE_PROV, &[]);
                macos_hid::set_feature_report(VID_DS4, PID_DS4, REPORT_ID_FEATURE_CTRL, &rep)
                    .context("发送 DS4 Feature 0xF0 BLE 配网指令失败")
            }
            #[cfg(not(target_os = "macos"))]
            Self::Ds4(dev) => {
                let rep = build_cmd_report(REPORT_ID_FEATURE_CTRL, CMD_BLE_PROV, &[]);
                dev.send_feature_report(&rep)
                    .context("发送 DS4 Feature 0xF0 BLE 配网指令失败")?;
                Ok(())
            }
            Self::XInput(itf) => {
                let ctrl = nusb::transfer::Control {
                    control_type: nusb::transfer::ControlType::Vendor,
                    recipient: nusb::transfer::Recipient::Interface,
                    request: 0x57,
                    value: 0x0003,
                    index: 5,
                };
                itf.control_out_blocking(ctrl, &[], Duration::from_secs(2))
                    .context("发送 WinUSB BLE 配网控制传输 (0x57/0x03) 失败")?;
                Ok(())
            }
        }
    }

    pub fn enter_bootloader(&self) -> Result<()> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Ds4 => {
                let rep = build_cmd_report(REPORT_ID_FEATURE_CTRL, CMD_ENTER_BOOTLOADER, &[]);
                macos_hid::set_feature_report(VID_DS4, PID_DS4, REPORT_ID_FEATURE_CTRL, &rep)
                    .context("发送 DS4 Feature 0xF0 进入下载模式指令失败")
            }
            #[cfg(not(target_os = "macos"))]
            Self::Ds4(dev) => {
                let rep = build_cmd_report(REPORT_ID_FEATURE_CTRL, CMD_ENTER_BOOTLOADER, &[]);
                dev.send_feature_report(&rep)
                    .context("发送 DS4 Feature 0xF0 进入下载模式指令失败")?;
                Ok(())
            }
            Self::XInput(itf) => {
                let ctrl = nusb::transfer::Control {
                    control_type: nusb::transfer::ControlType::Vendor,
                    recipient: nusb::transfer::Recipient::Interface,
                    request: 0x57,
                    value: 0x0004,
                    index: 5,
                };
                itf.control_out_blocking(ctrl, &[], Duration::from_secs(2))
                    .context("发送 WinUSB 进入下载模式控制传输 (0x57/0x04) 失败")?;
                Ok(())
            }
        }
    }

    pub fn send_enter_remote(&self) -> Result<()> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Ds4 => {
                let rep = build_cmd_report(REPORT_ID_FEATURE_CTRL, CMD_ENTER_REMOTE, &[]);
                macos_hid::set_feature_report(VID_DS4, PID_DS4, REPORT_ID_FEATURE_CTRL, &rep)
                    .context("发送 DS4 Feature 0xF0 唤切指令失败")
            }
            #[cfg(not(target_os = "macos"))]
            Self::Ds4(dev) => {
                let rep = build_cmd_report(REPORT_ID_FEATURE_CTRL, CMD_ENTER_REMOTE, &[]);
                dev.send_feature_report(&rep)
                    .context("发送 DS4 Feature 0xF0 唤切指令失败")?;
                Ok(())
            }
            Self::XInput(itf) => {
                let ctrl = nusb::transfer::Control {
                    control_type: nusb::transfer::ControlType::Vendor,
                    recipient: nusb::transfer::Recipient::Interface,
                    request: 0x57,
                    value: 0x0001,
                    index: 5,
                };
                itf.control_out_blocking(ctrl, &[], Duration::from_secs(2))
                    .context("发送 WinUSB 唤切控制传输 (0x57) 失败")?;
                Ok(())
            }
        }
    }
}

/// Wait up to 5s for the Remote HID device (`1209:57A2`) to enumerate after a wake command.
pub fn wait_for_remote_mode(api: &mut HidApi) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(120));
        if detect_mode(api) == AdapterMode::Remote {
            return Ok(());
        }
    }
    bail!("已发送切换指令，但等待遥控模式设备 (1209:57A2) 重枚举超时。")
}

/// Wake a StadiaWave adapter from DS4 or XInput Gamepad mode into Remote HID (`1209:57A2`).
pub fn enter_remote_mode(api: &mut HidApi) -> Result<()> {
    match detect_mode(api) {
        AdapterMode::Remote => return Ok(()),
        AdapterMode::GamepadDs4 => {
            #[cfg(target_os = "macos")]
            {
                let rep = build_cmd_report(REPORT_ID_FEATURE_CTRL, CMD_ENTER_REMOTE, &[]);
                macos_hid::set_feature_report(VID_DS4, PID_DS4, REPORT_ID_FEATURE_CTRL, &rep)
                    .context("发送 DS4 Feature 0xF0 唤切指令失败")?;
            }
            #[cfg(not(target_os = "macos"))]
            {
                let info = api
                    .device_list()
                    .find(|info| is_stadiawave_ds4(info))
                    .context("未找到 StadiaWave DS4 适配器")?;
                let dev = info
                    .open_device(api)
                    .context("打开 StadiaWave DS4 设备失败")?;
                let rep = build_cmd_report(REPORT_ID_FEATURE_CTRL, CMD_ENTER_REMOTE, &[]);
                dev.send_feature_report(&rep)
                    .context("发送 DS4 Feature 0xF0 唤切指令失败")?;
            }
        }
        AdapterMode::GamepadXInput => {
            let info = nusb::list_devices()
                .context("枚举 USB 设备失败")?
                .find(|d| d.vendor_id() == VID_STADIAWAVE && d.product_id() == PID_XINPUT)
                .context("未找到 StadiaWave Xbox 360 适配器")?;
            let dev = info.open().context("打开 XInput 适配器失败")?;
            let itf = dev
                .claim_interface(5)
                .context("声明 WinUSB 控制接口 (MI_05) 失败")?;
            let ctrl = nusb::transfer::Control {
                control_type: nusb::transfer::ControlType::Vendor,
                recipient: nusb::transfer::Recipient::Interface,
                request: 0x57,
                value: 0x0001,
                index: 5,
            };
            itf.control_out_blocking(ctrl, &[], Duration::from_secs(2))
                .context("发送 WinUSB 唤切控制传输 (0x57) 失败")?;
        }
        AdapterMode::Disconnected => {
            bail!("未检测到 StadiaWave USB 适配器，请先将适配器插入电脑 USB 口。");
        }
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(120));
        if detect_mode(api) == AdapterMode::Remote {
            return Ok(());
        }
    }
    bail!("已发送切换指令，但等待遥控模式设备 (1209:57A2) 重枚举超时。")
}

/// If the adapter is currently in Remote mode (`1209:57A2`), instruct it to return
/// to its previous Gamepad mode (DS4 or XInput). Safe to call on app exit.
pub fn return_to_gamepad_mode() -> Result<()> {
    let mut api = HidApi::new().context("初始化 HidApi 失败")?;
    if let Some(conn) = RemoteConnection::open(&mut api)? {
        conn.return_to_gamepad()?;
        thread::sleep(Duration::from_millis(80));
    }
    Ok(())
}

pub struct RemoteConnection {
    dev: HidDevice,
}

impl RemoteConnection {
    pub fn open(api: &mut HidApi) -> Result<Option<Self>> {
        let _ = api.refresh_devices();
        for info in api.device_list() {
            if is_stadiawave_remote_vendor(info) {
                let dev = info
                    .open_device(api)
                    .context("打开 StadiaWave Remote (1209:57A2) 失败")?;
                return Ok(Some(Self { dev }));
            }
        }
        Ok(None)
    }

    pub fn read_report(&self, timeout_ms: i32) -> Result<Option<RemoteTelemetry>> {
        let mut buf = [0u8; 64];
        let n = self.dev.read_timeout(&mut buf, timeout_ms)?;
        if n == 0 {
            return Ok(None);
        }
        Ok(RemoteTelemetry::parse(&buf[..n]))
    }

    pub fn rumble(&self, left: u8, right: u8, duration_ms: u16) -> Result<()> {
        let d = duration_ms.to_le_bytes();
        let rep = build_cmd_report(REPORT_ID_REMOTE_OUT, CMD_RUMBLE, &[left, right, d[0], d[1]]);
        self.dev.write(&rep)?;
        Ok(())
    }

    /// `0 = force off`, `1 = force on`, `2 = auto PTT`
    pub fn set_mic_mode(&self, mode: u8) -> Result<()> {
        let rep = build_cmd_report(REPORT_ID_REMOTE_OUT, CMD_MIC_MODE, &[mode]);
        self.dev.write(&rep)?;
        Ok(())
    }

    pub fn trigger_ble_prov(&self) -> Result<()> {
        let rep = build_cmd_report(REPORT_ID_REMOTE_OUT, CMD_BLE_PROV, &[]);
        self.dev.write(&rep)?;
        Ok(())
    }

    pub fn return_to_gamepad(&self) -> Result<()> {
        let rep = build_cmd_report(REPORT_ID_REMOTE_OUT, CMD_RETURN_GAMEPAD, &[]);
        self.dev.write(&rep)?;
        Ok(())
    }

    pub fn read_telemetry(&self) -> Result<GamepadTelemetry> {
        let mut buf = [0u8; 64];
        buf[0] = REPORT_ID_FEATURE_CTRL;
        let n = self
            .dev
            .get_feature_report(&mut buf)
            .context("读取 Remote Feature 0xF0 遥测失败")?;
        if n < 10 {
            bail!("Feature 0xF0 响应长度不足 ({n})");
        }
        let payload = if buf[0] == REPORT_ID_FEATURE_CTRL {
            &buf[1..n]
        } else {
            &buf[..n]
        };
        parse_status_payload(payload).context("解析 Remote Feature 0xF0 遥测失败")
    }

    pub fn enter_bootloader(&self) -> Result<()> {
        let rep = build_cmd_report(REPORT_ID_REMOTE_OUT, CMD_ENTER_BOOTLOADER, &[]);
        self.dev.write(&rep)?;
        Ok(())
    }

    pub fn send_hid_keyboard(&self, modifiers: u8, keys: [u8; 6]) -> Result<()> {
        let args = [
            modifiers, keys[0], keys[1], keys[2], keys[3], keys[4], keys[5],
        ];
        let rep = build_cmd_report(REPORT_ID_REMOTE_OUT, CMD_HID_KEYBOARD, &args);
        self.dev.write(&rep)?;
        Ok(())
    }

    pub fn send_hid_mouse(
        &self,
        buttons: u8,
        dx: i8,
        dy: i8,
        wheel: i8,
        pan: i8,
    ) -> Result<()> {
        let args = [buttons, dx as u8, dy as u8, wheel as u8, pan as u8];
        let rep = build_cmd_report(REPORT_ID_REMOTE_OUT, CMD_HID_MOUSE, &args);
        self.dev.write(&rep)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_status_payload_handles_legacy_and_versioned_frames() {
        let legacy = [b'S', b'W', b'A', b'V', 1, 0, 0, 0x1F, 85];
        let parsed = parse_status_payload(&legacy).expect("legacy payload");
        assert!(parsed.ready);
        assert_eq!(parsed.battery_percent, Some(85));
        assert_eq!(parsed.firmware_version, None);

        let mut versioned = [0u8; 63];
        versioned[0..9].copy_from_slice(&legacy);
        versioned[9..14].copy_from_slice(b"0.1.0");
        let parsed = parse_status_payload(&versioned).expect("versioned payload");
        assert_eq!(parsed.firmware_version.as_deref(), Some("0.1.0"));
    }
}
