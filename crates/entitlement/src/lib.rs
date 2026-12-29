//! Pure-Rust StadiaWave hardware attestation KDF, key-isolation guards,
//! Ed25519 Entitlement Token codec, and Stale-While-Revalidate (SWR) client.

pub mod api;
pub mod kdf;
pub mod keys;
pub mod swr;
pub mod token;

pub use api::{
    ApiErrorBody, ChallengeRequest, ChallengeResponse, IssuerPublicKeyResponse, PluginCatalogItem,
    PluginCatalogResponse, VerifyRequest, VerifyResponse,
};
pub use kdf::{
    BATCH_ID_MAX_LEN, EFUSE_USER_DATA_BYTES, compute_device_hmac, decode_batch_id_bytes,
    derive_batch_key, derive_device_key, derive_device_key_direct, derive_device_key_from_batch,
    encode_batch_id_efuse_block, normalize_batch_id, normalize_mac, verify_device_hmac,
};
pub use keys::{
    encode_key_base64, ensure_isolated_issuer_key, load_ed25519_signing_key_file,
    load_ed25519_signing_key_str, load_ed25519_verifying_key_file, load_ed25519_verifying_key_str,
    parse_32b_secret, verifying_key_id,
};
pub use swr::{
    AttestProof, CachedEntitlement, FileTokenCache, HardwareAttester, MemoryTokenCache, SwrConfig,
    SwrEntitlementClient, SwrOfflineStatus, SwrRevalidateOutcome, TokenCacheStore,
};
pub use token::{
    DEFAULT_ENTITLEMENT_TTL_SECS, EntitlementClaims, TOKEN_PREFIX, TOKEN_VERSION,
    sign_entitlement_token, verify_entitlement_token,
};
