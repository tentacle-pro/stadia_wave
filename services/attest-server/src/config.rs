use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use ed25519_dalek::{SigningKey, VerifyingKey};
use serde::Deserialize;
use wave_entitlement::{
    DEFAULT_ENTITLEMENT_TTL_SECS, ensure_isolated_issuer_key, load_ed25519_signing_key_file,
    load_ed25519_signing_key_str, load_ed25519_verifying_key_file, load_ed25519_verifying_key_str,
    normalize_mac, parse_32b_secret,
};

pub const LEGACY_PROTO_001_MAC: &str = "84:c7:bb:57:c1:74";

#[derive(Debug, Clone)]
pub struct LegacyWhitelistEntry {
    pub mac: String,
    pub k_device: [u8; 32],
    pub sku: String,
    pub entitlements: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct LegacyWhitelistJsonEntry {
    mac: String,
    key_hex: String,
    #[serde(default = "default_legacy_sku")]
    sku: String,
    #[serde(default = "default_entitlements")]
    entitlements: Vec<String>,
}

fn default_legacy_sku() -> String {
    "SW-ADAPTER-PROTO-001".to_string()
}

fn default_entitlements() -> Vec<String> {
    vec![
        "obs-deck-pro".to_string(),
        "presenter-pro".to_string(),
        "roadshow-pro".to_string(),
    ]
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind_addr: SocketAddr,
    pub k_master: [u8; 32],
    pub issuer_signing_key: SigningKey,
    pub forbidden_pubkeys: Vec<(String, VerifyingKey)>,
    pub legacy_whitelist: HashMap<String, LegacyWhitelistEntry>,
    pub admin_token: Option<String>,
    pub ledger_path: Option<PathBuf>,
    pub challenge_ttl_secs: i64,
    pub token_ttl_secs: i64,
    pub refresh_after_secs: i64,
    pub default_direct_sku: String,
    pub default_direct_entitlements: Vec<String>,
    pub plugins_dir: Option<PathBuf>,
    pub stripe_checkout_enabled: bool,
    pub community_promo_active: bool,
    pub promo_ttl_secs: i64,
    pub store_url: String,
}

impl ServerConfig {
    /// Enforce Section 3.B.1 4-key isolation: `entitlement-issuer.secret` MUST NOT
    /// share key material with `builderclub-root` or `update`.
    pub fn validate_key_isolation(&self) -> Result<()> {
        let issuer_vk = self.issuer_signing_key.verifying_key();
        let refs: Vec<(&str, &VerifyingKey)> = self
            .forbidden_pubkeys
            .iter()
            .map(|(label, vk)| (label.as_str(), vk))
            .collect();
        ensure_isolated_issuer_key(&issuer_vk, &refs)
    }

    pub fn from_env() -> Result<Self> {
        let bind_addr: SocketAddr = env_or("SWAV_BIND_ADDR", "127.0.0.1:8787")
            .parse()
            .context("Parse SWAV_BIND_ADDR")?;

        let k_master = load_secret_from_env_or_file("SWAV_K_MASTER", "SWAV_K_MASTER_FILE")?;
        let issuer_signing_key =
            load_signing_key_from_env_or_file("SWAV_ISSUER_SECRET", "SWAV_ISSUER_SECRET_FILE")?;

        let mut forbidden_pubkeys = Vec::new();
        if let Some(vk) =
            load_optional_verifying_key("SWAV_FORBIDDEN_ROOT_PUB", "SWAV_FORBIDDEN_ROOT_PUB_FILE")?
        {
            forbidden_pubkeys.push(("builderclub-root".to_string(), vk));
        }
        if let Some(vk) = load_optional_verifying_key(
            "SWAV_FORBIDDEN_UPDATE_PUB",
            "SWAV_FORBIDDEN_UPDATE_PUB_FILE",
        )? {
            forbidden_pubkeys.push(("update".to_string(), vk));
        }

        let mut legacy_whitelist = HashMap::new();
        if let Ok(proto_key_hex) = std::env::var("SWAV_LEGACY_PROTO_001_KEY_HEX") {
            let trimmed = proto_key_hex.trim();
            if !trimmed.is_empty() {
                let k_device =
                    parse_32b_secret(trimmed).context("Parse SWAV_LEGACY_PROTO_001_KEY_HEX")?;
                let mac = normalize_mac(LEGACY_PROTO_001_MAC)?;
                legacy_whitelist.insert(
                    mac.clone(),
                    LegacyWhitelistEntry {
                        mac,
                        k_device,
                        sku: default_legacy_sku(),
                        entitlements: default_entitlements(),
                    },
                );
            }
        }
        if let Ok(path_str) = std::env::var("SWAV_LEGACY_WHITELIST_FILE") {
            let trimmed = path_str.trim();
            if !trimmed.is_empty() {
                let raw = fs::read_to_string(trimmed)
                    .with_context(|| format!("Read SWAV_LEGACY_WHITELIST_FILE {trimmed}"))?;
                let items: Vec<LegacyWhitelistJsonEntry> =
                    serde_json::from_str(&raw).context("Parse SWAV_LEGACY_WHITELIST_FILE JSON")?;
                for item in items {
                    let mac = normalize_mac(&item.mac)?;
                    let k_device = parse_32b_secret(&item.key_hex)?;
                    legacy_whitelist.insert(
                        mac.clone(),
                        LegacyWhitelistEntry {
                            mac,
                            k_device,
                            sku: item.sku,
                            entitlements: item.entitlements,
                        },
                    );
                }
            }
        }

        let admin_token = std::env::var("SWAV_ADMIN_TOKEN")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let ledger_path = std::env::var("SWAV_LEDGER_PATH")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);

        let challenge_ttl_secs = env_parse_i64("SWAV_CHALLENGE_TTL_SECS", 120)?;
        let token_ttl_secs = env_parse_i64("SWAV_TOKEN_TTL_SECS", DEFAULT_ENTITLEMENT_TTL_SECS)?;
        let refresh_after_secs = env_parse_i64("SWAV_REFRESH_AFTER_SECS", 86_400)?;

        let default_direct_sku = env_or("SWAV_DIRECT_SKU", "SW-ADAPTER-V2");
        let default_direct_entitlements = match std::env::var("SWAV_DIRECT_ENTITLEMENTS") {
            Ok(raw) if !raw.trim().is_empty() => raw
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            _ => default_entitlements(),
        };

        let plugins_dir = std::env::var("SWAV_PLUGINS_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let stripe_checkout_enabled = env_bool("SWAV_STRIPE_ENABLED", false);
        let community_promo_active = env_bool("SWAV_COMMUNITY_PROMO", !stripe_checkout_enabled);
        let promo_ttl_secs = env_parse_i64("SWAV_PROMO_TTL_SECS", 7 * 86_400)?;
        let store_url = env_or("SWAV_STORE_URL", "https://builderclub.io/store");

        let cfg = Self {
            bind_addr,
            k_master,
            issuer_signing_key,
            forbidden_pubkeys,
            legacy_whitelist,
            admin_token,
            ledger_path,
            challenge_ttl_secs,
            token_ttl_secs,
            refresh_after_secs,
            default_direct_sku,
            default_direct_entitlements,
            plugins_dir,
            stripe_checkout_enabled,
            community_promo_active,
            promo_ttl_secs,
            store_url,
        };
        cfg.validate_key_isolation()?;
        Ok(cfg)
    }
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn env_parse_i64(key: &str, default: i64) -> Result<i64> {
    match std::env::var(key) {
        Ok(v) if !v.trim().is_empty() => v
            .trim()
            .parse::<i64>()
            .with_context(|| format!("Parse {key}")),
        _ => Ok(default),
    }
}

fn env_bool(key: &str, default: bool) -> bool {
    match std::env::var(key) {
        Ok(v) => match v.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => true,
            "0" | "false" | "no" | "off" => false,
            _ => default,
        },
        Err(_) => default,
    }
}

fn load_secret_from_env_or_file(var: &str, file_var: &str) -> Result<[u8; 32]> {
    if let Ok(path) = std::env::var(file_var)
        && !path.trim().is_empty()
    {
        let raw = fs::read_to_string(path.trim())
            .with_context(|| format!("Read {file_var} ({})", path.trim()))?;
        return parse_32b_secret(&raw);
    }
    if let Ok(val) = std::env::var(var)
        && !val.trim().is_empty()
    {
        return parse_32b_secret(&val);
    }
    bail!("Missing required secret env var: set {file_var} or {var}")
}

fn load_signing_key_from_env_or_file(var: &str, file_var: &str) -> Result<SigningKey> {
    if let Ok(path) = std::env::var(file_var)
        && !path.trim().is_empty()
    {
        return load_ed25519_signing_key_file(PathBuf::from(path.trim()).as_path());
    }
    if let Ok(val) = std::env::var(var)
        && !val.trim().is_empty()
    {
        return load_ed25519_signing_key_str(&val);
    }
    bail!("Missing required signing key env var: set {file_var} or {var}")
}

fn load_optional_verifying_key(var: &str, file_var: &str) -> Result<Option<VerifyingKey>> {
    if let Ok(path) = std::env::var(file_var)
        && !path.trim().is_empty()
    {
        return Ok(Some(load_ed25519_verifying_key_file(
            PathBuf::from(path.trim()).as_path(),
        )?));
    }
    if let Ok(val) = std::env::var(var)
        && !val.trim().is_empty()
    {
        return Ok(Some(load_ed25519_verifying_key_str(&val)?));
    }
    Ok(None)
}
