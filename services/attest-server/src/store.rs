use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use wave_entitlement::{normalize_batch_id, normalize_mac};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchRecord {
    pub batch_id: String,
    pub factory_name: String,
    pub sku: String,
    pub quota_limit: u64,
    pub frozen: bool,
    pub default_entitlements: Vec<String>,
    #[serde(default)]
    pub notes: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchSummary {
    pub batch_id: String,
    pub factory_name: String,
    pub sku: String,
    pub quota_limit: u64,
    pub activated_count: u64,
    pub frozen: bool,
    pub default_entitlements: Vec<String>,
    pub notes: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceRecord {
    pub chip_mac: String,
    pub batch_id: Option<String>,
    pub key_slot: u8,
    pub sku: String,
    pub entitlements: Vec<String>,
    pub revoked: bool,
    #[serde(default)]
    pub revoke_reason: Option<String>,
    pub first_activated_at: i64,
    pub last_verified_at: i64,
    pub verify_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverproductionAlert {
    pub alert_id: String,
    pub batch_id: String,
    pub chip_mac: String,
    pub reason: String,
    pub observed_count: u64,
    pub quota_limit: u64,
    pub created_at: i64,
}

/// Strictly keyless ledger snapshot (zero `K_master`, `K_batch`, or `K_device` fields).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LedgerSnapshot {
    pub batches: BTreeMap<String, BatchRecord>,
    pub devices: BTreeMap<String, DeviceRecord>,
    pub alerts: Vec<OverproductionAlert>,
}

#[derive(Debug, Clone)]
pub struct NewBatchInput {
    pub batch_id: String,
    pub factory_name: String,
    pub sku: String,
    pub quota_limit: u64,
    pub default_entitlements: Vec<String>,
    pub notes: String,
}

#[derive(Debug, Clone)]
pub struct DeviceUpdateInput {
    pub sku: Option<String>,
    pub entitlements: Option<Vec<String>>,
    pub revoked: Option<bool>,
    pub revoke_reason: Option<Option<String>>,
}

#[derive(Debug, Clone)]
pub enum ActivationOutcome {
    Authorized(DeviceRecord),
    UnknownBatch {
        batch_id: String,
    },
    BatchMismatch {
        expected: Option<String>,
        got: Option<String>,
    },
    BatchFrozen {
        batch_id: String,
    },
    QuotaExceeded {
        batch_id: String,
        quota_limit: u64,
        observed_count: u64,
    },
    DeviceRevoked {
        reason: Option<String>,
    },
}

pub struct LedgerStore {
    inner: RwLock<LedgerSnapshot>,
    persist_path: Option<PathBuf>,
}

impl LedgerStore {
    pub fn open(persist_path: Option<PathBuf>) -> Result<Self> {
        let snapshot = if let Some(ref path) = persist_path
            && path.exists()
        {
            let raw = fs::read_to_string(path)
                .with_context(|| format!("Read ledger {}", path.display()))?;
            serde_json::from_str(&raw)
                .with_context(|| format!("Parse ledger JSON {}", path.display()))?
        } else {
            LedgerSnapshot::default()
        };
        Ok(Self {
            inner: RwLock::new(snapshot),
            persist_path,
        })
    }

    fn persist_locked(&self, snap: &LedgerSnapshot) -> Result<()> {
        let Some(ref path) = self.persist_path else {
            return Ok(());
        };
        write_json_atomic(path, snap)
    }

    pub fn register_batch(&self, input: NewBatchInput, now_unix: i64) -> Result<BatchSummary> {
        if input.quota_limit == 0 {
            bail!("quota_limit must be > 0");
        }
        let batch_id = normalize_batch_id(&input.batch_id)?;
        let mut ents = input.default_entitlements;
        ents.sort();
        ents.dedup();

        let mut guard = self.inner.write().unwrap();
        let created_at = guard
            .batches
            .get(&batch_id)
            .map(|b| b.created_at)
            .unwrap_or(now_unix);
        let frozen = guard
            .batches
            .get(&batch_id)
            .map(|b| b.frozen)
            .unwrap_or(false);

        let rec = BatchRecord {
            batch_id: batch_id.clone(),
            factory_name: input.factory_name,
            sku: input.sku,
            quota_limit: input.quota_limit,
            frozen,
            default_entitlements: ents,
            notes: input.notes,
            created_at,
            updated_at: now_unix,
        };
        guard.batches.insert(batch_id.clone(), rec.clone());
        let activated_count = count_batch_devices(&guard, &batch_id);
        self.persist_locked(&guard)?;
        Ok(batch_summary(&rec, activated_count))
    }

    pub fn set_batch_frozen(
        &self,
        batch_id: &str,
        frozen: bool,
        now_unix: i64,
    ) -> Result<BatchSummary> {
        let norm = normalize_batch_id(batch_id)?;
        let mut guard = self.inner.write().unwrap();
        let rec = guard
            .batches
            .get_mut(&norm)
            .ok_or_else(|| anyhow::anyhow!("Unknown batch_id {norm}"))?;
        rec.frozen = frozen;
        rec.updated_at = now_unix;
        let rec_clone = rec.clone();
        let activated_count = count_batch_devices(&guard, &norm);
        self.persist_locked(&guard)?;
        Ok(batch_summary(&rec_clone, activated_count))
    }

    pub fn get_batch(&self, batch_id: &str) -> Result<Option<BatchSummary>> {
        let norm = normalize_batch_id(batch_id)?;
        let guard = self.inner.read().unwrap();
        Ok(guard
            .batches
            .get(&norm)
            .map(|b| batch_summary(b, count_batch_devices(&guard, &norm))))
    }

    pub fn list_batches(&self) -> Vec<BatchSummary> {
        let guard = self.inner.read().unwrap();
        guard
            .batches
            .values()
            .map(|b| batch_summary(b, count_batch_devices(&guard, &b.batch_id)))
            .collect()
    }

    pub fn get_device(&self, mac: &str) -> Result<Option<DeviceRecord>> {
        let norm = normalize_mac(mac)?;
        let guard = self.inner.read().unwrap();
        Ok(guard.devices.get(&norm).cloned())
    }

    pub fn update_device(
        &self,
        mac: &str,
        update: DeviceUpdateInput,
        now_unix: i64,
    ) -> Result<DeviceRecord> {
        let norm = normalize_mac(mac)?;
        let mut guard = self.inner.write().unwrap();
        let dev = guard
            .devices
            .get_mut(&norm)
            .ok_or_else(|| anyhow::anyhow!("Unknown device MAC {norm}"))?;
        if let Some(sku) = update.sku {
            dev.sku = sku;
        }
        if let Some(mut ents) = update.entitlements {
            ents.sort();
            ents.dedup();
            dev.entitlements = ents;
        }
        if let Some(revoked) = update.revoked {
            dev.revoked = revoked;
        }
        if let Some(reason) = update.revoke_reason {
            dev.revoke_reason = reason;
        }
        dev.last_verified_at = now_unix;
        let out = dev.clone();
        self.persist_locked(&guard)?;
        Ok(out)
    }

    pub fn list_alerts(&self) -> Vec<OverproductionAlert> {
        self.inner.read().unwrap().alerts.clone()
    }

    /// Atomically enforce batch existence, freeze rules, quota ceiling, and revocation,
    /// then upsert the keyless device metadata record.
    pub fn authorize_and_record_activation(
        &self,
        chip_mac: &str,
        batch_id: Option<&str>,
        key_slot: u8,
        default_sku: &str,
        default_entitlements: &[String],
        now_unix: i64,
    ) -> Result<ActivationOutcome> {
        let norm_mac = normalize_mac(chip_mac)?;
        let norm_batch = match batch_id {
            Some(bid) if !bid.trim().is_empty() => Some(normalize_batch_id(bid)?),
            _ => None,
        };

        let mut guard = self.inner.write().unwrap();

        if let Some(existing) = guard.devices.get(&norm_mac).cloned() {
            if existing.revoked {
                return Ok(ActivationOutcome::DeviceRevoked {
                    reason: existing.revoke_reason,
                });
            }
            if existing.batch_id != norm_batch {
                return Ok(ActivationOutcome::BatchMismatch {
                    expected: existing.batch_id,
                    got: norm_batch,
                });
            }
            // Note (3.B.2): Previously activated legitimate devices remain eligible for
            // 90-day rolling SWR refreshes even if the batch is later frozen against new stock.
            let dev = guard.devices.get_mut(&norm_mac).unwrap();
            dev.key_slot = key_slot;
            dev.last_verified_at = now_unix;
            dev.verify_count = dev.verify_count.saturating_add(1);
            let out = dev.clone();
            self.persist_locked(&guard)?;
            return Ok(ActivationOutcome::Authorized(out));
        }

        // First-time activation for this chip_mac:
        let (sku, mut entitlements) = if let Some(ref bid) = norm_batch {
            let Some(batch) = guard.batches.get(bid).cloned() else {
                return Ok(ActivationOutcome::UnknownBatch {
                    batch_id: bid.clone(),
                });
            };
            let current_count = count_batch_devices(&guard, bid);
            if batch.frozen {
                guard.alerts.push(OverproductionAlert {
                    alert_id: Uuid::new_v4().to_string(),
                    batch_id: bid.clone(),
                    chip_mac: norm_mac,
                    reason: "batch_frozen_new_activation_blocked".to_string(),
                    observed_count: current_count,
                    quota_limit: batch.quota_limit,
                    created_at: now_unix,
                });
                self.persist_locked(&guard)?;
                return Ok(ActivationOutcome::BatchFrozen {
                    batch_id: bid.clone(),
                });
            }
            if current_count >= batch.quota_limit {
                guard.alerts.push(OverproductionAlert {
                    alert_id: Uuid::new_v4().to_string(),
                    batch_id: bid.clone(),
                    chip_mac: norm_mac,
                    reason: "batch_quota_exceeded".to_string(),
                    observed_count: current_count + 1,
                    quota_limit: batch.quota_limit,
                    created_at: now_unix,
                });
                self.persist_locked(&guard)?;
                return Ok(ActivationOutcome::QuotaExceeded {
                    batch_id: bid.clone(),
                    quota_limit: batch.quota_limit,
                    observed_count: current_count + 1,
                });
            }
            (batch.sku, batch.default_entitlements)
        } else {
            (default_sku.to_string(), default_entitlements.to_vec())
        };

        entitlements.sort();
        entitlements.dedup();
        let rec = DeviceRecord {
            chip_mac: norm_mac.clone(),
            batch_id: norm_batch,
            key_slot,
            sku,
            entitlements,
            revoked: false,
            revoke_reason: None,
            first_activated_at: now_unix,
            last_verified_at: now_unix,
            verify_count: 1,
        };
        guard.devices.insert(norm_mac, rec.clone());
        self.persist_locked(&guard)?;
        Ok(ActivationOutcome::Authorized(rec))
    }
}

fn count_batch_devices(snap: &LedgerSnapshot, batch_id: &str) -> u64 {
    snap.devices
        .values()
        .filter(|d| d.batch_id.as_deref() == Some(batch_id))
        .count() as u64
}

fn batch_summary(b: &BatchRecord, activated_count: u64) -> BatchSummary {
    BatchSummary {
        batch_id: b.batch_id.clone(),
        factory_name: b.factory_name.clone(),
        sku: b.sku.clone(),
        quota_limit: b.quota_limit,
        activated_count,
        frozen: b.frozen,
        default_entitlements: b.default_entitlements.clone(),
        notes: b.notes.clone(),
        created_at: b.created_at,
        updated_at: b.updated_at,
    }
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("Create parent dir {}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("tmp.{}", Uuid::new_v4()));
    let bytes = serde_json::to_vec_pretty(value)?;
    fs::write(&tmp, bytes).with_context(|| format!("Write {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("Rename to {}", path.display()))?;
    Ok(())
}
