use anyhow::{Result, bail};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

pub const BATCH_ID_MAX_LEN: usize = 8;
pub const EFUSE_USER_DATA_BYTES: usize = 32;

const DOMAIN_BATCH_KDF: &[u8] = b"stadiawave-batch-v1:";
const DOMAIN_DEVICE_KDF: &[u8] = b"stadiawave-dev-v1:";

/// Normalize a MAC address into canonical lowercase colon-separated `aa:bb:cc:dd:ee:ff`.
/// Accepts `:`, `-`, or bare 12 hex chars.
pub fn normalize_mac(raw: &str) -> Result<String> {
    let hex_only: String = raw
        .trim()
        .chars()
        .filter(|c| *c != ':' && *c != '-')
        .collect();
    if hex_only.len() != 12 || !hex_only.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("Invalid ESP32-S3 MAC address: '{raw}'");
    }
    let lower = hex_only.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    Ok(format!(
        "{}{}:{}{}:{}{}:{}{}:{}{}:{}{}",
        bytes[0] as char,
        bytes[1] as char,
        bytes[2] as char,
        bytes[3] as char,
        bytes[4] as char,
        bytes[5] as char,
        bytes[6] as char,
        bytes[7] as char,
        bytes[8] as char,
        bytes[9] as char,
        bytes[10] as char,
        bytes[11] as char,
    ))
}

/// Validate and normalize a factory `batch_id` (1..=8 ASCII chars matching `^[A-Z0-9][A-Z0-9_-]{0,7}$`).
pub fn normalize_batch_id(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('\0');
    if trimmed.is_empty() || trimmed.len() > BATCH_ID_MAX_LEN {
        bail!("batch_id must be 1..={BATCH_ID_MAX_LEN} ASCII chars, got '{raw}'");
    }
    let upper = trimmed.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    if !bytes[0].is_ascii_alphanumeric() {
        bail!("batch_id must start with ASCII alphanumeric, got '{raw}'");
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
    {
        bail!("batch_id contains unsupported characters: '{raw}'");
    }
    Ok(upper)
}

/// Encode `batch_id` into the 32-byte eFuse `BLOCK_USR_DATA` payload
/// (bytes 0..8 = ASCII NUL-padded `batch_id`, bytes 8..32 = zero).
pub fn encode_batch_id_efuse_block(batch_id: &str) -> Result<[u8; EFUSE_USER_DATA_BYTES]> {
    let norm = normalize_batch_id(batch_id)?;
    let mut block = [0u8; EFUSE_USER_DATA_BYTES];
    block[..norm.len()].copy_from_slice(norm.as_bytes());
    Ok(block)
}

/// Decode 8-byte wire/eFuse `batch_id` buffer (all-zero = `None`).
pub fn decode_batch_id_bytes(raw: &[u8]) -> Result<Option<String>> {
    let end = raw
        .iter()
        .rposition(|&b| b != 0)
        .map(|idx| idx + 1)
        .unwrap_or(0);
    if end == 0 {
        return Ok(None);
    }
    let slice = &raw[..end];
    if slice.contains(&0) {
        bail!("batch_id contains embedded NUL byte");
    }
    let s = std::str::from_utf8(slice)
        .map_err(|_| anyhow::anyhow!("batch_id in eFuse is not valid UTF-8/ASCII"))?;
    Ok(Some(normalize_batch_id(s)?))
}

/// Tier 1 KDF: `K_batch = HMAC-SHA256(K_master, "stadiawave-batch-v1:" || batch_id)`.
pub fn derive_batch_key(k_master: &[u8; 32], batch_id: &str) -> Result<[u8; 32]> {
    let norm_batch = normalize_batch_id(batch_id)?;
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(k_master).expect("32-byte HMAC-SHA256 key is valid");
    mac.update(DOMAIN_BATCH_KDF);
    mac.update(norm_batch.as_bytes());
    Ok(mac.finalize().into_bytes().into())
}

/// Tier 2 KDF (Factory): `K_device = HMAC-SHA256(K_batch, "stadiawave-dev-v1:" || chip_mac)`.
pub fn derive_device_key_from_batch(k_batch: &[u8; 32], chip_mac: &str) -> Result<[u8; 32]> {
    let norm_mac = normalize_mac(chip_mac)?;
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(k_batch).expect("32-byte HMAC-SHA256 key is valid");
    mac.update(DOMAIN_DEVICE_KDF);
    mac.update(norm_mac.as_bytes());
    Ok(mac.finalize().into_bytes().into())
}

/// Direct KDF (Founder Direct Burn without batch_id):
/// `K_device = HMAC-SHA256(K_master, "stadiawave-dev-v1:" || chip_mac)`.
pub fn derive_device_key_direct(k_master: &[u8; 32], chip_mac: &str) -> Result<[u8; 32]> {
    let norm_mac = normalize_mac(chip_mac)?;
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(k_master).expect("32-byte HMAC-SHA256 key is valid");
    mac.update(DOMAIN_DEVICE_KDF);
    mac.update(norm_mac.as_bytes());
    Ok(mac.finalize().into_bytes().into())
}

/// Full KDF dispatch: if `batch_id` is `Some`, performs two-tier `K_master -> K_batch -> K_device`;
/// otherwise derives directly from `K_master`.
pub fn derive_device_key(
    k_master: &[u8; 32],
    batch_id: Option<&str>,
    chip_mac: &str,
) -> Result<[u8; 32]> {
    match batch_id {
        Some(bid) if !bid.trim().is_empty() => {
            let k_batch = derive_batch_key(k_master, bid)?;
            derive_device_key_from_batch(&k_batch, chip_mac)
        }
        _ => derive_device_key_direct(k_master, chip_mac),
    }
}

/// Compute `HMAC-SHA256(K_device, nonce[32])` matching ESP32-S3 `esp_hmac_calculate(HMAC_UP)`.
pub fn compute_device_hmac(k_device: &[u8; 32], nonce: &[u8; 32]) -> [u8; 32] {
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(k_device).expect("32-byte HMAC-SHA256 key is valid");
    mac.update(nonce);
    mac.finalize().into_bytes().into()
}

/// Verify `HMAC-SHA256(K_device, nonce[32])` in constant time.
pub fn verify_device_hmac(k_device: &[u8; 32], nonce: &[u8; 32], expected_hmac: &[u8; 32]) -> bool {
    let actual = compute_device_hmac(k_device, nonce);
    actual.ct_eq(expected_hmac).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_vectors_match_python_tooling() {
        let k_master: [u8; 32] =
            hex::decode("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")
                .unwrap()
                .try_into()
                .unwrap();
        let nonce = [0xABu8; 32];

        let k_batch = derive_batch_key(&k_master, "fa2604").expect("batch key");
        assert_eq!(
            hex::encode(k_batch),
            "65f67798d53a9c7780132c12266647c06f76ce0354509b9237652f40352faaa2"
        );

        let k_dev_factory =
            derive_device_key(&k_master, Some("FA2604"), "84-C7-BB-57-C1-74").expect("dev key");
        assert_eq!(
            hex::encode(k_dev_factory),
            "022acf0a9a0bea8fa6ec8bfa64202fa8b987f52ad99305e9203941f3e32bc27a"
        );
        assert_eq!(
            hex::encode(compute_device_hmac(&k_dev_factory, &nonce)),
            "a35ee2a66f5a433f0d9836ba8270b6fb95ecaeaa78c917a99e6bd4a86f1a94e7"
        );

        let k_dev_direct =
            derive_device_key(&k_master, None, "84c7bb57c174").expect("direct dev key");
        assert_eq!(
            hex::encode(k_dev_direct),
            "332778c51f2646a6cf1b666ff6767946b925be208e6326cadaf188ee2fc9f089"
        );
        assert_eq!(
            hex::encode(compute_device_hmac(&k_dev_direct, &nonce)),
            "a73a9bc7d5a784cb074ba77cb1cc0fdd84ec18e92a5ba02504d21a5e265bb3b4"
        );
    }

    #[test]
    fn encode_and_decode_batch_id_efuse() {
        let blk = encode_batch_id_efuse_block("fa2604").expect("encode");
        assert_eq!(&blk[..8], b"FA2604\0\0");
        assert!(blk[8..].iter().all(|&b| b == 0));
        assert_eq!(
            decode_batch_id_bytes(&blk[..8]).unwrap().as_deref(),
            Some("FA2604")
        );
        assert_eq!(decode_batch_id_bytes(&[0u8; 8]).unwrap(), None);
        assert!(normalize_batch_id("TOOLONG99").is_err());
        assert!(normalize_batch_id("-BAD").is_err());
        assert!(normalize_mac("not-a-mac").is_err());
    }
}
