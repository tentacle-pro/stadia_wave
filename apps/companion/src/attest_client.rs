//! Online official hardware attestation client for `https://api.builderclub.io`.
//!
//! Policy: fail-closed and silent. Timeout, network failure, unprovisioned/DIY
//! firmware (`mode != 1`), or any non-200 backend response simply leaves the
//! Overview page's genuine-hardware badge hidden.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use reqwest::Client;
use wave_adapter::attest::{ATTEST_NONCE_LEN, HardwareAttestation};
use wave_entitlement::{
    ChallengeRequest, ChallengeResponse, VerifyRequest, VerifyResponse, normalize_mac,
};

pub const DEFAULT_ATTEST_API_BASE_URL: &str = "https://api.builderclub.io";
const ATTEST_HTTP_TIMEOUT: Duration = Duration::from_secs(5);
const HW_ATTEST_STATUS_OK: u8 = 0;
const HW_ATTEST_MODE_EFUSE_HW: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAttestChallenge {
    pub challenge_id: String,
    pub nonce: [u8; ATTEST_NONCE_LEN],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedOfficialHardware {
    pub mac: String,
    pub batch_id: Option<String>,
    pub sku: String,
    pub token: String,
    pub entitlements: Vec<String>,
}

pub fn attest_api_base_url() -> String {
    std::env::var("SWAV_ATTEST_API_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_ATTEST_API_BASE_URL.to_string())
}

fn build_http_client() -> Result<Client> {
    Client::builder()
        .timeout(ATTEST_HTTP_TIMEOUT)
        .build()
        .context("build attest HTTP client")
}

fn run_async<T>(fut: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("build attest tokio runtime")?;
    rt.block_on(fut)
}

/// Step 1 (off the USB thread): request a fresh single-use 32B nonce from `api.builderclub.io`.
pub fn fetch_challenge(base_url: &str) -> Result<PendingAttestChallenge> {
    run_async(async {
        let client = build_http_client()?;
        let url = format!("{}/api/v1/attest/challenge", base_url.trim_end_matches('/'));
        let resp = client
            .post(&url)
            .json(&ChallengeRequest {
                client_version: Some(env!("CARGO_PKG_VERSION").to_string()),
            })
            .send()
            .await
            .context("POST attest challenge")?;
        if !resp.status().is_success() {
            bail!("challenge endpoint HTTP {}", resp.status());
        }
        let body: ChallengeResponse = resp.json().await.context("decode ChallengeResponse")?;
        let nonce_bytes =
            hex::decode(body.nonce_hex.trim()).context("decode challenge nonce_hex")?;
        let nonce: [u8; ATTEST_NONCE_LEN] = nonce_bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("challenge nonce must be 32 bytes"))?;
        Ok(PendingAttestChallenge {
            challenge_id: body.challenge_id,
            nonce,
        })
    })
}

/// Convert a hardware `HardwareAttestation` response into a backend `VerifyRequest`.
/// Returns `None` immediately for non-physical or unprovisioned adapters so no
/// wasted verification request is sent.
pub fn build_verify_request(
    challenge_id: String,
    att: &HardwareAttestation,
) -> Option<VerifyRequest> {
    if !att.is_provisioned_hardware() {
        return None;
    }
    Some(VerifyRequest {
        challenge_id,
        chip_mac: att.mac_string(),
        batch_id: att.batch_id_string(),
        key_slot: att.key_slot,
        mode: HW_ATTEST_MODE_EFUSE_HW,
        status: HW_ATTEST_STATUS_OK,
        hmac_hex: hex::encode(att.hmac),
    })
}

/// Step 3 (off the USB thread): submit hardware signature to `api.builderclub.io`.
/// Returns `Ok(VerifiedOfficialHardware)` only when the backend responds HTTP 200
/// and confirms the same normalized `chip_mac`.
pub fn submit_verify(base_url: &str, req: &VerifyRequest) -> Result<VerifiedOfficialHardware> {
    run_async(async {
        let client = build_http_client()?;
        let url = format!("{}/api/v1/attest/verify", base_url.trim_end_matches('/'));
        let resp = client
            .post(&url)
            .json(req)
            .send()
            .await
            .context("POST attest verify")?;
        if !resp.status().is_success() {
            bail!("verify endpoint HTTP {}", resp.status());
        }
        let body: VerifyResponse = resp.json().await.context("decode VerifyResponse")?;
        let req_mac = normalize_mac(&req.chip_mac)?;
        let resp_mac = normalize_mac(&body.claims.mac)?;
        if req_mac != resp_mac {
            bail!("verify response MAC mismatch: req={req_mac}, resp={resp_mac}");
        }
        Ok(VerifiedOfficialHardware {
            mac: resp_mac,
            batch_id: body.claims.batch_id,
            sku: body.claims.sku,
            token: body.token,
            entitlements: body.claims.entitlements,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wave_adapter::attest::{AttestMode, AttestStatus};

    fn sample_att(
        status: AttestStatus,
        mode: AttestMode,
        batch_id: [u8; 8],
    ) -> HardwareAttestation {
        HardwareAttestation {
            status,
            mode,
            key_slot: 0,
            chip_mac: [0x84, 0xC7, 0xBB, 0x57, 0xC1, 0x74],
            hmac: [0xAB; 32],
            batch_id,
        }
    }

    #[test]
    fn build_verify_request_accepts_only_efuse_hw() {
        let mut batch = [0u8; 8];
        batch[..6].copy_from_slice(b"FA2604");

        let ok = sample_att(AttestStatus::Ok, AttestMode::EfuseHw, batch);
        let req = build_verify_request("cid-1".into(), &ok).expect("efuse hw accepted");
        assert_eq!(req.chip_mac, "84:c7:bb:57:c1:74");
        assert_eq!(req.batch_id.as_deref(), Some("FA2604"));
        assert_eq!(req.mode, HW_ATTEST_MODE_EFUSE_HW);
        assert_eq!(req.status, HW_ATTEST_STATUS_OK);

        let direct = sample_att(AttestStatus::Ok, AttestMode::EfuseHw, [0u8; 8]);
        let req_direct = build_verify_request("cid-2".into(), &direct).expect("direct accepted");
        assert_eq!(req_direct.batch_id, None);

        let unprov = sample_att(AttestStatus::NotProvisioned, AttestMode::None, [0u8; 8]);
        assert!(build_verify_request("cid-3".into(), &unprov).is_none());

        let mock = sample_att(AttestStatus::Ok, AttestMode::Unknown(2), [0u8; 8]);
        assert!(build_verify_request("cid-4".into(), &mock).is_none());
    }

    #[test]
    fn default_base_url_is_api_builderclub_io() {
        assert_eq!(DEFAULT_ATTEST_API_BASE_URL, "https://api.builderclub.io");
    }
}
