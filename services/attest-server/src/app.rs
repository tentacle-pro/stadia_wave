use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use uuid::Uuid;
use wave_entitlement::{
    ApiErrorBody, ChallengeRequest, ChallengeResponse, EntitlementClaims, IssuerPublicKeyResponse,
    PluginCatalogItem, PluginCatalogResponse, TOKEN_VERSION, VerifyRequest, VerifyResponse,
    derive_device_key, encode_key_base64, normalize_batch_id, normalize_mac,
    sign_entitlement_token, verify_device_hmac, verify_entitlement_token, verifying_key_id,
};

use crate::challenge::ChallengeStore;
use crate::config::ServerConfig;
use crate::store::{
    ActivationOutcome, BatchSummary, DeviceRecord, DeviceUpdateInput, LedgerStore, NewBatchInput,
    OverproductionAlert,
};

const HW_ATTEST_STATUS_OK: u8 = 0;
const HW_ATTEST_MODE_EFUSE_HW: u8 = 1;

pub struct AppState {
    pub config: ServerConfig,
    pub challenges: ChallengeStore,
    pub ledger: LedgerStore,
}

impl AppState {
    pub fn new(config: ServerConfig, ledger: LedgerStore) -> anyhow::Result<Self> {
        config.validate_key_isolation()?;
        Ok(Self {
            config,
            challenges: ChallengeStore::new(),
            ledger,
        })
    }
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/v1/issuer/public-key", get(get_issuer_public_key))
        .route("/api/v1/attest/challenge", post(post_challenge))
        .route("/api/v1/attest/verify", post(post_verify))
        .route("/api/v1/plugins/catalog", get(get_plugins_catalog))
        .route(
            "/api/v1/plugins/{slug}/download",
            get(download_plugin_bundle),
        )
        .route(
            "/api/v1/admin/batches",
            post(admin_register_batch).get(admin_list_batches),
        )
        .route("/api/v1/admin/batches/{batch_id}", get(admin_get_batch))
        .route(
            "/api/v1/admin/batches/{batch_id}/freeze",
            post(admin_freeze_batch),
        )
        .route("/api/v1/admin/devices/{mac}", get(admin_get_device))
        .route("/api/v1/admin/devices/{mac}", patch(admin_patch_device))
        .route("/api/v1/admin/alerts", get(admin_list_alerts))
        .layer(TraceLayer::new_for_http())
        .layer(CorsLayer::permissive())
        .with_state(state)
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ApiErrorBody {
                code: self.code.to_string(),
                message: self.message,
            }),
        )
            .into_response()
    }
}

#[derive(Serialize)]
struct HealthzResponse {
    status: &'static str,
    issuer_key_id: String,
}

async fn healthz(State(state): State<Arc<AppState>>) -> Json<HealthzResponse> {
    let vk = state.config.issuer_signing_key.verifying_key();
    Json(HealthzResponse {
        status: "ok",
        issuer_key_id: verifying_key_id(&vk),
    })
}

async fn get_issuer_public_key(
    State(state): State<Arc<AppState>>,
) -> Json<IssuerPublicKeyResponse> {
    let vk = state.config.issuer_signing_key.verifying_key();
    Json(IssuerPublicKeyResponse {
        issuer_key_id: verifying_key_id(&vk),
        public_key_base64: encode_key_base64(vk.as_bytes()),
        algorithm: "Ed25519".to_string(),
    })
}

async fn post_challenge(
    State(state): State<Arc<AppState>>,
    body: Option<Json<ChallengeRequest>>,
) -> Result<Json<ChallengeResponse>, ApiError> {
    let _ = body;
    let now_unix = Utc::now().timestamp();
    let (challenge_id, nonce, expires_at) = state
        .challenges
        .issue(now_unix, state.config.challenge_ttl_secs)
        .map_err(|e| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "challenge_error",
                e.to_string(),
            )
        })?;

    Ok(Json(ChallengeResponse {
        challenge_id,
        nonce_hex: hex::encode(nonce),
        expires_at,
        ttl_secs: state.config.challenge_ttl_secs,
    }))
}

async fn post_verify(
    State(state): State<Arc<AppState>>,
    Json(req): Json<VerifyRequest>,
) -> Result<Json<VerifyResponse>, ApiError> {
    if req.status != HW_ATTEST_STATUS_OK || req.mode != HW_ATTEST_MODE_EFUSE_HW {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "not_physical_efuse_hardware",
            format!(
                "Physical eFuse HMAC_UP required (status={}, mode={})",
                req.status, req.mode
            ),
        ));
    }
    if req.key_slot > 5 {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            format!("key_slot {} out of range 0..=5", req.key_slot),
        ));
    }

    let chip_mac = normalize_mac(&req.chip_mac)
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, "invalid_request", e.to_string()))?;

    let batch_id = match req.batch_id.as_deref().map(str::trim) {
        Some(raw) if !raw.is_empty() => Some(normalize_batch_id(raw).map_err(|e| {
            ApiError::new(StatusCode::BAD_REQUEST, "invalid_request", e.to_string())
        })?),
        _ => None,
    };

    let hmac_bytes = hex::decode(req.hmac_hex.trim()).map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Invalid hmac_hex",
        )
    })?;
    let device_hmac: [u8; 32] = hmac_bytes.try_into().map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "hmac_hex must be 32 bytes",
        )
    })?;

    let now_unix = Utc::now().timestamp();
    let nonce = state
        .challenges
        .consume(&req.challenge_id, now_unix)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_or_expired_challenge",
                "Challenge ID is invalid, expired, or already used",
            )
        })?;

    // Resolve expected K_device:
    // 1. Legacy #001 prototype whitelist (84:c7:bb:57:c1:74 when batch_id is empty)
    // 2. Real-time two-tier KDF (K_master -> K_batch -> K_device) or founder direct KDF
    let legacy_entry = if batch_id.is_none() {
        state.config.legacy_whitelist.get(&chip_mac)
    } else {
        None
    };

    let expected_k_device = if let Some(legacy) = legacy_entry {
        legacy.k_device
    } else {
        derive_device_key(&state.config.k_master, batch_id.as_deref(), &chip_mac).map_err(|e| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "kdf_error",
                e.to_string(),
            )
        })?
    };

    if !verify_device_hmac(&expected_k_device, &nonce, &device_hmac) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "invalid_hardware_signature",
            format!("Hardware eFuse HMAC mismatch for chip_mac={chip_mac}"),
        ));
    }

    let (default_sku, default_entitlements) = if let Some(legacy) = legacy_entry {
        (legacy.sku.as_str(), legacy.entitlements.as_slice())
    } else {
        (
            state.config.default_direct_sku.as_str(),
            state.config.default_direct_entitlements.as_slice(),
        )
    };

    let outcome = state
        .ledger
        .authorize_and_record_activation(
            &chip_mac,
            batch_id.as_deref(),
            req.key_slot,
            default_sku,
            default_entitlements,
            now_unix,
        )
        .map_err(|e| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "ledger_error",
                e.to_string(),
            )
        })?;

    let device = match outcome {
        ActivationOutcome::Authorized(dev) => dev,
        ActivationOutcome::UnknownBatch { batch_id } => {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "unknown_batch",
                format!("Unregistered factory batch_id '{batch_id}'"),
            ));
        }
        ActivationOutcome::BatchMismatch { expected, got } => {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "batch_mismatch",
                format!("Adapter batch_id mismatch: expected={expected:?}, got={got:?}"),
            ));
        }
        ActivationOutcome::BatchFrozen { batch_id } => {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "batch_frozen",
                format!("Batch '{batch_id}' is frozen for new device activations"),
            ));
        }
        ActivationOutcome::QuotaExceeded {
            batch_id,
            quota_limit,
            observed_count,
        } => {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "batch_quota_exceeded",
                format!(
                    "Batch '{batch_id}' quota exceeded ({observed_count}/{quota_limit}); overproduction alert logged"
                ),
            ));
        }
        ActivationOutcome::DeviceRevoked { reason } => {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "device_revoked",
                reason.unwrap_or_else(|| "Device has been revoked".to_string()),
            ));
        }
    };

    let issuer_vk = state.config.issuer_signing_key.verifying_key();
    let issuer_key_id = verifying_key_id(&issuer_vk);
    let claims = EntitlementClaims {
        version: TOKEN_VERSION,
        token_id: Uuid::new_v4().to_string(),
        mac: device.chip_mac,
        batch_id: device.batch_id,
        sku: device.sku,
        entitlements: device.entitlements,
        issued_at: now_unix,
        expires_at: now_unix + state.config.token_ttl_secs,
        issuer_key_id: issuer_key_id.clone(),
    };
    let token =
        sign_entitlement_token(&state.config.issuer_signing_key, claims.clone()).map_err(|e| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "token_sign_error",
                e.to_string(),
            )
        })?;

    Ok(Json(VerifyResponse {
        token,
        claims,
        issuer_key_id,
        refresh_after_secs: state.config.refresh_after_secs,
    }))
}

fn require_admin(state: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    let Some(ref expected) = state.config.admin_token else {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "admin_disabled",
            "Admin endpoints are disabled (SWAV_ADMIN_TOKEN not configured)",
        ));
    };
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let Some(token) = auth.strip_prefix("Bearer ") else {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Missing Bearer admin token",
        ));
    };
    if token.as_bytes().ct_eq(expected.as_bytes()).unwrap_u8() != 1 {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Invalid admin token",
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
struct RegisterBatchRequest {
    batch_id: String,
    factory_name: String,
    sku: String,
    quota_limit: u64,
    default_entitlements: Vec<String>,
    #[serde(default)]
    notes: String,
}

async fn admin_register_batch(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<RegisterBatchRequest>,
) -> Result<Json<BatchSummary>, ApiError> {
    require_admin(&state, &headers)?;
    let now_unix = Utc::now().timestamp();
    let summary = state
        .ledger
        .register_batch(
            NewBatchInput {
                batch_id: req.batch_id,
                factory_name: req.factory_name,
                sku: req.sku,
                quota_limit: req.quota_limit,
                default_entitlements: req.default_entitlements,
                notes: req.notes,
            },
            now_unix,
        )
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, "invalid_request", e.to_string()))?;
    Ok(Json(summary))
}

async fn admin_list_batches(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Vec<BatchSummary>>, ApiError> {
    require_admin(&state, &headers)?;
    Ok(Json(state.ledger.list_batches()))
}

async fn admin_get_batch(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(batch_id): AxumPath<String>,
) -> Result<Json<BatchSummary>, ApiError> {
    require_admin(&state, &headers)?;
    let summary = state
        .ledger
        .get_batch(&batch_id)
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, "invalid_request", e.to_string()))?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "not_found", "Batch not found"))?;
    Ok(Json(summary))
}

#[derive(Deserialize)]
struct FreezeBatchRequest {
    frozen: bool,
}

async fn admin_freeze_batch(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(batch_id): AxumPath<String>,
    Json(req): Json<FreezeBatchRequest>,
) -> Result<Json<BatchSummary>, ApiError> {
    require_admin(&state, &headers)?;
    let now_unix = Utc::now().timestamp();
    let summary = state
        .ledger
        .set_batch_frozen(&batch_id, req.frozen, now_unix)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, "not_found", e.to_string()))?;
    Ok(Json(summary))
}

async fn admin_get_device(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(mac): AxumPath<String>,
) -> Result<Json<DeviceRecord>, ApiError> {
    require_admin(&state, &headers)?;
    let dev = state
        .ledger
        .get_device(&mac)
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, "invalid_request", e.to_string()))?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "not_found", "Device not found"))?;
    Ok(Json(dev))
}

#[derive(Deserialize)]
struct PatchDeviceRequest {
    sku: Option<String>,
    entitlements: Option<Vec<String>>,
    revoked: Option<bool>,
    revoke_reason: Option<Option<String>>,
}

async fn admin_patch_device(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(mac): AxumPath<String>,
    Json(req): Json<PatchDeviceRequest>,
) -> Result<Json<DeviceRecord>, ApiError> {
    require_admin(&state, &headers)?;
    let now_unix = Utc::now().timestamp();
    let dev = state
        .ledger
        .update_device(
            &mac,
            DeviceUpdateInput {
                sku: req.sku,
                entitlements: req.entitlements,
                revoked: req.revoked,
                revoke_reason: req.revoke_reason,
            },
            now_unix,
        )
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, "not_found", e.to_string()))?;
    Ok(Json(dev))
}

async fn admin_list_alerts(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Vec<OverproductionAlert>>, ApiError> {
    require_admin(&state, &headers)?;
    Ok(Json(state.ledger.list_alerts()))
}

struct PluginBundleMeta {
    slug: String,
    app_id: String,
    name: String,
    version: String,
    build: u64,
    sha256: String,
    size_bytes: u64,
    path: PathBuf,
}

fn known_plugin_meta(slug: &str) -> (&'static str, &'static str, &'static str) {
    match slug {
        "presenter-pro" => (
            "io.builderclub.stadiawave.presenter-pro",
            "Presenter Pro",
            "1.3.0",
        ),
        "obs-deck-pro" => (
            "io.builderclub.stadiawave.obs-deck-pro",
            "OBS Deck Pro",
            "1.0.0",
        ),
        _ => (
            "io.builderclub.stadiawave.unknown",
            "Commercial Plugin",
            "1.0.0",
        ),
    }
}

fn parse_bundle_filename(stem: &str) -> Option<(String, u64)> {
    if let Some((slug, build_str)) = stem.rsplit_once('-')
        && !slug.is_empty()
        && let Ok(build) = build_str.parse::<u64>()
    {
        return Some((slug.to_string(), build));
    }
    if !stem.is_empty() {
        return Some((stem.to_string(), 1));
    }
    None
}

fn scan_plugins_dir(dir: &Path) -> Vec<PluginBundleMeta> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut best: BTreeMap<String, PluginBundleMeta> = BTreeMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("nshpkg") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some((slug, build)) = parse_bundle_filename(stem) else {
            continue;
        };
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let sha256 = hex::encode(Sha256::digest(&bytes));
        let size_bytes = bytes.len() as u64;
        let (app_id, name, version) = known_plugin_meta(&slug);
        let replace = best
            .get(&slug)
            .map(|cur| build >= cur.build)
            .unwrap_or(true);
        if replace {
            best.insert(
                slug.clone(),
                PluginBundleMeta {
                    slug,
                    app_id: app_id.to_string(),
                    name: name.to_string(),
                    version: version.to_string(),
                    build,
                    sha256,
                    size_bytes,
                    path,
                },
            );
        }
    }
    best.into_values().collect()
}

fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    raw.strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn claims_cover_slug(claims: &EntitlementClaims, slug: &str) -> bool {
    claims.entitlements.iter().any(|item| {
        item == "*"
            || item.eq_ignore_ascii_case(slug)
            || (slug == "presenter-pro" && item.eq_ignore_ascii_case("roadshow-pro"))
    })
}

fn authorize_plugin_access(
    state: &AppState,
    headers: &HeaderMap,
    slug: &str,
    now_unix: i64,
) -> &'static str {
    let vk = state.config.issuer_signing_key.verifying_key();
    if let Some(token) = extract_bearer_token(headers)
        && let Ok(claims) = verify_entitlement_token(&vk, token, None, now_unix, 300)
        && claims_cover_slug(&claims, slug)
    {
        if claims.sku.starts_with("SW-ADAPTER") {
            return "official_hardware";
        }
        if claims.sku == "SW-COMMUNITY-PROMO" {
            return "community_promo";
        }
        return "paid_license";
    }
    if !state.config.stripe_checkout_enabled && state.config.community_promo_active {
        return "community_promo";
    }
    "locked"
}

async fn get_plugins_catalog(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<PluginCatalogResponse>, ApiError> {
    let now_unix = Utc::now().timestamp();
    let bundles = state
        .config
        .plugins_dir
        .as_deref()
        .map(scan_plugins_dir)
        .unwrap_or_default();

    let promo_allowed =
        !state.config.stripe_checkout_enabled && state.config.community_promo_active;
    let promo_expires_at = promo_allowed.then_some(now_unix + state.config.promo_ttl_secs);
    let promo_token = if promo_allowed && !bundles.is_empty() {
        let slugs: Vec<String> = bundles.iter().map(|b| b.slug.clone()).collect();
        let token = sign_entitlement_token(
            &state.config.issuer_signing_key,
            EntitlementClaims {
                version: TOKEN_VERSION,
                token_id: Uuid::new_v4().to_string(),
                mac: "00:00:00:00:00:00".to_string(),
                batch_id: None,
                sku: "SW-COMMUNITY-PROMO".to_string(),
                entitlements: slugs,
                issued_at: now_unix,
                expires_at: now_unix + state.config.promo_ttl_secs,
                issuer_key_id: String::new(),
            },
        )
        .map_err(|e| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "token_sign_failed",
                e.to_string(),
            )
        })?;
        Some(token)
    } else {
        None
    };

    let plugins = bundles
        .into_iter()
        .map(|b| {
            let access = authorize_plugin_access(&state, &headers, &b.slug, now_unix);
            let download_url = if access != "locked" {
                Some(format!("/api/v1/plugins/{}/download", b.slug))
            } else {
                None
            };
            PluginCatalogItem {
                slug: b.slug,
                app_id: b.app_id,
                name: b.name,
                version: b.version,
                build: b.build,
                sha256: b.sha256,
                size_bytes: b.size_bytes,
                access: access.to_string(),
                download_url,
                store_url: state.config.store_url.clone(),
                promo_active: promo_allowed,
                promo_expires_at,
            }
        })
        .collect();

    Ok(Json(PluginCatalogResponse {
        stripe_checkout_enabled: state.config.stripe_checkout_enabled,
        community_promo_active: promo_allowed,
        promo_expires_at,
        promo_token,
        plugins,
    }))
}

async fn download_plugin_bundle(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(slug): AxumPath<String>,
) -> Result<Response, ApiError> {
    let now_unix = Utc::now().timestamp();
    let access = authorize_plugin_access(&state, &headers, &slug, now_unix);
    if access == "locked" {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "entitlement_required",
            format!("Unlock this plugin at {}", state.config.store_url),
        ));
    }
    let dir = state.config.plugins_dir.as_deref().ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "plugin_not_found",
            "Plugin store not configured",
        )
    })?;
    let bundle = scan_plugins_dir(dir)
        .into_iter()
        .find(|b| b.slug == slug)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "plugin_not_found",
                format!("Plugin '{slug}' not found"),
            )
        })?;
    let bytes = fs::read(&bundle.path).map_err(|e| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "read_failed",
            e.to_string(),
        )
    })?;
    let mut resp = (StatusCode::OK, bytes).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    if let Ok(v) = HeaderValue::from_str(&bundle.sha256) {
        resp.headers_mut().insert("x-package-sha256", v);
    }
    if let Ok(v) = HeaderValue::from_str(&bundle.build.to_string()) {
        resp.headers_mut().insert("x-package-build", v);
    }
    Ok(resp)
}
