use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::{SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

/// Parse a 32-byte secret or public key encoded as 64-char hex or base64 (standard/URL-safe).
pub fn parse_32b_secret(raw: &str) -> Result<[u8; 32]> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("Key material must not be empty");
    }
    if trimmed.len() == 64 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        let bytes = hex::decode(trimmed).context("Decode 64-char hex key")?;
        return bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("Hex key must be 32 bytes"));
    }
    if let Ok(bytes) = STANDARD.decode(trimmed)
        && bytes.len() == 32
    {
        return bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("Base64 key must be 32 bytes"));
    }
    if let Ok(bytes) = URL_SAFE_NO_PAD.decode(trimmed)
        && bytes.len() == 32
    {
        return bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("Base64url key must be 32 bytes"));
    }
    bail!("Unsupported key encoding: expected 64-char hex or 32-byte base64 (nsh keygen format)")
}

pub fn load_ed25519_signing_key_str(raw: &str) -> Result<SigningKey> {
    let bytes = parse_32b_secret(raw)?;
    Ok(SigningKey::from_bytes(&bytes))
}

pub fn load_ed25519_signing_key_file(path: &Path) -> Result<SigningKey> {
    let raw =
        fs::read_to_string(path).with_context(|| format!("Read signing key {}", path.display()))?;
    load_ed25519_signing_key_str(&raw)
}

pub fn load_ed25519_verifying_key_str(raw: &str) -> Result<VerifyingKey> {
    let bytes = parse_32b_secret(raw)?;
    VerifyingKey::from_bytes(&bytes).map_err(|e| anyhow::anyhow!("Invalid Ed25519 public key: {e}"))
}

pub fn load_ed25519_verifying_key_file(path: &Path) -> Result<VerifyingKey> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("Read verifying key {}", path.display()))?;
    load_ed25519_verifying_key_str(&raw)
}

/// Encode a 32-byte Ed25519 key in `nsh keygen` canonical Base64 format.
pub fn encode_key_base64(bytes: &[u8; 32]) -> String {
    STANDARD.encode(bytes)
}

/// Stable short key identifier (first 16 hex chars of SHA-256(verifying_key_bytes)).
pub fn verifying_key_id(vk: &VerifyingKey) -> String {
    let digest = Sha256::digest(vk.as_bytes());
    hex::encode(&digest[..8])
}

/// Enforce Section 3.B.1 4-key isolation: `entitlement-issuer.secret` MUST NEVER
/// reuse `builderclub-root.secret` or `update.secret`.
pub fn ensure_isolated_issuer_key(
    issuer_vk: &VerifyingKey,
    forbidden: &[(&str, &VerifyingKey)],
) -> Result<()> {
    for (label, forbidden_vk) in forbidden {
        if issuer_vk.as_bytes() == forbidden_vk.as_bytes() {
            bail!(
                "SECURITY VIOLATION (3.B.1): entitlement-issuer key MUST NOT reuse {label} (key_id={})",
                verifying_key_id(issuer_vk)
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_nsh_base64_and_hex_formats() {
        let seed = [0x5Au8; 32];
        let hex_str = hex::encode(seed);
        let b64_str = encode_key_base64(&seed);

        let sk1 = load_ed25519_signing_key_str(&hex_str).expect("hex signing key");
        let sk2 = load_ed25519_signing_key_str(&b64_str).expect("b64 signing key");
        assert_eq!(
            sk1.verifying_key().as_bytes(),
            sk2.verifying_key().as_bytes()
        );

        // Matches nsh keygen public key formatting
        let root_b64 = "Z4WROf8PC66YDA0JWYtBry58XiRqMfsoqQ7OFGlqFQs=";
        let vk = load_ed25519_verifying_key_str(root_b64).expect("nsh pub");
        assert_eq!(encode_key_base64(vk.as_bytes()), root_b64);
    }

    #[test]
    fn rejects_colliding_issuer_key() {
        let issuer = SigningKey::from_bytes(&[0x11u8; 32]).verifying_key();
        let root = SigningKey::from_bytes(&[0x22u8; 32]).verifying_key();
        assert!(ensure_isolated_issuer_key(&issuer, &[("builderclub-root", &root)]).is_ok());
        assert!(ensure_isolated_issuer_key(&issuer, &[("builderclub-root", &issuer)]).is_err());
    }
}
