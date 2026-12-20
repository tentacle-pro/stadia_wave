-- Keyless metadata & quota schema for StadiaWave builderclub.io attestation backend.
-- Compatible with SQLite / Cloudflare D1 (no hardware keys stored anywhere in DB).

CREATE TABLE IF NOT EXISTS batches (
    batch_id            TEXT PRIMARY KEY,
    factory_name        TEXT NOT NULL,
    sku                 TEXT NOT NULL,
    quota_limit         INTEGER NOT NULL CHECK (quota_limit > 0),
    frozen              INTEGER NOT NULL DEFAULT 0,
    default_entitlements_json TEXT NOT NULL,
    notes               TEXT NOT NULL DEFAULT '',
    created_at          INTEGER NOT NULL,
    updated_at          INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS devices (
    chip_mac            TEXT PRIMARY KEY,
    batch_id            TEXT NULL REFERENCES batches(batch_id),
    key_slot            INTEGER NOT NULL DEFAULT 0,
    sku                 TEXT NOT NULL,
    entitlements_json   TEXT NOT NULL,
    revoked             INTEGER NOT NULL DEFAULT 0,
    revoke_reason       TEXT NULL,
    first_activated_at  INTEGER NOT NULL,
    last_verified_at    INTEGER NOT NULL,
    verify_count        INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX IF NOT EXISTS idx_devices_batch_id ON devices(batch_id);

CREATE TABLE IF NOT EXISTS overproduction_alerts (
    alert_id            TEXT PRIMARY KEY,
    batch_id            TEXT NOT NULL,
    chip_mac            TEXT NOT NULL,
    reason              TEXT NOT NULL,
    observed_count      INTEGER NOT NULL,
    quota_limit         INTEGER NOT NULL,
    created_at          INTEGER NOT NULL
);
