use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use ed25519_dalek::VerifyingKey;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::api::{
    ApiErrorBody, ChallengeRequest, ChallengeResponse, VerifyRequest, VerifyResponse,
};
use crate::kdf::normalize_mac;
use crate::token::{EntitlementClaims, verify_entitlement_token};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedEntitlement {
    pub token: String,
    pub last_revalidated_at: i64,
}

pub trait TokenCacheStore: Send + Sync {
    fn load(&self, mac: &str) -> Result<Option<CachedEntitlement>>;
    fn save(&self, mac: &str, entry: &CachedEntitlement) -> Result<()>;
}

#[derive(Debug, Default)]
pub struct MemoryTokenCache {
    entries: Mutex<HashMap<String, CachedEntitlement>>,
}

impl MemoryTokenCache {
    pub fn new() -> Self {
        Self::default()
    }
}

impl TokenCacheStore for MemoryTokenCache {
    fn load(&self, mac: &str) -> Result<Option<CachedEntitlement>> {
        let norm = normalize_mac(mac)?;
        let guard = self.entries.lock().unwrap();
        Ok(guard.get(&norm).cloned())
    }

    fn save(&self, mac: &str, entry: &CachedEntitlement) -> Result<()> {
        let norm = normalize_mac(mac)?;
        let mut guard = self.entries.lock().unwrap();
        guard.insert(norm, entry.clone());
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct FileTokenCache {
    dir: PathBuf,
}

impl FileTokenCache {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn path_for(&self, norm_mac: &str) -> PathBuf {
        let compact = norm_mac.replace(':', "");
        self.dir.join(format!("entitlement_{compact}.json"))
    }
}

impl TokenCacheStore for FileTokenCache {
    fn load(&self, mac: &str) -> Result<Option<CachedEntitlement>> {
        let norm = normalize_mac(mac)?;
        let path = self.path_for(&norm);
        if !path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&path).with_context(|| format!("Read {}", path.display()))?;
        let parsed = serde_json::from_str(&raw)
            .with_context(|| format!("Parse cached entitlement {}", path.display()))?;
        Ok(Some(parsed))
    }

    fn save(&self, mac: &str, entry: &CachedEntitlement) -> Result<()> {
        let norm = normalize_mac(mac)?;
        fs::create_dir_all(&self.dir)
            .with_context(|| format!("Create cache dir {}", self.dir.display()))?;
        let path = self.path_for(&norm);
        let tmp = self.dir.join(format!(
            ".tmp_ent_{}_{}",
            norm.replace(':', ""),
            uuid::Uuid::new_v4()
        ));
        let json = serde_json::to_vec_pretty(entry)?;
        fs::write(&tmp, json)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, &path)?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct SwrConfig {
    pub refresh_interval_secs: i64,
    pub clock_skew_secs: i64,
    pub key_slot: u8,
    pub request_timeout: Duration,
}

impl Default for SwrConfig {
    fn default() -> Self {
        Self {
            refresh_interval_secs: 86_400,
            clock_skew_secs: 300,
            key_slot: 0,
            request_timeout: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AttestProof {
    pub chip_mac: String,
    pub batch_id: Option<String>,
    pub key_slot: u8,
    pub mode: u8,
    pub status: u8,
    pub hmac_hex: String,
}

pub trait HardwareAttester: Send + Sync {
    fn attest(&self, key_slot: u8, nonce: &[u8; 32]) -> Result<AttestProof>;
}

#[derive(Debug, Clone)]
pub enum SwrOfflineStatus {
    Valid {
        claims: EntitlementClaims,
        needs_revalidate: bool,
    },
    Unavailable {
        reason: String,
    },
}

#[derive(Debug, Clone)]
pub enum SwrRevalidateOutcome {
    Fresh {
        claims: EntitlementClaims,
        token: String,
    },
    SkippedThrottled {
        claims: EntitlementClaims,
    },
    StaleFallback {
        claims: EntitlementClaims,
        error: String,
    },
}

pub struct SwrEntitlementClient {
    base_url: String,
    issuer_pubkey: VerifyingKey,
    cache: Arc<dyn TokenCacheStore>,
    config: SwrConfig,
    http: Client,
}

impl SwrEntitlementClient {
    pub fn new(
        base_url: impl Into<String>,
        issuer_pubkey: VerifyingKey,
        cache: Arc<dyn TokenCacheStore>,
        config: SwrConfig,
    ) -> Result<Self> {
        let http = Client::builder()
            .timeout(config.request_timeout)
            .build()
            .context("Build SWR HTTP client")?;
        Ok(Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            issuer_pubkey,
            cache,
            config,
            http,
        })
    }

    /// Instant 0ms offline gate check on adapter insertion using `entitlement-issuer.pub`.
    pub fn check_offline(&self, mac: &str, now_unix: i64) -> SwrOfflineStatus {
        let norm_mac = match normalize_mac(mac) {
            Ok(m) => m,
            Err(err) => {
                return SwrOfflineStatus::Unavailable {
                    reason: err.to_string(),
                };
            }
        };
        let cached = match self.cache.load(&norm_mac) {
            Ok(Some(c)) => c,
            Ok(None) => {
                return SwrOfflineStatus::Unavailable {
                    reason: "No cached entitlement token for adapter".to_string(),
                };
            }
            Err(err) => {
                return SwrOfflineStatus::Unavailable {
                    reason: format!("Failed to read entitlement cache: {err}"),
                };
            }
        };
        match verify_entitlement_token(
            &self.issuer_pubkey,
            &cached.token,
            Some(&norm_mac),
            now_unix,
            self.config.clock_skew_secs,
        ) {
            Ok(claims) => {
                let elapsed = now_unix.saturating_sub(cached.last_revalidated_at);
                let needs_revalidate = elapsed >= self.config.refresh_interval_secs;
                SwrOfflineStatus::Valid {
                    claims,
                    needs_revalidate,
                }
            }
            Err(err) => SwrOfflineStatus::Unavailable {
                reason: err.to_string(),
            },
        }
    }

    /// Background/manual Stale-While-Revalidate refresh against `builderclub.io`.
    /// When throttled (`!force` and within 24h), returns `SkippedThrottled`.
    /// When the backend is unreachable/transiently failing while a valid cached token exists,
    /// preserves the cache and returns `StaleFallback`.
    pub async fn revalidate(
        &self,
        attester: &dyn HardwareAttester,
        mac: &str,
        now_unix: i64,
        force: bool,
    ) -> Result<SwrRevalidateOutcome> {
        let norm_mac = normalize_mac(mac)?;
        let cached_valid = match self.check_offline(&norm_mac, now_unix) {
            SwrOfflineStatus::Valid {
                claims,
                needs_revalidate,
            } => {
                if !force && !needs_revalidate {
                    return Ok(SwrRevalidateOutcome::SkippedThrottled { claims });
                }
                Some(claims)
            }
            SwrOfflineStatus::Unavailable { .. } => None,
        };

        match self
            .fetch_and_store_fresh(attester, &norm_mac, now_unix)
            .await
        {
            Ok((claims, token)) => Ok(SwrRevalidateOutcome::Fresh { claims, token }),
            Err(err) => {
                if let Some(claims) = cached_valid {
                    Ok(SwrRevalidateOutcome::StaleFallback {
                        claims,
                        error: err.to_string(),
                    })
                } else {
                    Err(err)
                }
            }
        }
    }

    async fn fetch_and_store_fresh(
        &self,
        attester: &dyn HardwareAttester,
        norm_mac: &str,
        now_unix: i64,
    ) -> Result<(EntitlementClaims, String)> {
        let challenge_url = format!("{}/api/v1/attest/challenge", self.base_url);
        let challenge_resp = self
            .http
            .post(&challenge_url)
            .json(&ChallengeRequest {
                client_version: Some(env!("CARGO_PKG_VERSION").to_string()),
            })
            .send()
            .await
            .context("Request attestation challenge")?;
        if !challenge_resp.status().is_success() {
            bail!(
                "Challenge endpoint returned HTTP {}",
                challenge_resp.status()
            );
        }
        let challenge: ChallengeResponse = challenge_resp
            .json()
            .await
            .context("Decode ChallengeResponse")?;
        let nonce_vec = hex::decode(&challenge.nonce_hex).context("Decode challenge nonce_hex")?;
        let nonce: [u8; 32] = nonce_vec
            .try_into()
            .map_err(|_| anyhow::anyhow!("Challenge nonce must be 32 bytes"))?;

        let proof = attester.attest(self.config.key_slot, &nonce)?;
        let proof_mac = normalize_mac(&proof.chip_mac)?;
        if proof_mac != norm_mac {
            bail!("Hardware attester MAC mismatch: expected={norm_mac}, got={proof_mac}");
        }

        let verify_url = format!("{}/api/v1/attest/verify", self.base_url);
        let verify_resp = self
            .http
            .post(&verify_url)
            .json(&VerifyRequest {
                challenge_id: challenge.challenge_id,
                chip_mac: proof_mac,
                batch_id: proof.batch_id,
                key_slot: proof.key_slot,
                mode: proof.mode,
                status: proof.status,
                hmac_hex: proof.hmac_hex,
            })
            .send()
            .await
            .context("Submit hardware attestation verify request")?;
        if !verify_resp.status().is_success() {
            let status = verify_resp.status();
            let err_body = verify_resp.json::<ApiErrorBody>().await.ok();
            if let Some(body) = err_body {
                bail!(
                    "Attestation verify failed ({status}): [{}] {}",
                    body.code,
                    body.message
                );
            }
            bail!("Attestation verify failed with HTTP {status}");
        }
        let verified: VerifyResponse = verify_resp.json().await.context("Decode VerifyResponse")?;
        let claims = verify_entitlement_token(
            &self.issuer_pubkey,
            &verified.token,
            Some(norm_mac),
            now_unix,
            self.config.clock_skew_secs,
        )?;
        self.cache.save(
            norm_mac,
            &CachedEntitlement {
                token: verified.token.clone(),
                last_revalidated_at: now_unix,
            },
        )?;
        Ok((claims, verified.token))
    }
}
