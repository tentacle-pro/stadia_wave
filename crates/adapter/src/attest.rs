use std::time::Duration;

use anyhow::{Context, Result, bail};
use hidapi::{HidApi, HidDevice};
use hmac::{Hmac, Mac};
use sha2::Sha256;

use crate::{
    PID_DS4, PID_XINPUT, REPORT_ID_FEATURE_CTRL, SWAV_MAGIC, USAGE_PAGE_VENDOR, VID_DS4,
    VID_STADIAWAVE, build_cmd_report, claim_xinput_winusb_interface, is_stadiawave_ds4,
    is_stadiawave_remote_vendor,
};

type HmacSha256 = Hmac<Sha256>;

pub const ATTEST_KEY_SLOT_DEFAULT: u8 = 0;
pub const ATTEST_MAX_KEY_SLOT: u8 = 5;
pub const ATTEST_NONCE_LEN: usize = 32;
pub const ATTEST_HMAC_LEN: usize = 32;
pub const ATTEST_BATCH_ID_LEN: usize = 8;

pub const CMD_ATTEST_CHALLENGE: u8 = 0x0D;
pub const WINUSB_REQ_ATTEST_CHALLENGE: u16 = 0x000C;
pub const WINUSB_REQ_ATTEST_RESPONSE: u16 = 0x000D;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttestStatus {
    Ok,
    HmacError,
    NotProvisioned,
    Unknown(u8),
}

impl From<u8> for AttestStatus {
    fn from(value: u8) -> Self {
        match value {
            0 => Self::Ok,
            1 => Self::HmacError,
            2 => Self::NotProvisioned,
            other => Self::Unknown(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttestMode {
    None,
    EfuseHw,
    Unknown(u8),
}

impl From<u8> for AttestMode {
    fn from(value: u8) -> Self {
        match value {
            0 => Self::None,
            1 => Self::EfuseHw,
            other => Self::Unknown(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareAttestation {
    pub status: AttestStatus,
    pub mode: AttestMode,
    pub key_slot: u8,
    pub chip_mac: [u8; 6],
    pub hmac: [u8; ATTEST_HMAC_LEN],
    pub batch_id: [u8; ATTEST_BATCH_ID_LEN],
}

impl HardwareAttestation {
    pub fn mac_string(&self) -> String {
        format!(
            "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
            self.chip_mac[0],
            self.chip_mac[1],
            self.chip_mac[2],
            self.chip_mac[3],
            self.chip_mac[4],
            self.chip_mac[5]
        )
    }

    pub fn batch_id_string(&self) -> Option<String> {
        let end = self
            .batch_id
            .iter()
            .rposition(|&b| b != 0)
            .map(|idx| idx + 1)
            .unwrap_or(0);
        if end == 0 {
            return None;
        }
        let slice = &self.batch_id[..end];
        if !slice.iter().all(|&b| (0x21..=0x7E).contains(&b)) {
            return None;
        }
        String::from_utf8(slice.to_vec()).ok()
    }

    pub fn is_provisioned_hardware(&self) -> bool {
        self.status == AttestStatus::Ok && self.mode == AttestMode::EfuseHw
    }

    /// Parse a 63-byte `hw_attest_resp_t` payload (starting with `"SWAV"`).
    pub fn parse_payload(payload: &[u8]) -> Result<Self> {
        if payload.len() < 46 {
            bail!(
                "Hardware attestation response too short ({}B)",
                payload.len()
            );
        }
        if &payload[0..4] != SWAV_MAGIC || payload[4] != CMD_ATTEST_CHALLENGE {
            bail!("Invalid SWAV attestation response header");
        }
        let mut chip_mac = [0u8; 6];
        chip_mac.copy_from_slice(&payload[8..14]);
        let mut hmac = [0u8; ATTEST_HMAC_LEN];
        hmac.copy_from_slice(&payload[14..46]);
        let mut batch_id = [0u8; ATTEST_BATCH_ID_LEN];
        if payload.len() >= 54 {
            batch_id.copy_from_slice(&payload[46..54]);
        }
        Ok(Self {
            status: AttestStatus::from(payload[5]),
            mode: AttestMode::from(payload[6]),
            key_slot: payload[7],
            chip_mac,
            hmac,
            batch_id,
        })
    }

    /// Parse a Feature Report `0xF0` buffer (either 64B with leading report ID or 63B payload).
    pub fn parse_feature_report(report: &[u8]) -> Result<Self> {
        if report.len() >= 64 && report[0] == REPORT_ID_FEATURE_CTRL {
            Self::parse_payload(&report[1..])
        } else {
            Self::parse_payload(report)
        }
    }

    /// Verify that the response came from physical eFuse `HMAC_UP` (`mode=1`, `status=0`)
    /// and matches `HMAC-SHA256(device_key, nonce)` in constant time.
    pub fn verify_hmac(&self, device_key: &[u8; 32], nonce: &[u8; ATTEST_NONCE_LEN]) -> Result<()> {
        if self.status != AttestStatus::Ok {
            bail!(
                "Adapter attestation failed with status {:?} (mode={:?}, mac={})",
                self.status,
                self.mode,
                self.mac_string()
            );
        }
        if self.mode != AttestMode::EfuseHw {
            bail!(
                "Adapter attestation mode {:?} is not physical eFuse HMAC_UP (mac={})",
                self.mode,
                self.mac_string()
            );
        }
        let mut mac = <HmacSha256 as Mac>::new_from_slice(device_key)
            .expect("32-byte HMAC-SHA256 key is always valid");
        mac.update(nonce);
        mac.verify_slice(&self.hmac).map_err(|_| {
            anyhow::anyhow!(
                "Hardware attestation HMAC mismatch for mac={} slot={}",
                self.mac_string(),
                self.key_slot
            )
        })
    }
}

pub fn generate_nonce() -> Result<[u8; ATTEST_NONCE_LEN]> {
    let mut nonce = [0u8; ATTEST_NONCE_LEN];
    getrandom::getrandom(&mut nonce)
        .map_err(|e| anyhow::anyhow!("生成 32B 随机 Challenge Nonce 失败: {e}"))?;
    Ok(nonce)
}

pub fn compute_expected_hmac(
    device_key: &[u8; 32],
    nonce: &[u8; ATTEST_NONCE_LEN],
) -> [u8; ATTEST_HMAC_LEN] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(device_key)
        .expect("32-byte HMAC-SHA256 key is always valid");
    mac.update(nonce);
    mac.finalize().into_bytes().into()
}

pub fn build_attest_challenge_report(
    key_slot: u8,
    nonce: &[u8; ATTEST_NONCE_LEN],
) -> Result<[u8; 64]> {
    if key_slot > ATTEST_MAX_KEY_SLOT {
        bail!("eFuse HMAC key_slot={key_slot} 超出合法范围 (0..={ATTEST_MAX_KEY_SLOT})");
    }
    let mut args = [0u8; 1 + ATTEST_NONCE_LEN];
    args[0] = key_slot;
    args[1..].copy_from_slice(nonce);
    Ok(build_cmd_report(
        REPORT_ID_FEATURE_CTRL,
        CMD_ATTEST_CHALLENGE,
        &args,
    ))
}

pub(crate) fn exchange_hid_attest(
    dev: &HidDevice,
    key_slot: u8,
    nonce: &[u8; ATTEST_NONCE_LEN],
) -> Result<HardwareAttestation> {
    let req = build_attest_challenge_report(key_slot, nonce)?;
    dev.send_feature_report(&req)
        .context("发送 Feature 0xF0 硬件验签 Challenge 失败")?;

    let mut resp = [0u8; 64];
    resp[0] = REPORT_ID_FEATURE_CTRL;
    let n = dev
        .get_feature_report(&mut resp)
        .context("读取 Feature 0xF0 硬件验签 Response 失败")?;
    HardwareAttestation::parse_feature_report(&resp[..n])
}

pub(crate) fn exchange_winusb_attest(
    itf: &nusb::Interface,
    idx: u16,
    key_slot: u8,
    nonce: &[u8; ATTEST_NONCE_LEN],
) -> Result<HardwareAttestation> {
    if key_slot > ATTEST_MAX_KEY_SLOT {
        bail!("eFuse HMAC key_slot={key_slot} 超出合法范围 (0..={ATTEST_MAX_KEY_SLOT})");
    }
    let mut req = [0u8; 1 + ATTEST_NONCE_LEN];
    req[0] = key_slot;
    req[1..].copy_from_slice(nonce);
    let ctrl_out = nusb::transfer::Control {
        control_type: nusb::transfer::ControlType::Vendor,
        recipient: nusb::transfer::Recipient::Interface,
        request: 0x57,
        value: WINUSB_REQ_ATTEST_CHALLENGE,
        index: idx,
    };
    itf.control_out_blocking(ctrl_out, &req, Duration::from_secs(2))
        .context("发送 WinUSB 硬件验签 Challenge (0x57/0x000C) 失败")?;

    let ctrl_in = nusb::transfer::Control {
        control_type: nusb::transfer::ControlType::Vendor,
        recipient: nusb::transfer::Recipient::Interface,
        request: 0x57,
        value: WINUSB_REQ_ATTEST_RESPONSE,
        index: idx,
    };
    let mut resp = [0u8; 63];
    let n = itf
        .control_in_blocking(ctrl_in, &mut resp, Duration::from_secs(2))
        .context("读取 WinUSB 硬件验签 Response (0x57/0x000D) 失败")?;
    HardwareAttestation::parse_payload(&resp[..n])
}

#[cfg(target_os = "macos")]
pub(crate) fn exchange_macos_ds4_attest(
    key_slot: u8,
    nonce: &[u8; ATTEST_NONCE_LEN],
) -> Result<HardwareAttestation> {
    let req = build_attest_challenge_report(key_slot, nonce)?;
    let resp =
        crate::macos_hid::exchange_feature_report(VID_DS4, PID_DS4, REPORT_ID_FEATURE_CTRL, &req)
            .context("通过 macOS IOHID 发送 Feature 0xF0 硬件验签失败")?;
    HardwareAttestation::parse_feature_report(&resp)
}

fn is_stadiawave_xinput_vendor(info: &hidapi::DeviceInfo) -> bool {
    info.vendor_id() == VID_STADIAWAVE
        && info.product_id() == PID_XINPUT
        && info.usage_page() == USAGE_PAGE_VENDOR
}

/// Probe any connected StadiaWave adapter (Remote `0xFF00`, Mode 1 Single XInput `0xFF00`,
/// DS4 `054C:09CC`, or Dual XInput WinUSB) with a 32-byte Challenge Nonce.
pub fn probe_hardware_attestation(
    api: &mut HidApi,
    key_slot: u8,
    nonce: &[u8; ATTEST_NONCE_LEN],
) -> Result<HardwareAttestation> {
    let _ = api.refresh_devices();

    if let Some(info) = api
        .device_list()
        .find(|d| is_stadiawave_remote_vendor(d))
        .or_else(|| api.device_list().find(|d| is_stadiawave_xinput_vendor(d)))
    {
        let dev = info
            .open_device(api)
            .context("打开 Stadia Wave 0xFF00 HID 设备失败")?;
        return exchange_hid_attest(&dev, key_slot, nonce);
    }

    if let Some(info) = api
        .device_list()
        .find(|d| is_stadiawave_ds4(d) && d.usage_page() == USAGE_PAGE_VENDOR)
        .or_else(|| api.device_list().find(|d| is_stadiawave_ds4(d)))
    {
        #[cfg(target_os = "macos")]
        {
            let _ = info;
            return exchange_macos_ds4_attest(key_slot, nonce);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let dev = info
                .open_device(api)
                .context("打开 Stadia Wave DS4 HID 设备失败")?;
            return exchange_hid_attest(&dev, key_slot, nonce);
        }
    }

    for info in nusb::list_devices().context("枚举 USB 设备失败")? {
        if info.vendor_id() == VID_STADIAWAVE && info.product_id() == PID_XINPUT {
            let dev = info.open().context("打开 XInput 适配器失败")?;
            let (itf, idx) = claim_xinput_winusb_interface(&dev)?;
            return exchange_winusb_attest(&itf, idx, key_slot, nonce);
        }
    }

    bail!("未检测到 Stadia Wave USB 适配器，无法执行硬件防伪 Challenge-Response 验签。")
}

/// Generate a fresh 32-byte Nonce, challenge the connected adapter on `key_slot`,
/// resolve the expected 32-byte `K_device` via `resolve_key(&att)`, and verify the
/// hardware `eFuse HMAC_UP` signature.
pub fn verify_hardware_attestation<F>(
    api: &mut HidApi,
    key_slot: u8,
    resolve_key: F,
) -> Result<HardwareAttestation>
where
    F: FnOnce(&HardwareAttestation) -> Result<[u8; 32]>,
{
    let nonce = generate_nonce()?;
    let att = probe_hardware_attestation(api, key_slot, &nonce)?;
    if att.status != AttestStatus::Ok {
        bail!(
            "Adapter attestation failed with status {:?} (mode={:?}, mac={})",
            att.status,
            att.mode,
            att.mac_string()
        );
    }
    if att.mode != AttestMode::EfuseHw {
        bail!(
            "Adapter mode {:?} is not physical eFuse HMAC_UP (mac={})",
            att.mode,
            att.mac_string()
        );
    }
    let k_device = resolve_key(&att)?;
    att.verify_hmac(&k_device, &nonce)?;
    Ok(att)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_response_payload(status: u8, mode: u8, hmac: [u8; 32]) -> [u8; 63] {
        let mut p = [0u8; 63];
        p[0..4].copy_from_slice(SWAV_MAGIC);
        p[4] = CMD_ATTEST_CHALLENGE;
        p[5] = status;
        p[6] = mode;
        p[7] = 0; // key_slot = 0
        p[8..14].copy_from_slice(&[0x84, 0xC7, 0xBB, 0x57, 0xC1, 0x74]);
        p[14..46].copy_from_slice(&hmac);
        p
    }

    #[test]
    fn build_challenge_report_encodes_slot_and_nonce() {
        let nonce = [0xAB; 32];
        let rep = build_attest_challenge_report(2, &nonce).expect("slot 2 valid");
        assert_eq!(rep[0], REPORT_ID_FEATURE_CTRL);
        assert_eq!(&rep[1..5], SWAV_MAGIC);
        assert_eq!(rep[5], CMD_ATTEST_CHALLENGE);
        assert_eq!(rep[6], 2);
        assert_eq!(&rep[7..39], &nonce);
        assert!(rep[39..].iter().all(|&b| b == 0));

        assert!(build_attest_challenge_report(6, &nonce).is_err());
    }

    #[test]
    fn parse_and_verify_physical_efuse_attestation() {
        let key = [0x42u8; 32];
        let nonce = [0x13u8; 32];
        let expected_hmac = compute_expected_hmac(&key, &nonce);
        let payload = sample_response_payload(0, 1, expected_hmac);

        let mut report64 = [0u8; 64];
        report64[0] = REPORT_ID_FEATURE_CTRL;
        report64[1..].copy_from_slice(&payload);

        let att63 = HardwareAttestation::parse_feature_report(&payload).expect("parse 63B");
        let att64 = HardwareAttestation::parse_feature_report(&report64).expect("parse 64B");
        assert_eq!(att63, att64);
        assert_eq!(att64.mac_string(), "84:c7:bb:57:c1:74");
        assert!(att64.is_provisioned_hardware());
        att64
            .verify_hmac(&key, &nonce)
            .expect("valid hardware HMAC passes");

        let mut tampered_nonce = nonce;
        tampered_nonce[0] ^= 0xFF;
        assert!(att64.verify_hmac(&key, &tampered_nonce).is_err());

        let wrong_key = [0x99u8; 32];
        assert!(att64.verify_hmac(&wrong_key, &nonce).is_err());
    }

    #[test]
    fn reject_non_efuse_or_unprovisioned_responses() {
        let key = [0x42u8; 32];
        let nonce = [0x13u8; 32];
        let hmac = compute_expected_hmac(&key, &nonce);

        // Unprovisioned (status=2, mode=0)
        let unprov = HardwareAttestation::parse_payload(&sample_response_payload(2, 0, [0u8; 32]))
            .expect("parse unprovisioned");
        assert!(!unprov.is_provisioned_hardware());
        assert_eq!(unprov.status, AttestStatus::NotProvisioned);
        assert_eq!(unprov.mode, AttestMode::None);
        assert!(unprov.verify_hmac(&key, &nonce).is_err());

        // Legacy PoC mock mode=2 must be strictly rejected even if HMAC matches
        let mock = HardwareAttestation::parse_payload(&sample_response_payload(0, 2, hmac))
            .expect("parse mock mode");
        assert!(!mock.is_provisioned_hardware());
        assert_eq!(mock.mode, AttestMode::Unknown(2));
        assert!(mock.verify_hmac(&key, &nonce).is_err());

        // Hardware error status=1
        let err = HardwareAttestation::parse_payload(&sample_response_payload(1, 1, hmac))
            .expect("parse error status");
        assert!(!err.is_provisioned_hardware());
        assert!(err.verify_hmac(&key, &nonce).is_err());
    }

    #[test]
    fn parse_batch_id_present_and_empty() {
        let mut payload = sample_response_payload(0, 1, [0x11u8; 32]);
        let empty = HardwareAttestation::parse_payload(&payload).expect("parse empty batch_id");
        assert_eq!(empty.batch_id, [0u8; 8]);
        assert_eq!(empty.batch_id_string(), None);

        payload[46..52].copy_from_slice(b"FA2604");
        let with_batch = HardwareAttestation::parse_payload(&payload).expect("parse FA2604");
        assert_eq!(with_batch.batch_id_string().as_deref(), Some("FA2604"));

        let legacy_46b = &payload[..46];
        let compat = HardwareAttestation::parse_payload(legacy_46b).expect("parse legacy 46B");
        assert_eq!(compat.batch_id_string(), None);
    }

    #[test]
    fn generated_nonces_are_unique() {
        let n1 = generate_nonce().expect("nonce 1");
        let n2 = generate_nonce().expect("nonce 2");
        assert_ne!(n1, n2);
    }
}
