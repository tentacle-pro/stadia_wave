//! Commercial `.nshpkg` TrustStore verification, Dual-Track Entitlement Gate,
//! and Active Profile Radio Model (Workstream C).
//!
//! Policy highlights:
//! - Official StadiaWave hardware (`eFuse HMAC_UP` attested or valid offline cached
//!   `Entitlement Token`) permanently unlocks all commercial plugins for free.
//! - Community DIY adapters ALWAYS traverse the full Entitlement Gate and package
//!   verification pipeline: during the launch promo window they run under
//!   `CommunityPromo` (`community_promo`), and toggling `SWAV_STRIPE_ENABLED=1`
//!   switches seamlessly to paid license enforcement without a client release.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use nsh_package::{PublicKey, TrustStore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wave_entitlement::{
    CachedEntitlement, EntitlementClaims, FileTokenCache, PluginCatalogResponse, TokenCacheStore,
    load_ed25519_verifying_key_str, verify_entitlement_token,
};

/// Embedded BuilderClub root public key (`~/.config/stadiawave/builderclub-root.pub`).
/// Used exclusively to verify signed `.nshpkg` commercial plugin bundles.
pub const BUILDERCLUB_ROOT_PUB_B64: &str = "zy7hmrV3AFRWnOwfY+JwkXYBxJ8RZacOLb3j5ecJe/U=";

/// Embedded BuilderClub entitlement issuer public key (`~/.config/stadiawave/entitlement-issuer.pub`).
/// Strictly isolated from `builderclub-root` and `update` keys (3.B.1).
pub const ENTITLEMENT_ISSUER_PUB_B64: &str = "Nj4NhVOugkG+bk9hZvS8d7qScwG6i1tD9XCCb4VsnCA=";

pub const BUILDERCLUB_STORE_URL: &str = "https://builderclub.io/store";

pub const PRESENTER_PRO_APP_ID: &str = "io.builderclub.stadiawave.presenter-pro";
pub const PRESENTER_PRO_SLUG: &str = "presenter-pro";

#[allow(dead_code)]
pub const OBS_DECK_PRO_APP_ID: &str = "io.builderclub.stadiawave.obs-deck-pro";
#[allow(dead_code)]
pub const OBS_DECK_PRO_SLUG: &str = "obs-deck-pro";

const CLOCK_SKEW_SECS: i64 = 300;
const COMMUNITY_PROMO_ID: &str = "community_promo_v1";

/// Mutually exclusive active control profile (Active Profile Radio Model, 3.C.1).
/// Only one profile may own the 17-button input plane at any time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveProfile {
    #[default]
    BasicRemote,
    PresenterPro,
    #[allow(dead_code)]
    ObsDeckPro,
}

impl ActiveProfile {
    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BasicRemote => "basic_remote",
            Self::PresenterPro => "presenter_pro",
            Self::ObsDeckPro => "obs_deck_pro",
        }
    }

    #[allow(dead_code)]
    pub fn plugin_slug(self) -> Option<&'static str> {
        match self {
            Self::BasicRemote => None,
            Self::PresenterPro => Some(PRESENTER_PRO_SLUG),
            Self::ObsDeckPro => Some(OBS_DECK_PRO_SLUG),
        }
    }

    #[allow(dead_code)]
    pub fn is_commercial(self) -> bool {
        !matches!(self, Self::BasicRemote)
    }
}

/// Runtime commercial policy controlling the "community_promo -> Stripe" switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntitlementPolicy {
    /// When `true`, community DIY devices require a verified paid license token.
    /// When `false` (default launch phase), community devices receive a gated
    /// `CommunityPromo` pass if `community_promo_active` is also `true`.
    pub stripe_checkout_enabled: bool,
    pub community_promo_active: bool,
    pub promo_expires_at: Option<i64>,
}

impl Default for EntitlementPolicy {
    fn default() -> Self {
        Self::from_env()
    }
}

impl EntitlementPolicy {
    pub fn from_env() -> Self {
        let stripe = env_truthy("SWAV_STRIPE_ENABLED").unwrap_or(false);
        let promo = env_truthy("SWAV_COMMUNITY_PROMO").unwrap_or(!stripe);
        let promo_expires_at = std::env::var("SWAV_PROMO_EXPIRES_AT")
            .ok()
            .and_then(|v| v.trim().parse::<i64>().ok());
        Self {
            stripe_checkout_enabled: stripe,
            community_promo_active: promo,
            promo_expires_at,
        }
    }
}

fn env_truthy(name: &str) -> Option<bool> {
    let raw = std::env::var(name).ok()?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntitlementVerdict {
    OfficialHardware {
        mac: Option<String>,
        batch_id: Option<String>,
        offline_cached: bool,
    },
    PaidLicense {
        token_id: String,
        expires_at: i64,
    },
    CommunityPromo {
        promo_id: String,
    },
    Locked {
        reason: String,
        store_url: &'static str,
    },
}

impl EntitlementVerdict {
    #[allow(dead_code)]
    pub fn is_allowed(&self) -> bool {
        !matches!(self, Self::Locked { .. })
    }

    #[allow(dead_code)]
    pub fn is_official(&self) -> bool {
        matches!(self, Self::OfficialHardware { .. })
    }

    #[allow(dead_code)]
    pub fn is_promo(&self) -> bool {
        matches!(self, Self::CommunityPromo { .. })
    }

    pub fn is_locked(&self) -> bool {
        matches!(self, Self::Locked { .. })
    }

    #[allow(dead_code)]
    pub fn store_url(&self) -> &'static str {
        match self {
            Self::Locked { store_url, .. } => store_url,
            _ => BUILDERCLUB_STORE_URL,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntitlementContext {
    pub official_adapter_verified: bool,
    pub official_adapter_mac: Option<String>,
    pub official_adapter_batch_id: Option<String>,
    pub paid_license_token: Option<String>,
}

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn claims_cover_plugin(claims: &EntitlementClaims, plugin_slug: &str) -> bool {
    claims.entitlements.iter().any(|item| {
        item == "*"
            || item.eq_ignore_ascii_case(plugin_slug)
            || (plugin_slug == PRESENTER_PRO_SLUG && item.eq_ignore_ascii_case("roadshow-pro"))
    })
}

/// Evaluate the Dual-Track Entitlement Gate for a given commercial plugin slug.
pub fn evaluate_entitlement(
    plugin_slug: &str,
    ctx: &EntitlementContext,
    policy: &EntitlementPolicy,
    now_unix: i64,
) -> EntitlementVerdict {
    evaluate_entitlement_with_key(
        plugin_slug,
        ctx,
        policy,
        now_unix,
        ENTITLEMENT_ISSUER_PUB_B64,
    )
}

pub fn evaluate_entitlement_with_key(
    plugin_slug: &str,
    ctx: &EntitlementContext,
    policy: &EntitlementPolicy,
    now_unix: i64,
    issuer_pub_b64: &str,
) -> EntitlementVerdict {
    // Track 1: Official StadiaWave hardware permanently unlocks all commercial plugins.
    if ctx.official_adapter_verified {
        return EntitlementVerdict::OfficialHardware {
            mac: ctx.official_adapter_mac.clone(),
            batch_id: ctx.official_adapter_batch_id.clone(),
            offline_cached: false,
        };
    }

    // Track 1b: Offline cached Official Hardware Entitlement Token (0ms SWR unlock).
    if let Some(mac) = ctx.official_adapter_mac.as_deref()
        && let Some(claims) = check_offline_official_token(mac, now_unix, issuer_pub_b64)
        && claims_cover_plugin(&claims, plugin_slug)
    {
        return EntitlementVerdict::OfficialHardware {
            mac: Some(claims.mac),
            batch_id: claims.batch_id,
            offline_cached: true,
        };
    }

    // Track 2: Paid License Token (Stripe / BuilderClub Store order).
    if let Some(token) = ctx.paid_license_token.as_deref()
        && !token.trim().is_empty()
        && let Ok(vk) = load_ed25519_verifying_key_str(issuer_pub_b64)
        && let Ok(claims) = verify_entitlement_token(&vk, token, None, now_unix, CLOCK_SKEW_SECS)
        && claims_cover_plugin(&claims, plugin_slug)
    {
        return EntitlementVerdict::PaidLicense {
            token_id: claims.token_id,
            expires_at: claims.expires_at,
        };
    }

    // Track 3: Community DIY Promo ("fake free, real gate").
    if !policy.stripe_checkout_enabled && policy.community_promo_active {
        let within_window = policy
            .promo_expires_at
            .map(|exp| now_unix <= exp)
            .unwrap_or(true);
        if within_window {
            return EntitlementVerdict::CommunityPromo {
                promo_id: COMMUNITY_PROMO_ID.to_string(),
            };
        }
    }

    EntitlementVerdict::Locked {
        reason: format!(
            "Commercial plugin '{plugin_slug}' requires an Official StadiaWave Adapter or a Paid License"
        ),
        store_url: BUILDERCLUB_STORE_URL,
    }
}

pub fn entitlement_cache_dir() -> PathBuf {
    directories::ProjectDirs::from("io", "builderclub", "StadiaWave")
        .map(|d| d.data_dir().join("entitlements"))
        .unwrap_or_else(|| std::env::temp_dir().join("stadiawave-entitlements"))
}

pub fn trust_store_dir() -> PathBuf {
    directories::ProjectDirs::from("io", "builderclub", "StadiaWave")
        .map(|d| d.data_dir().join("trust-store"))
        .unwrap_or_else(|| std::env::temp_dir().join("stadiawave-trust-store"))
}

pub fn commercial_plugins_dir() -> PathBuf {
    directories::ProjectDirs::from("io", "builderclub", "StadiaWave")
        .map(|d| d.data_dir().join("plugins-pro"))
        .unwrap_or_else(|| std::env::temp_dir().join("stadiawave-plugins-pro"))
}

/// Persist an attested Official Hardware Entitlement Token to the local SWR cache
/// after verifying its Ed25519 signature against `entitlement-issuer.pub`.
pub fn cache_official_token(mac: &str, token: &str, now_unix: i64) -> Result<EntitlementClaims> {
    let vk = load_ed25519_verifying_key_str(ENTITLEMENT_ISSUER_PUB_B64)
        .context("parse embedded entitlement-issuer.pub")?;
    let claims = verify_entitlement_token(&vk, token, Some(mac), now_unix, CLOCK_SKEW_SECS)
        .context("verify official entitlement token before caching")?;
    let cache = FileTokenCache::new(entitlement_cache_dir());
    cache.save(
        mac,
        &CachedEntitlement {
            token: token.to_string(),
            last_revalidated_at: now_unix,
        },
    )?;
    Ok(claims)
}

pub fn check_offline_official_token(
    mac: &str,
    now_unix: i64,
    issuer_pub_b64: &str,
) -> Option<EntitlementClaims> {
    let vk = load_ed25519_verifying_key_str(issuer_pub_b64).ok()?;
    let cache = FileTokenCache::new(entitlement_cache_dir());
    let cached = cache.load(mac).ok()??;
    verify_entitlement_token(&vk, &cached.token, Some(mac), now_unix, CLOCK_SKEW_SECS).ok()
}

/// Verified metadata for a signed `.nshpkg` commercial plugin bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPluginPackage {
    pub app_id: String,
    pub version: String,
    pub build: u64,
    pub key_id: String,
    pub sha256: String,
    pub source_bytes: usize,
}

/// Host-side `nsh-package 0.9.0` TrustStore wrapper trusting `builderclub-root.pub`.
pub struct PluginTrustHost {
    store: TrustStore,
}

impl PluginTrustHost {
    pub fn open_default() -> Result<Self> {
        Self::open_with_root(&trust_store_dir(), BUILDERCLUB_ROOT_PUB_B64)
    }

    pub fn open_with_root(dir: &Path, root_pub_b64: &str) -> Result<Self> {
        fs::create_dir_all(dir)
            .with_context(|| format!("create trust store dir {}", dir.display()))?;
        let root_key = PublicKey::from_base64(root_pub_b64)
            .context("parse builderclub-root.pub for nsh-package TrustStore")?;
        let mut store =
            TrustStore::open(dir).with_context(|| format!("open TrustStore {}", dir.display()))?;
        store.add_root(root_key);
        Ok(Self { store })
    }

    /// Verify a `.nshpkg` bundle's signature, certificate chain, hash integrity,
    /// and expected `app_id`, then record its build number for anti-rollback.
    pub fn verify_and_accept(
        &mut self,
        pkg_bytes: &[u8],
        expected_app_id: &str,
    ) -> Result<VerifiedPluginPackage> {
        let verified = self
            .store
            .verify(pkg_bytes, nsh_package::RUNTIME_VERSION)
            .context("nsh-package TrustStore signature/integrity verification failed")?;
        if verified.app.id != expected_app_id {
            bail!(
                "Package app_id mismatch: expected={expected_app_id}, got={}",
                verified.app.id
            );
        }
        self.store
            .accept(&verified)
            .context("TrustStore anti-rollback accept failed")?;
        Ok(VerifiedPluginPackage {
            app_id: verified.app.id,
            version: verified.app.version,
            build: verified.app.build,
            key_id: verified.key_id,
            sha256: verified.sha256,
            source_bytes: verified.source.len(),
        })
    }

    pub fn verify_file(
        &mut self,
        path: &Path,
        expected_app_id: &str,
    ) -> Result<VerifiedPluginPackage> {
        let bytes = fs::read(path)
            .with_context(|| format!("read commercial plugin package {}", path.display()))?;
        self.verify_and_accept(&bytes, expected_app_id)
    }
}

/// Inspect `<data_dir>/plugins-pro/<slug>.nshpkg` if present on disk and verify
/// it through `nsh-package 0.9.0` `TrustStore`. Results are cached per file
/// `(len, modified)` so UI redraws never re-verify or rewrite the TrustStore.
pub fn verify_installed_bundle(
    slug: &str,
    expected_app_id: &str,
) -> Option<Result<VerifiedPluginPackage>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    type CacheKey = (String, String, u64, Option<SystemTime>);
    static CACHE: OnceLock<Mutex<HashMap<CacheKey, Result<VerifiedPluginPackage, String>>>> =
        OnceLock::new();

    let dir = commercial_plugins_dir();
    let candidate = dir.join(format!("{slug}.nshpkg"));
    let meta = fs::metadata(&candidate).ok()?;
    let key = (
        slug.to_string(),
        expected_app_id.to_string(),
        meta.len(),
        meta.modified().ok(),
    );
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(cached) = cache.lock().unwrap().get(&key).cloned() {
        return Some(cached.map_err(|e| anyhow::anyhow!("{e}")));
    }
    let res = PluginTrustHost::open_default()
        .and_then(|mut host| host.verify_file(&candidate, expected_app_id));
    cache.lock().unwrap().insert(
        key,
        res.as_ref().map(Clone::clone).map_err(|e| format!("{e:#}")),
    );
    Some(res)
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum PluginSyncOutcome {
    InstalledFromCloud(VerifiedPluginPackage),
    UpToDate(VerifiedPluginPackage),
    Locked { store_url: String },
    OfflineFallback(Option<VerifiedPluginPackage>),
}

/// Sync a signed commercial `.nshpkg` bundle from `api.builderclub.io`:
/// 1. Queries `GET /api/v1/plugins/catalog` with optional Bearer token.
/// 2. Respects server-side entitlement lock (`download_url == None`).
/// 3. Skips downloading when local verified bundle already matches `sha256`.
/// 4. Downloads bytes, verifies SHA-256 + `nsh-package 0.9.0` `TrustStore`
///    signature & anti-rollback, and atomically writes into `plugins-pro/`.
pub fn sync_plugin_from_cloud(
    base_url: &str,
    slug: &str,
    expected_app_id: &str,
    bearer_token: Option<&str>,
) -> Result<PluginSyncOutcome> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("build plugin sync runtime")?;
    rt.block_on(async {
        let base = base_url.trim_end_matches('/');
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .context("build plugin sync HTTP client")?;
        let mut req = client.get(format!("{base}/api/v1/plugins/catalog"));
        if let Some(tok) = bearer_token.filter(|t| !t.trim().is_empty()) {
            req = req.bearer_auth(tok.trim());
        }
        let resp = match req.send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                log::debug!("Plugin catalog returned HTTP {}", r.status());
                let existing = verify_installed_bundle(slug, expected_app_id).and_then(Result::ok);
                return Ok(PluginSyncOutcome::OfflineFallback(existing));
            }
            Err(err) => {
                log::debug!("Plugin catalog unreachable (offline fallback): {err}");
                let existing = verify_installed_bundle(slug, expected_app_id).and_then(Result::ok);
                return Ok(PluginSyncOutcome::OfflineFallback(existing));
            }
        };
        let catalog: PluginCatalogResponse =
            resp.json().await.context("decode PluginCatalogResponse")?;
        let Some(item) = catalog.plugins.into_iter().find(|p| p.slug == slug) else {
            let existing = verify_installed_bundle(slug, expected_app_id).and_then(Result::ok);
            return Ok(PluginSyncOutcome::OfflineFallback(existing));
        };
        let Some(download_path) = item.download_url else {
            return Ok(PluginSyncOutcome::Locked {
                store_url: item.store_url,
            });
        };
        if let Some(Ok(existing)) = verify_installed_bundle(slug, expected_app_id)
            && existing.sha256.eq_ignore_ascii_case(&item.sha256)
        {
            return Ok(PluginSyncOutcome::UpToDate(existing));
        }
        let dl_url =
            if download_path.starts_with("http://") || download_path.starts_with("https://") {
                download_path
            } else {
                format!("{base}{download_path}")
            };
        let auth = bearer_token
            .filter(|t| !t.trim().is_empty())
            .or(catalog.promo_token.as_deref());
        let mut dl_req = client.get(&dl_url);
        if let Some(tok) = auth {
            dl_req = dl_req.bearer_auth(tok.trim());
        }
        let dl_resp = dl_req.send().await.context("download plugin bundle")?;
        if dl_resp.status() == reqwest::StatusCode::FORBIDDEN {
            return Ok(PluginSyncOutcome::Locked {
                store_url: item.store_url,
            });
        }
        if !dl_resp.status().is_success() {
            bail!("Plugin download returned HTTP {}", dl_resp.status());
        }
        let bytes = dl_resp.bytes().await.context("read plugin bundle bytes")?;
        let actual_sha = hex::encode(Sha256::digest(&bytes));
        if !actual_sha.eq_ignore_ascii_case(&item.sha256) {
            bail!(
                "Plugin SHA-256 mismatch for {slug}: expected={}, got={actual_sha}",
                item.sha256
            );
        }
        let verified = PluginTrustHost::open_default()?
            .verify_and_accept(&bytes, expected_app_id)
            .context("verify downloaded commercial plugin")?;
        let dir = commercial_plugins_dir();
        fs::create_dir_all(&dir)
            .with_context(|| format!("create plugins dir {}", dir.display()))?;
        let target = dir.join(format!("{slug}.nshpkg"));
        let tmp = dir.join(format!(".tmp_{slug}_{}", uuid::Uuid::new_v4()));
        fs::write(&tmp, &bytes).with_context(|| format!("write temp {}", tmp.display()))?;
        fs::rename(&tmp, &target)
            .with_context(|| format!("install plugin {}", target.display()))?;
        Ok(PluginSyncOutcome::InstalledFromCloud(verified))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wave_entitlement::{
        DEFAULT_ENTITLEMENT_TTL_SECS, TOKEN_VERSION, encode_key_base64,
        load_ed25519_signing_key_str, sign_entitlement_token,
    };

    #[test]
    fn embedded_public_keys_parse_cleanly() {
        PublicKey::from_base64(BUILDERCLUB_ROOT_PUB_B64).expect("valid nsh root pubkey");
        load_ed25519_verifying_key_str(ENTITLEMENT_ISSUER_PUB_B64)
            .expect("valid entitlement issuer pubkey");
    }

    #[test]
    fn official_hardware_always_unlocks_even_with_stripe_enabled() {
        let ctx = EntitlementContext {
            official_adapter_verified: true,
            official_adapter_mac: Some("84:c7:bb:57:c1:74".into()),
            official_adapter_batch_id: Some("FA2604".into()),
            paid_license_token: None,
        };
        let policy = EntitlementPolicy {
            stripe_checkout_enabled: true,
            community_promo_active: false,
            promo_expires_at: None,
        };
        let verdict = evaluate_entitlement(PRESENTER_PRO_SLUG, &ctx, &policy, 1_800_000_000);
        assert!(verdict.is_official());
        assert!(verdict.is_allowed());
    }

    #[test]
    fn community_diy_runs_in_promo_then_locks_when_stripe_enabled() {
        let ctx = EntitlementContext::default();
        let promo_policy = EntitlementPolicy {
            stripe_checkout_enabled: false,
            community_promo_active: true,
            promo_expires_at: None,
        };
        let v_promo = evaluate_entitlement(PRESENTER_PRO_SLUG, &ctx, &promo_policy, 1_800_000_000);
        assert!(v_promo.is_promo());
        assert!(v_promo.is_allowed());

        let stripe_policy = EntitlementPolicy {
            stripe_checkout_enabled: true,
            community_promo_active: false,
            promo_expires_at: None,
        };
        let v_locked =
            evaluate_entitlement(PRESENTER_PRO_SLUG, &ctx, &stripe_policy, 1_800_000_000);
        assert!(v_locked.is_locked());
        assert!(!v_locked.is_allowed());
        assert_eq!(v_locked.store_url(), BUILDERCLUB_STORE_URL);
    }

    #[test]
    fn paid_license_token_unlocks_when_stripe_enabled() {
        let sk = load_ed25519_signing_key_str(&hex::encode([0x77u8; 32])).expect("signing key");
        let pub_b64 = encode_key_base64(sk.verifying_key().as_bytes());
        let now = 1_800_000_000;
        let token = sign_entitlement_token(
            &sk,
            EntitlementClaims {
                version: TOKEN_VERSION,
                token_id: "lic-test-001".into(),
                mac: "00:00:00:00:00:00".into(),
                batch_id: None,
                sku: "SW-PLUGIN-PRESENTER-PRO".into(),
                entitlements: vec![PRESENTER_PRO_SLUG.into()],
                issued_at: now,
                expires_at: now + DEFAULT_ENTITLEMENT_TTL_SECS,
                issuer_key_id: String::new(),
            },
        )
        .expect("sign paid token");

        let ctx = EntitlementContext {
            paid_license_token: Some(token),
            ..Default::default()
        };
        let stripe_policy = EntitlementPolicy {
            stripe_checkout_enabled: true,
            community_promo_active: false,
            promo_expires_at: None,
        };
        let verdict = evaluate_entitlement_with_key(
            PRESENTER_PRO_SLUG,
            &ctx,
            &stripe_policy,
            now + 10,
            &pub_b64,
        );
        assert!(matches!(verdict, EntitlementVerdict::PaidLicense { .. }));
        assert!(verdict.is_allowed());

        // Different plugin slug not covered by this token stays locked.
        let other = evaluate_entitlement_with_key(
            OBS_DECK_PRO_SLUG,
            &ctx,
            &stripe_policy,
            now + 10,
            &pub_b64,
        );
        assert!(other.is_locked());
    }

    #[test]
    fn trust_store_rejects_corrupted_package() {
        let dir = std::env::temp_dir().join(format!("swav_trust_test_{}", uuid::Uuid::new_v4()));
        let mut host =
            PluginTrustHost::open_with_root(&dir, BUILDERCLUB_ROOT_PUB_B64).expect("open store");
        let err = host.verify_and_accept(b"not-a-valid-nshpkg", PRESENTER_PRO_APP_ID);
        assert!(err.is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
