use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::kdf::{normalize_batch_id, normalize_mac};
use crate::keys::verifying_key_id;

pub const TOKEN_PREFIX: &str = "swav1";
pub const TOKEN_VERSION: u8 = 1;
pub const DEFAULT_ENTITLEMENT_TTL_SECS: i64 = 90 * 86_400;
const DOMAIN_TOKEN_SIGN: &[u8] = b"swav-entitlement-v1:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntitlementClaims {
    pub version: u8,
    pub token_id: String,
    pub mac: String,
    #[serde(default)]
    pub batch_id: Option<String>,
    pub sku: String,
    pub entitlements: Vec<String>,
    pub issued_at: i64,
    pub expires_at: i64,
    pub issuer_key_id: String,
}

fn sign_input(payload_b64: &str) -> Vec<u8> {
    let mut msg = Vec::with_capacity(DOMAIN_TOKEN_SIGN.len() + payload_b64.len());
    msg.extend_from_slice(DOMAIN_TOKEN_SIGN);
    msg.extend_from_slice(payload_b64.as_bytes());
    msg
}

/// Sign an `EntitlementClaims` payload into compact `swav1.<payload_b64>.<sig_b64>`.
pub fn sign_entitlement_token(
    signing_key: &SigningKey,
    mut claims: EntitlementClaims,
) -> Result<String> {
    claims.version = TOKEN_VERSION;
    claims.mac = normalize_mac(&claims.mac)?;
    if let Some(ref bid) = claims.batch_id {
        claims.batch_id = Some(normalize_batch_id(bid)?);
    }
    claims.entitlements.sort();
    claims.entitlements.dedup();
    claims.issuer_key_id = verifying_key_id(&signing_key.verifying_key());

    let json = serde_json::to_vec(&claims).context("Serialize entitlement claims")?;
    let payload_b64 = URL_SAFE_NO_PAD.encode(json);
    let msg = sign_input(&payload_b64);
    let sig: Signature = signing_key.sign(&msg);
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes());
    Ok(format!("{TOKEN_PREFIX}.{payload_b64}.{sig_b64}"))
}

/// Verify an offline `swav1.*` Entitlement Token against `entitlement-issuer.pub`,
/// expected adapter MAC, and current UTC timestamp (with `clock_skew_secs` grace).
pub fn verify_entitlement_token(
    verifying_key: &VerifyingKey,
    token: &str,
    expected_mac: Option<&str>,
    now_unix: i64,
    clock_skew_secs: i64,
) -> Result<EntitlementClaims> {
    let mut parts = token.trim().split('.');
    let prefix = parts.next().unwrap_or_default();
    let payload_b64 = parts
        .next()
        .ok_or_else(|| anyhow::anyhow!("Malformed entitlement token: missing payload"))?;
    let sig_b64 = parts
        .next()
        .ok_or_else(|| anyhow::anyhow!("Malformed entitlement token: missing signature"))?;
    if parts.next().is_some() || prefix != TOKEN_PREFIX {
        bail!("Unsupported entitlement token format");
    }

    let sig_raw = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .context("Decode base64url token signature")?;
    let sig_arr: [u8; 64] = sig_raw
        .try_into()
        .map_err(|_| anyhow::anyhow!("Ed25519 signature must be 64 bytes"))?;
    let sig = Signature::from_bytes(&sig_arr);

    let msg = sign_input(payload_b64);
    verifying_key
        .verify(&msg, &sig)
        .map_err(|e| anyhow::anyhow!("Entitlement token signature verification failed: {e}"))?;

    let payload_raw = URL_SAFE_NO_PAD
        .decode(payload_b64)
        .context("Decode base64url token claims")?;
    let claims: EntitlementClaims =
        serde_json::from_slice(&payload_raw).context("Parse entitlement token claims JSON")?;

    if claims.version != TOKEN_VERSION {
        bail!("Unsupported entitlement token version {}", claims.version);
    }
    let norm_claims_mac = normalize_mac(&claims.mac)?;
    if let Some(exp_mac) = expected_mac {
        let norm_exp = normalize_mac(exp_mac)?;
        if norm_claims_mac != norm_exp {
            bail!("Entitlement token MAC mismatch: token={norm_claims_mac}, adapter={norm_exp}");
        }
    }
    let expected_kid = verifying_key_id(verifying_key);
    if claims.issuer_key_id != expected_kid {
        bail!(
            "Entitlement token issuer_key_id mismatch: token={}, expected={expected_kid}",
            claims.issuer_key_id
        );
    }
    if now_unix - clock_skew_secs > claims.expires_at {
        bail!(
            "Entitlement token expired at {} (now={now_unix})",
            claims.expires_at
        );
    }
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_claims(issued_at: i64) -> EntitlementClaims {
        EntitlementClaims {
            version: TOKEN_VERSION,
            token_id: "00000000-0000-4000-8000-000000000001".to_string(),
            mac: "84:C7:BB:57:C1:74".to_string(),
            batch_id: Some("FA2604".to_string()),
            sku: "SW-ADAPTER-V2".to_string(),
            entitlements: vec![
                "roadshow-pro".to_string(),
                "obs-deck-pro".to_string(),
                "obs-deck-pro".to_string(),
            ],
            issued_at,
            expires_at: issued_at + DEFAULT_ENTITLEMENT_TTL_SECS,
            issuer_key_id: String::new(),
        }
    }

    #[test]
    fn sign_and_verify_roundtrip_and_negative_cases() {
        let sk = SigningKey::from_bytes(&[0x33u8; 32]);
        let vk = sk.verifying_key();
        let now = 1_797_000_000;
        let token = sign_entitlement_token(&sk, sample_claims(now)).expect("sign");

        let verified =
            verify_entitlement_token(&vk, &token, Some("84:c7:bb:57:c1:74"), now + 10, 60)
                .expect("verify");
        assert_eq!(verified.entitlements, vec!["obs-deck-pro", "roadshow-pro"]);
        assert_eq!(verified.mac, "84:c7:bb:57:c1:74");

        // Wrong MAC rejected
        assert!(
            verify_entitlement_token(&vk, &token, Some("aa:bb:cc:dd:ee:ff"), now + 10, 60).is_err()
        );

        // Wrong key rejected
        let other_vk = SigningKey::from_bytes(&[0x44u8; 32]).verifying_key();
        assert!(verify_entitlement_token(&other_vk, &token, None, now + 10, 60).is_err());

        // Expired token rejected
        assert!(
            verify_entitlement_token(
                &vk,
                &token,
                None,
                now + DEFAULT_ENTITLEMENT_TTL_SECS + 120,
                60
            )
            .is_err()
        );

        // Tampered payload rejected
        let mut bytes = token.into_bytes();
        let flip_idx = bytes.len() / 2;
        bytes[flip_idx] = if bytes[flip_idx] == b'A' { b'B' } else { b'A' };
        let tampered = String::from_utf8(bytes).unwrap();
        assert!(verify_entitlement_token(&vk, &tampered, None, now + 10, 60).is_err());
    }
}
