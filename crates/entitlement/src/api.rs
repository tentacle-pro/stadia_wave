use serde::{Deserialize, Serialize};

use crate::token::EntitlementClaims;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChallengeRequest {
    #[serde(default)]
    pub client_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChallengeResponse {
    pub challenge_id: String,
    pub nonce_hex: String,
    pub expires_at: i64,
    pub ttl_secs: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyRequest {
    pub challenge_id: String,
    pub chip_mac: String,
    #[serde(default)]
    pub batch_id: Option<String>,
    pub key_slot: u8,
    pub mode: u8,
    pub status: u8,
    pub hmac_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyResponse {
    pub token: String,
    pub claims: EntitlementClaims,
    pub issuer_key_id: String,
    pub refresh_after_secs: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssuerPublicKeyResponse {
    pub issuer_key_id: String,
    pub public_key_base64: String,
    pub algorithm: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCatalogItem {
    pub slug: String,
    pub app_id: String,
    pub name: String,
    pub version: String,
    pub build: u64,
    pub sha256: String,
    pub size_bytes: u64,
    pub access: String,
    #[serde(default)]
    pub download_url: Option<String>,
    pub store_url: String,
    pub promo_active: bool,
    #[serde(default)]
    pub promo_expires_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCatalogResponse {
    pub stripe_checkout_enabled: bool,
    pub community_promo_active: bool,
    #[serde(default)]
    pub promo_expires_at: Option<i64>,
    #[serde(default)]
    pub promo_token: Option<String>,
    pub plugins: Vec<PluginCatalogItem>,
}
