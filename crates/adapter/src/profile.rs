use std::time::Duration;

use anyhow::{Context, Result, bail};
use hidapi::HidDevice;

use crate::{REPORT_ID_FEATURE_CTRL, SWAV_MAGIC, build_cmd_report};
#[cfg(target_os = "macos")]
use crate::{PID_DS4, VID_DS4};

pub const GP_BTN_COUNT: usize = 16;
pub const PROFILE_WIRE_LEN: usize = 28;
pub const PROFILE_VERSION: u8 = 1;
pub const PROFILE_SLOT_SHARED: u8 = 0xFF;
pub const TURBO_HZ_PRESETS: [u8; 4] = [5, 10, 15, 20];
pub const TURBO_ALLOW_MASK: u16 = 0x3FFF;

pub const CMD_GET_PROFILE: u8 = 0x0E;
pub const CMD_SET_PROFILE: u8 = 0x0F;

pub const WINUSB_REQ_GET_PROFILE_DS4: u16 = 0x000E;
pub const WINUSB_REQ_GET_PROFILE_XINPUT: u16 = 0x000F;
pub const WINUSB_REQ_SET_PROFILE: u16 = 0x0010;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ProfileTarget {
    #[default]
    Ds4 = 0,
    XInput = 1,
}

impl ProfileTarget {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Ds4),
            1 => Some(Self::XInput),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TurboMode {
    #[default]
    Off,
    Hold,
    Auto,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GamepadProfile {
    pub version: u8,
    pub target_mode: ProfileTarget,
    pub slot_scope: u8,
    pub turbo_hz: u8,
    pub turbo_mask: u16,
    pub turbo_auto_mask: u16,
    pub remap: [u8; GP_BTN_COUNT],
    pub enabled: bool,
}

impl Default for GamepadProfile {
    fn default() -> Self {
        Self::default_for(ProfileTarget::Ds4)
    }
}

impl GamepadProfile {
    pub fn default_for(target: ProfileTarget) -> Self {
        let mut remap = [0u8; GP_BTN_COUNT];
        for (i, slot) in remap.iter_mut().enumerate() {
            *slot = i as u8;
        }
        Self {
            version: PROFILE_VERSION,
            target_mode: target,
            slot_scope: PROFILE_SLOT_SHARED,
            turbo_hz: 10,
            turbo_mask: 0,
            turbo_auto_mask: 0,
            remap,
            enabled: true,
        }
    }

    pub fn turbo_allows(idx: usize) -> bool {
        idx < 14
    }

    pub fn reset_remap(&mut self) {
        for (i, slot) in self.remap.iter_mut().enumerate() {
            *slot = i as u8;
        }
    }

    pub fn apply_nintendo_preset(&mut self) {
        self.reset_remap();
        self.remap[0] = 1; // A -> B
        self.remap[1] = 0; // B -> A
        self.remap[2] = 3; // X -> Y
        self.remap[3] = 2; // Y -> X
    }

    pub fn apply_swap_ab_preset(&mut self) {
        self.reset_remap();
        self.remap[0] = 1; // A -> B
        self.remap[1] = 0; // B -> A
    }

    pub fn reset_all(&mut self) {
        *self = Self::default_for(self.target_mode);
    }

    pub fn turbo_mode_of(&self, idx: usize) -> TurboMode {
        if !Self::turbo_allows(idx) {
            return TurboMode::Off;
        }
        let bit = 1u16 << idx;
        if (self.turbo_auto_mask & bit) != 0 {
            TurboMode::Auto
        } else if (self.turbo_mask & bit) != 0 {
            TurboMode::Hold
        } else {
            TurboMode::Off
        }
    }

    pub fn set_turbo_mode(&mut self, idx: usize, mode: TurboMode) {
        if !Self::turbo_allows(idx) {
            return;
        }
        let bit = 1u16 << idx;
        self.turbo_mask &= !bit;
        self.turbo_auto_mask &= !bit;
        match mode {
            TurboMode::Off => {}
            TurboMode::Hold => self.turbo_mask |= bit,
            TurboMode::Auto => self.turbo_auto_mask |= bit,
        }
    }

    pub fn is_remapped(&self) -> bool {
        self.remap.iter().enumerate().any(|(i, &v)| v as usize != i)
    }

    pub fn has_turbo(&self) -> bool {
        ((self.turbo_mask | self.turbo_auto_mask) & TURBO_ALLOW_MASK) != 0
    }

    pub fn sanitized(&self) -> Self {
        let mut out = self.clone();
        out.version = PROFILE_VERSION;
        out.slot_scope = PROFILE_SLOT_SHARED;
        out.turbo_hz = out.turbo_hz.clamp(5, 25);
        out.turbo_auto_mask &= TURBO_ALLOW_MASK;
        out.turbo_mask = (out.turbo_mask & TURBO_ALLOW_MASK) & !out.turbo_auto_mask;
        for (i, v) in out.remap.iter_mut().enumerate() {
            if usize::from(*v) >= GP_BTN_COUNT {
                *v = i as u8;
            }
        }
        out
    }

    pub fn to_bytes(&self) -> [u8; PROFILE_WIRE_LEN] {
        let clean = self.sanitized();
        let mut buf = [0u8; PROFILE_WIRE_LEN];
        buf[0] = clean.version;
        buf[1] = clean.target_mode as u8;
        buf[2] = clean.slot_scope;
        buf[3] = clean.turbo_hz;
        buf[4..6].copy_from_slice(&clean.turbo_mask.to_le_bytes());
        buf[6..8].copy_from_slice(&clean.turbo_auto_mask.to_le_bytes());
        buf[8..24].copy_from_slice(&clean.remap);
        buf[24] = u8::from(clean.enabled);
        buf
    }

    pub fn from_bytes(buf: &[u8]) -> Result<Self> {
        if buf.len() < PROFILE_WIRE_LEN {
            bail!(
                "手柄 Profile 长度不足 ({}B < {PROFILE_WIRE_LEN}B)",
                buf.len()
            );
        }
        if buf[0] != PROFILE_VERSION {
            bail!("不支持的手柄 Profile 版本 ({})", buf[0]);
        }
        let target_mode = ProfileTarget::from_u8(buf[1])
            .with_context(|| format!("无效的手柄 Profile 目标模式 ({})", buf[1]))?;
        let mut remap = [0u8; GP_BTN_COUNT];
        remap.copy_from_slice(&buf[8..24]);
        let prof = Self {
            version: buf[0],
            target_mode,
            slot_scope: buf[2],
            turbo_hz: buf[3],
            turbo_mask: u16::from_le_bytes([buf[4], buf[5]]),
            turbo_auto_mask: u16::from_le_bytes([buf[6], buf[7]]),
            remap,
            enabled: (buf[24] & 0x01) != 0,
        };
        Ok(prof.sanitized())
    }

    pub fn parse_payload(payload: &[u8]) -> Result<Self> {
        if payload.len() < 6 + PROFILE_WIRE_LEN {
            bail!("SWAV Profile 响应长度不足 ({}B)", payload.len());
        }
        if &payload[0..4] != SWAV_MAGIC {
            bail!("无效的 SWAV Profile 响应头");
        }
        if payload[4] != CMD_GET_PROFILE {
            bail!("非预期的 SWAV Profile 命令号 0x{:02X}", payload[4]);
        }
        if payload[5] != 0x00 {
            bail!("适配器拒绝读取 Profile (status=0x{:02X})", payload[5]);
        }
        Self::from_bytes(&payload[6..6 + PROFILE_WIRE_LEN])
    }

    pub fn parse_feature_report(report: &[u8]) -> Result<Self> {
        let payload = if report.first().copied() == Some(REPORT_ID_FEATURE_CTRL) {
            &report[1..]
        } else {
            report
        };
        Self::parse_payload(payload)
    }
}

pub fn build_get_profile_report(target: ProfileTarget) -> [u8; 64] {
    build_cmd_report(REPORT_ID_FEATURE_CTRL, CMD_GET_PROFILE, &[target as u8])
}

pub fn build_set_profile_report(profile: &GamepadProfile) -> [u8; 64] {
    let wire = profile.to_bytes();
    build_cmd_report(REPORT_ID_FEATURE_CTRL, CMD_SET_PROFILE, &wire)
}

pub(crate) fn exchange_hid_get_profile(
    dev: &HidDevice,
    target: ProfileTarget,
) -> Result<GamepadProfile> {
    let req = build_get_profile_report(target);
    dev.send_feature_report(&req)
        .context("发送 Feature 0xF0 读取手柄配置指令失败")?;

    let mut resp = [0u8; 64];
    resp[0] = REPORT_ID_FEATURE_CTRL;
    let n = dev
        .get_feature_report(&mut resp)
        .context("读取 Feature 0xF0 手柄配置响应失败")?;
    GamepadProfile::parse_feature_report(&resp[..n])
}

pub(crate) fn send_hid_set_profile(dev: &HidDevice, profile: &GamepadProfile) -> Result<()> {
    let req = build_set_profile_report(profile);
    dev.send_feature_report(&req)
        .context("发送 Feature 0xF0 写入手柄配置指令失败")?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn exchange_macos_ds4_get_profile(target: ProfileTarget) -> Result<GamepadProfile> {
    let req = build_get_profile_report(target);
    let resp = crate::macos_hid::exchange_feature_report(
        VID_DS4,
        PID_DS4,
        REPORT_ID_FEATURE_CTRL,
        &req,
    )
    .context("通过 macOS IOHID 读取 DS4 手柄配置失败")?;
    GamepadProfile::parse_feature_report(&resp)
}

#[cfg(target_os = "macos")]
pub(crate) fn send_macos_ds4_set_profile(profile: &GamepadProfile) -> Result<()> {
    let req = build_set_profile_report(profile);
    crate::macos_hid::set_feature_report(VID_DS4, PID_DS4, REPORT_ID_FEATURE_CTRL, &req)
        .context("通过 macOS IOHID 写入 DS4 手柄配置失败")
}

pub(crate) fn exchange_winusb_get_profile(
    itf: &nusb::Interface,
    idx: u16,
    target: ProfileTarget,
) -> Result<GamepadProfile> {
    let value = match target {
        ProfileTarget::Ds4 => WINUSB_REQ_GET_PROFILE_DS4,
        ProfileTarget::XInput => WINUSB_REQ_GET_PROFILE_XINPUT,
    };
    let ctrl = nusb::transfer::Control {
        control_type: nusb::transfer::ControlType::Vendor,
        recipient: nusb::transfer::Recipient::Interface,
        request: 0x57,
        value,
        index: idx,
    };
    let mut resp = [0u8; 63];
    let n = itf
        .control_in_blocking(ctrl, &mut resp, Duration::from_secs(2))
        .context("读取 WinUSB 手柄配置 (0x57) 失败")?;
    GamepadProfile::parse_payload(&resp[..n])
}

pub(crate) fn send_winusb_set_profile(
    itf: &nusb::Interface,
    idx: u16,
    profile: &GamepadProfile,
) -> Result<()> {
    let wire = profile.to_bytes();
    let ctrl = nusb::transfer::Control {
        control_type: nusb::transfer::ControlType::Vendor,
        recipient: nusb::transfer::Recipient::Interface,
        request: 0x57,
        value: WINUSB_REQ_SET_PROFILE,
        index: idx,
    };
    itf.control_out_blocking(ctrl, &wire, Duration::from_secs(2))
        .context("发送 WinUSB 写入手柄配置 (0x57/0x0010) 失败")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_binary_roundtrip_preserves_fields() {
        let mut prof = GamepadProfile::default_for(ProfileTarget::XInput);
        prof.apply_nintendo_preset();
        prof.turbo_hz = 15;
        prof.set_turbo_mode(0, TurboMode::Hold);
        prof.set_turbo_mode(6, TurboMode::Auto);

        let bytes = prof.to_bytes();
        let parsed = GamepadProfile::from_bytes(&bytes).expect("roundtrip");
        assert_eq!(parsed, prof);
        assert!(parsed.is_remapped());
        assert!(parsed.has_turbo());
        assert_eq!(parsed.turbo_mode_of(0), TurboMode::Hold);
        assert_eq!(parsed.turbo_mode_of(6), TurboMode::Auto);
    }

    #[test]
    fn turbo_is_exclusive_and_blocks_options_menu() {
        let mut prof = GamepadProfile::default_for(ProfileTarget::Ds4);
        prof.set_turbo_mode(1, TurboMode::Hold);
        assert_eq!(prof.turbo_mode_of(1), TurboMode::Hold);
        prof.set_turbo_mode(1, TurboMode::Auto);
        assert_eq!(prof.turbo_mode_of(1), TurboMode::Auto);
        assert_eq!(prof.turbo_mask & (1 << 1), 0);

        prof.set_turbo_mode(14, TurboMode::Hold);
        prof.set_turbo_mode(15, TurboMode::Auto);
        assert_eq!(prof.turbo_mode_of(14), TurboMode::Off);
        assert_eq!(prof.turbo_mode_of(15), TurboMode::Off);
        assert!(prof.has_turbo());
        prof.set_turbo_mode(1, TurboMode::Off);
        assert!(!prof.has_turbo());
    }

    #[test]
    fn presets_reset_prior_swaps_cleanly() {
        let mut prof = GamepadProfile::default_for(ProfileTarget::Ds4);
        prof.remap[4] = 6;
        prof.apply_swap_ab_preset();
        assert_eq!(prof.remap[0], 1);
        assert_eq!(prof.remap[1], 0);
        assert_eq!(prof.remap[2], 2);
        assert_eq!(prof.remap[4], 4);
    }

    #[test]
    fn parse_payload_rejects_invalid_headers_and_clamps_values() {
        let mut bad = [0u8; 63];
        bad[0..4].copy_from_slice(b"NOPE");
        assert!(GamepadProfile::parse_payload(&bad).is_err());

        let mut frame = [0u8; 63];
        frame[0..4].copy_from_slice(SWAV_MAGIC);
        frame[4] = CMD_GET_PROFILE;
        frame[5] = 0;
        let mut p = GamepadProfile::default_for(ProfileTarget::Ds4);
        p.turbo_hz = 25;
        let raw = p.to_bytes();
        frame[6..6 + PROFILE_WIRE_LEN].copy_from_slice(&raw);
        frame[6 + 3] = 99; // out-of-range turbo_hz -> sanitized to 25
        frame[6 + 8 + 2] = 99; // out-of-range remap[2] -> restored to 2
        let parsed = GamepadProfile::parse_payload(&frame).expect("valid payload");
        assert_eq!(parsed.turbo_hz, 25);
        assert_eq!(parsed.remap[2], 2);
    }
}
