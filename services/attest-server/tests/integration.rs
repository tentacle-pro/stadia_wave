use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use builderclub_attest_server::app::{AppState, build_router};
use builderclub_attest_server::config::{LEGACY_PROTO_001_MAC, LegacyWhitelistEntry, ServerConfig};
use builderclub_attest_server::store::LedgerStore;
use chrono::Utc;
use ed25519_dalek::{SigningKey, VerifyingKey};
use reqwest::Client;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use wave_entitlement::{
    ApiErrorBody, AttestProof, ChallengeRequest, ChallengeResponse, DEFAULT_ENTITLEMENT_TTL_SECS,
    FileTokenCache, HardwareAttester, PluginCatalogResponse, SwrConfig, SwrEntitlementClient,
    SwrOfflineStatus, SwrRevalidateOutcome, VerifyRequest, VerifyResponse, compute_device_hmac,
    derive_batch_key, derive_device_key_direct, derive_device_key_from_batch,
    verify_entitlement_token,
};

const TEST_ADMIN_TOKEN: &str = "test-admin-secret-token";

fn test_k_master() -> [u8; 32] {
    hex::decode("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")
        .unwrap()
        .try_into()
        .unwrap()
}

fn test_issuer_key() -> SigningKey {
    SigningKey::from_bytes(&[0x55u8; 32])
}

fn test_proto_001_key() -> [u8; 32] {
    [0x77u8; 32]
}

fn make_temp_dir(label: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("swav_attest_test_{label}_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn build_test_config(ledger_path: Option<PathBuf>) -> ServerConfig {
    let mut legacy_whitelist = HashMap::new();
    legacy_whitelist.insert(
        LEGACY_PROTO_001_MAC.to_string(),
        LegacyWhitelistEntry {
            mac: LEGACY_PROTO_001_MAC.to_string(),
            k_device: test_proto_001_key(),
            sku: "SW-ADAPTER-PROTO-001".to_string(),
            entitlements: vec!["obs-deck-pro".to_string()],
        },
    );
    let root_vk = SigningKey::from_bytes(&[0x11u8; 32]).verifying_key();
    let update_vk = SigningKey::from_bytes(&[0x22u8; 32]).verifying_key();
    ServerConfig {
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        k_master: test_k_master(),
        issuer_signing_key: test_issuer_key(),
        forbidden_pubkeys: vec![
            ("builderclub-root".to_string(), root_vk),
            ("update".to_string(), update_vk),
        ],
        legacy_whitelist,
        admin_token: Some(TEST_ADMIN_TOKEN.to_string()),
        ledger_path,
        challenge_ttl_secs: 120,
        token_ttl_secs: DEFAULT_ENTITLEMENT_TTL_SECS,
        refresh_after_secs: 86_400,
        default_direct_sku: "SW-ADAPTER-V2".to_string(),
        default_direct_entitlements: vec!["obs-deck-pro".to_string(), "presenter-pro".to_string()],
        plugins_dir: None,
        stripe_checkout_enabled: false,
        community_promo_active: true,
        promo_ttl_secs: 7 * 86_400,
        store_url: "https://builderclub.io/store".to_string(),
    }
}

async fn spawn_server(ledger_path: Option<PathBuf>) -> (String, JoinHandle<()>, VerifyingKey) {
    let cfg = build_test_config(ledger_path);
    let issuer_vk = cfg.issuer_signing_key.verifying_key();
    let ledger = LedgerStore::open(cfg.ledger_path.clone()).unwrap();
    let state = Arc::new(AppState::new(cfg, ledger).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, build_router(state)).await.unwrap();
    });
    (format!("http://{addr}"), handle, issuer_vk)
}

async fn register_batch(
    http: &Client,
    base_url: &str,
    batch_id: &str,
    quota_limit: u64,
    entitlements: &[&str],
) {
    let resp = http
        .post(format!("{base_url}/api/v1/admin/batches"))
        .bearer_auth(TEST_ADMIN_TOKEN)
        .json(&json!({
            "batch_id": batch_id,
            "factory_name": "Factory-Alpha",
            "sku": "SW-ADAPTER-V2",
            "quota_limit": quota_limit,
            "default_entitlements": entitlements,
            "notes": "integration test batch",
        }))
        .send()
        .await
        .unwrap();
    assert!(
        resp.status().is_success(),
        "register batch failed: {}",
        resp.status()
    );
}

async fn get_challenge(http: &Client, base_url: &str) -> (String, [u8; 32]) {
    let resp = http
        .post(format!("{base_url}/api/v1/attest/challenge"))
        .json(&ChallengeRequest::default())
        .send()
        .await
        .unwrap();
    assert!(resp.status().is_success());
    let body: ChallengeResponse = resp.json().await.unwrap();
    let nonce: [u8; 32] = hex::decode(&body.nonce_hex).unwrap().try_into().unwrap();
    (body.challenge_id, nonce)
}

struct MockEfuseDevice {
    chip_mac: String,
    batch_id: Option<String>,
    k_device: [u8; 32],
    key_slot: u8,
    mode: u8,
    status: u8,
}

impl HardwareAttester for MockEfuseDevice {
    fn attest(&self, key_slot: u8, nonce: &[u8; 32]) -> anyhow::Result<AttestProof> {
        let sig = compute_device_hmac(&self.k_device, nonce);
        Ok(AttestProof {
            chip_mac: self.chip_mac.clone(),
            batch_id: self.batch_id.clone(),
            key_slot,
            mode: self.mode,
            status: self.status,
            hmac_hex: hex::encode(sig),
        })
    }
}

async fn submit_verify(
    http: &Client,
    base_url: &str,
    challenge_id: &str,
    nonce: &[u8; 32],
    dev: &MockEfuseDevice,
) -> reqwest::Response {
    let hmac = compute_device_hmac(&dev.k_device, nonce);
    http.post(format!("{base_url}/api/v1/attest/verify"))
        .json(&VerifyRequest {
            challenge_id: challenge_id.to_string(),
            chip_mac: dev.chip_mac.clone(),
            batch_id: dev.batch_id.clone(),
            key_slot: dev.key_slot,
            mode: dev.mode,
            status: dev.status,
            hmac_hex: hex::encode(hmac),
        })
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn factory_two_tier_direct_and_legacy_001_attestation() {
    let tmp = make_temp_dir("two_tier");
    let ledger_path = tmp.join("ledger.json");
    let (base_url, handle, issuer_vk) = spawn_server(Some(ledger_path.clone())).await;
    let http = Client::new();

    register_batch(
        &http,
        &base_url,
        "FA2604",
        10,
        &["obs-deck-pro", "roadshow-pro"],
    )
    .await;

    // 1. Factory two-tier KDF device
    let k_batch = derive_batch_key(&test_k_master(), "FA2604").unwrap();
    let mac1 = "aa:bb:cc:11:22:33";
    let dev1 = MockEfuseDevice {
        chip_mac: mac1.to_string(),
        batch_id: Some("FA2604".to_string()),
        k_device: derive_device_key_from_batch(&k_batch, mac1).unwrap(),
        key_slot: 0,
        mode: 1,
        status: 0,
    };
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    let resp = submit_verify(&http, &base_url, &cid, &nonce, &dev1).await;
    assert_eq!(resp.status(), 200);
    let body: VerifyResponse = resp.json().await.unwrap();
    let now = Utc::now().timestamp();
    let claims = verify_entitlement_token(&issuer_vk, &body.token, Some(mac1), now, 60).unwrap();
    assert_eq!(claims.batch_id.as_deref(), Some("FA2604"));
    assert_eq!(claims.entitlements, vec!["obs-deck-pro", "roadshow-pro"]);
    assert_eq!(
        claims.expires_at - claims.issued_at,
        DEFAULT_ENTITLEMENT_TTL_SECS
    );

    // 2. Founder direct-burn device (no batch_id)
    let mac_direct = "aa:bb:cc:44:55:66";
    let dev_direct = MockEfuseDevice {
        chip_mac: mac_direct.to_string(),
        batch_id: None,
        k_device: derive_device_key_direct(&test_k_master(), mac_direct).unwrap(),
        key_slot: 0,
        mode: 1,
        status: 0,
    };
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    let resp = submit_verify(&http, &base_url, &cid, &nonce, &dev_direct).await;
    assert_eq!(resp.status(), 200);
    let direct_body: VerifyResponse = resp.json().await.unwrap();
    assert_eq!(direct_body.claims.batch_id, None);
    assert_eq!(
        direct_body.claims.entitlements,
        vec!["obs-deck-pro", "presenter-pro"]
    );

    // 3. Legacy #001 prototype fallback whitelist (84:c7:bb:57:c1:74)
    let dev_001 = MockEfuseDevice {
        chip_mac: LEGACY_PROTO_001_MAC.to_string(),
        batch_id: None,
        k_device: test_proto_001_key(),
        key_slot: 0,
        mode: 1,
        status: 0,
    };
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    let resp = submit_verify(&http, &base_url, &cid, &nonce, &dev_001).await;
    assert_eq!(resp.status(), 200);
    let body_001: VerifyResponse = resp.json().await.unwrap();
    assert_eq!(body_001.claims.sku, "SW-ADAPTER-PROTO-001");

    // 3b. Legacy #001 with wrong key rejected
    let dev_001_bad = MockEfuseDevice {
        chip_mac: LEGACY_PROTO_001_MAC.to_string(),
        batch_id: None,
        k_device: [0x99u8; 32],
        key_slot: 0,
        mode: 1,
        status: 0,
    };
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    let resp = submit_verify(&http, &base_url, &cid, &nonce, &dev_001_bad).await;
    assert_eq!(resp.status(), 403);

    // 10. Keyless ledger audit on disk: ZERO secrets stored!
    let ledger_raw = fs::read_to_string(&ledger_path).unwrap();
    let k_master_hex = hex::encode(test_k_master());
    let k_batch_hex = hex::encode(k_batch);
    let k_dev1_hex = hex::encode(dev1.k_device);
    let k_proto_hex = hex::encode(test_proto_001_key());
    assert!(!ledger_raw.contains(&k_master_hex));
    assert!(!ledger_raw.contains(&k_batch_hex));
    assert!(!ledger_raw.contains(&k_dev1_hex));
    assert!(!ledger_raw.contains(&k_proto_hex));
    assert!(!ledger_raw.contains("key_hex"));

    handle.abort();
    let _ = fs::remove_dir_all(tmp);
}

#[tokio::test]
async fn quota_cap_batch_freeze_revocation_and_negative_security_checks() {
    let (base_url, handle, _issuer_vk) = spawn_server(None).await;
    let http = Client::new();

    register_batch(&http, &base_url, "FA2605", 2, &["obs-deck-pro"]).await;
    let k_batch = derive_batch_key(&test_k_master(), "FA2605").unwrap();

    let make_dev = |mac: &str| MockEfuseDevice {
        chip_mac: mac.to_string(),
        batch_id: Some("FA2605".to_string()),
        k_device: derive_device_key_from_batch(&k_batch, mac).unwrap(),
        key_slot: 0,
        mode: 1,
        status: 0,
    };

    let dev1 = make_dev("10:00:00:00:00:01");
    let dev2 = make_dev("10:00:00:00:00:02");
    let dev3_over_quota = make_dev("10:00:00:00:00:03");

    // Activate dev1 & dev2 (quota = 2)
    for dev in [&dev1, &dev2] {
        let (cid, nonce) = get_challenge(&http, &base_url).await;
        let resp = submit_verify(&http, &base_url, &cid, &nonce, dev).await;
        assert_eq!(resp.status(), 200);
    }

    // Re-attesting dev1 must succeed without consuming extra quota
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    let resp = submit_verify(&http, &base_url, &cid, &nonce, &dev1).await;
    assert_eq!(resp.status(), 200);

    // dev3 exceeds quota=2 -> 403 batch_quota_exceeded + alert
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    let resp = submit_verify(&http, &base_url, &cid, &nonce, &dev3_over_quota).await;
    assert_eq!(resp.status(), 403);
    let err: ApiErrorBody = resp.json().await.unwrap();
    assert_eq!(err.code, "batch_quota_exceeded");

    // Freeze batch FA2605 (even with new batch FA2606 to isolate freeze from quota)
    register_batch(&http, &base_url, "FA2606", 100, &["obs-deck-pro"]).await;
    let k_batch_6 = derive_batch_key(&test_k_master(), "FA2606").unwrap();
    let dev6_legit = MockEfuseDevice {
        chip_mac: "20:00:00:00:00:01".to_string(),
        batch_id: Some("FA2606".to_string()),
        k_device: derive_device_key_from_batch(&k_batch_6, "20:00:00:00:00:01").unwrap(),
        key_slot: 0,
        mode: 1,
        status: 0,
    };
    let dev6_black = MockEfuseDevice {
        chip_mac: "20:00:00:00:00:02".to_string(),
        batch_id: Some("FA2606".to_string()),
        k_device: derive_device_key_from_batch(&k_batch_6, "20:00:00:00:00:02").unwrap(),
        key_slot: 0,
        mode: 1,
        status: 0,
    };

    // Activate legit device before freeze
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    assert_eq!(
        submit_verify(&http, &base_url, &cid, &nonce, &dev6_legit)
            .await
            .status(),
        200
    );

    // Freeze FA2606
    let freeze_resp = http
        .post(format!("{base_url}/api/v1/admin/batches/FA2606/freeze"))
        .bearer_auth(TEST_ADMIN_TOKEN)
        .json(&json!({ "frozen": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(freeze_resp.status(), 200);

    // Legit pre-activated user still gets rolling 90-day SWR refreshes!
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    assert_eq!(
        submit_verify(&http, &base_url, &cid, &nonce, &dev6_legit)
            .await
            .status(),
        200
    );

    // Unactivated black-market stock from frozen batch is blocked!
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    let resp = submit_verify(&http, &base_url, &cid, &nonce, &dev6_black).await;
    assert_eq!(resp.status(), 403);
    let err: ApiErrorBody = resp.json().await.unwrap();
    assert_eq!(err.code, "batch_frozen");

    // Check overproduction / freeze alerts recorded
    let alerts: Vec<Value> = http
        .get(format!("{base_url}/api/v1/admin/alerts"))
        .bearer_auth(TEST_ADMIN_TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(alerts.len(), 2);

    // Individual device revocation
    let revoke_resp = http
        .patch(format!("{base_url}/api/v1/admin/devices/20:00:00:00:00:01"))
        .bearer_auth(TEST_ADMIN_TOKEN)
        .json(&json!({ "revoked": true, "revoke_reason": "chargeback" }))
        .send()
        .await
        .unwrap();
    assert_eq!(revoke_resp.status(), 200);
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    let resp = submit_verify(&http, &base_url, &cid, &nonce, &dev6_legit).await;
    assert_eq!(resp.status(), 403);
    let err: ApiErrorBody = resp.json().await.unwrap();
    assert_eq!(err.code, "device_revoked");

    // Replay attack: reuse same challenge_id
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    assert_eq!(
        submit_verify(&http, &base_url, &cid, &nonce, &dev2)
            .await
            .status(),
        200
    );
    let replay = submit_verify(&http, &base_url, &cid, &nonce, &dev2).await;
    assert_eq!(replay.status(), 401);

    // Reject non-eFuse mode (mock mode=2) and error status=1
    let mut dev_mock = make_dev("10:00:00:00:00:01");
    dev_mock.mode = 2;
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    assert_eq!(
        submit_verify(&http, &base_url, &cid, &nonce, &dev_mock)
            .await
            .status(),
        403
    );

    // Reject unregistered batch_id
    let dev_unknown_batch = MockEfuseDevice {
        chip_mac: "30:00:00:00:00:01".to_string(),
        batch_id: Some("NOPE99".to_string()),
        k_device: derive_device_key_from_batch(
            &derive_batch_key(&test_k_master(), "NOPE99").unwrap(),
            "30:00:00:00:00:01",
        )
        .unwrap(),
        key_slot: 0,
        mode: 1,
        status: 0,
    };
    let (cid, nonce) = get_challenge(&http, &base_url).await;
    let resp = submit_verify(&http, &base_url, &cid, &nonce, &dev_unknown_batch).await;
    assert_eq!(resp.status(), 403);
    let err: ApiErrorBody = resp.json().await.unwrap();
    assert_eq!(err.code, "unknown_batch");

    handle.abort();
}

#[test]
fn key_isolation_rejects_root_or_update_key_reuse() {
    let mut cfg = build_test_config(None);
    assert!(cfg.validate_key_isolation().is_ok());

    // Colliding with builderclub-root.pub must fail hard
    let root_sk = SigningKey::from_bytes(&[0x11u8; 32]);
    cfg.issuer_signing_key = root_sk;
    assert!(cfg.validate_key_isolation().is_err());

    // Colliding with update.pub must fail hard
    let update_sk = SigningKey::from_bytes(&[0x22u8; 32]);
    cfg.issuer_signing_key = update_sk;
    assert!(cfg.validate_key_isolation().is_err());
}

#[tokio::test]
async fn client_swr_offline_cache_stale_fallback_and_hot_entitlement_refresh() {
    let tmp = make_temp_dir("swr");
    let cache = Arc::new(FileTokenCache::new(tmp.join("cache")));
    let (base_url, handle, issuer_vk) = spawn_server(None).await;
    let http = Client::new();

    register_batch(&http, &base_url, "FA2607", 50, &["obs-deck-pro"]).await;
    let k_batch = derive_batch_key(&test_k_master(), "FA2607").unwrap();
    let mac = "40:11:22:33:44:55";
    let attester = MockEfuseDevice {
        chip_mac: mac.to_string(),
        batch_id: Some("FA2607".to_string()),
        k_device: derive_device_key_from_batch(&k_batch, mac).unwrap(),
        key_slot: 0,
        mode: 1,
        status: 0,
    };

    let client = SwrEntitlementClient::new(
        &base_url,
        issuer_vk,
        cache.clone(),
        SwrConfig {
            refresh_interval_secs: 86_400,
            clock_skew_secs: 300,
            key_slot: 0,
            request_timeout: Duration::from_secs(2),
        },
    )
    .unwrap();

    let t0 = Utc::now().timestamp();
    // 1. Cold start offline check -> unavailable
    assert!(matches!(
        client.check_offline(mac, t0),
        SwrOfflineStatus::Unavailable { .. }
    ));

    // 2. Initial activation -> Fresh token persisted
    let outcome = client.revalidate(&attester, mac, t0, false).await.unwrap();
    let first_claims = match outcome {
        SwrRevalidateOutcome::Fresh { claims, .. } => claims,
        other => panic!("Expected Fresh, got {other:?}"),
    };
    assert_eq!(first_claims.entitlements, vec!["obs-deck-pro"]);

    // 3. 0ms offline gate check passes with no network call
    match client.check_offline(mac, t0 + 120) {
        SwrOfflineStatus::Valid {
            claims,
            needs_revalidate,
        } => {
            assert_eq!(claims.entitlements, vec!["obs-deck-pro"]);
            assert!(!needs_revalidate);
        }
        other => panic!("Expected Valid offline status, got {other:?}"),
    }

    // 4. Within 24h without force -> SkippedThrottled
    assert!(matches!(
        client
            .revalidate(&attester, mac, t0 + 3600, false)
            .await
            .unwrap(),
        SwrRevalidateOutcome::SkippedThrottled { .. }
    ));

    // 5. Admin grants a new plugin ("roadshow-pro") to this device
    let patch_resp = http
        .patch(format!("{base_url}/api/v1/admin/devices/{mac}"))
        .bearer_auth(TEST_ADMIN_TOKEN)
        .json(&json!({ "entitlements": ["obs-deck-pro", "roadshow-pro"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(patch_resp.status(), 200);

    // 6. After 24h (or manual force refresh) -> silently hot-unlocks roadshow-pro
    let t1 = t0 + 86_500;
    let outcome2 = client.revalidate(&attester, mac, t1, false).await.unwrap();
    match outcome2 {
        SwrRevalidateOutcome::Fresh { claims, .. } => {
            assert_eq!(claims.entitlements, vec!["obs-deck-pro", "roadshow-pro"]);
            assert!(claims.expires_at >= first_claims.expires_at);
        }
        other => panic!("Expected Fresh after 24h, got {other:?}"),
    }

    // 7. Stop server -> manual/forced revalidate gracefully falls back to stale-while-valid cache
    handle.abort();
    let _ = tokio::time::sleep(Duration::from_millis(50)).await;
    let outcome3 = client
        .revalidate(&attester, mac, t1 + 10, true)
        .await
        .unwrap();
    match outcome3 {
        SwrRevalidateOutcome::StaleFallback { claims, .. } => {
            assert_eq!(claims.entitlements, vec!["obs-deck-pro", "roadshow-pro"]);
        }
        other => panic!("Expected StaleFallback when offline, got {other:?}"),
    }

    let _ = fs::remove_dir_all(tmp);
}

#[tokio::test]
async fn commercial_plugin_distribution_gates_promo_stripe_and_official_hardware() {
    use sha2::{Digest, Sha256};

    let tmp = make_temp_dir("plugins_dist");
    let plugins_dir = tmp.join("plugins");
    fs::create_dir_all(&plugins_dir).unwrap();
    let sample_pkg = b"SIGNED_NSHPKG_TEST_BYTES_V1_3_0_BUILD_7".to_vec();
    let sample_sha = hex::encode(Sha256::digest(&sample_pkg));
    fs::write(plugins_dir.join("presenter-pro-7.nshpkg"), &sample_pkg).unwrap();

    // 1. Promo mode (stripe disabled): catalog grants community_promo token and allows download
    let mut promo_cfg = build_test_config(None);
    promo_cfg.plugins_dir = Some(plugins_dir.clone());
    promo_cfg.stripe_checkout_enabled = false;
    promo_cfg.community_promo_active = true;
    let issuer_vk = promo_cfg.issuer_signing_key.verifying_key();
    let promo_state = Arc::new(AppState::new(promo_cfg, LedgerStore::open(None).unwrap()).unwrap());
    let promo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let promo_url = format!("http://{}", promo_listener.local_addr().unwrap());
    let promo_handle = tokio::spawn(async move {
        axum::serve(promo_listener, build_router(promo_state))
            .await
            .unwrap();
    });

    let http = Client::new();
    let cat: PluginCatalogResponse = http
        .get(format!("{promo_url}/api/v1/plugins/catalog"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!cat.stripe_checkout_enabled);
    assert!(cat.community_promo_active);
    let promo_token = cat.promo_token.expect("signed promo token");
    let promo_claims =
        verify_entitlement_token(&issuer_vk, &promo_token, None, Utc::now().timestamp(), 60)
            .expect("promo token verifies");
    assert_eq!(promo_claims.sku, "SW-COMMUNITY-PROMO");
    let item = cat
        .plugins
        .iter()
        .find(|p| p.slug == "presenter-pro")
        .unwrap();
    assert_eq!(item.access, "community_promo");
    assert_eq!(item.build, 7);
    assert_eq!(item.sha256, sample_sha);
    let dl_path = item.download_url.clone().expect("download URL in promo");

    let dl_resp = http
        .get(format!("{promo_url}{dl_path}"))
        .bearer_auth(&promo_token)
        .send()
        .await
        .unwrap();
    assert_eq!(dl_resp.status(), 200);
    assert_eq!(
        dl_resp
            .headers()
            .get("x-package-sha256")
            .unwrap()
            .to_str()
            .unwrap(),
        sample_sha
    );
    assert_eq!(
        dl_resp.bytes().await.unwrap().as_ref(),
        sample_pkg.as_slice()
    );
    promo_handle.abort();

    // 2. Stripe mode (promo disabled): anonymous client gets locked catalog & HTTP 403 on download
    let mut stripe_cfg = build_test_config(None);
    stripe_cfg.plugins_dir = Some(plugins_dir);
    stripe_cfg.stripe_checkout_enabled = true;
    stripe_cfg.community_promo_active = false;
    let stripe_state =
        Arc::new(AppState::new(stripe_cfg, LedgerStore::open(None).unwrap()).unwrap());
    let stripe_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stripe_url = format!("http://{}", stripe_listener.local_addr().unwrap());
    let stripe_handle = tokio::spawn(async move {
        axum::serve(stripe_listener, build_router(stripe_state))
            .await
            .unwrap();
    });

    let locked_cat: PluginCatalogResponse = http
        .get(format!("{stripe_url}/api/v1/plugins/catalog"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(locked_cat.stripe_checkout_enabled);
    assert!(locked_cat.promo_token.is_none());
    let locked_item = locked_cat
        .plugins
        .iter()
        .find(|p| p.slug == "presenter-pro")
        .unwrap();
    assert_eq!(locked_item.access, "locked");
    assert!(locked_item.download_url.is_none());
    assert_eq!(locked_item.store_url, "https://builderclub.io/store");

    let denied = http
        .get(format!(
            "{stripe_url}/api/v1/plugins/presenter-pro/download"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 403);
    let err_body: ApiErrorBody = denied.json().await.unwrap();
    assert_eq!(err_body.code, "entitlement_required");

    // 3. Stripe mode + Official Hardware token from /api/v1/attest/verify -> unlocked & downloadable
    let mac = "aa:bb:cc:dd:ee:07";
    let k_dev = derive_device_key_direct(&test_k_master(), mac).unwrap();
    let ch: ChallengeResponse = http
        .post(format!("{stripe_url}/api/v1/attest/challenge"))
        .json(&ChallengeRequest::default())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let nonce: [u8; 32] = hex::decode(&ch.nonce_hex).unwrap().try_into().unwrap();
    let hmac = compute_device_hmac(&k_dev, &nonce);
    let verified: VerifyResponse = http
        .post(format!("{stripe_url}/api/v1/attest/verify"))
        .json(&VerifyRequest {
            challenge_id: ch.challenge_id,
            chip_mac: mac.to_string(),
            batch_id: None,
            key_slot: 0,
            mode: 1,
            status: 0,
            hmac_hex: hex::encode(hmac),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let hw_cat: PluginCatalogResponse = http
        .get(format!("{stripe_url}/api/v1/plugins/catalog"))
        .bearer_auth(&verified.token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let hw_item = hw_cat
        .plugins
        .iter()
        .find(|p| p.slug == "presenter-pro")
        .unwrap();
    assert_eq!(hw_item.access, "official_hardware");
    assert!(hw_item.download_url.is_some());

    let hw_dl = http
        .get(format!(
            "{stripe_url}/api/v1/plugins/presenter-pro/download"
        ))
        .bearer_auth(&verified.token)
        .send()
        .await
        .unwrap();
    assert_eq!(hw_dl.status(), 200);
    assert_eq!(hw_dl.bytes().await.unwrap().as_ref(), sample_pkg.as_slice());

    stripe_handle.abort();
    let _ = fs::remove_dir_all(tmp);
}
