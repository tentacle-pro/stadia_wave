use std::sync::Arc;

use anyhow::Result;
use builderclub_attest_server::app::{AppState, build_router};
use builderclub_attest_server::config::ServerConfig;
use builderclub_attest_server::store::LedgerStore;
use tokio::net::TcpListener;
use wave_entitlement::verifying_key_id;

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let config = ServerConfig::from_env()?;
    let bind_addr = config.bind_addr;
    let issuer_kid = verifying_key_id(&config.issuer_signing_key.verifying_key());
    let ledger = LedgerStore::open(config.ledger_path.clone())?;
    let state = Arc::new(AppState::new(config, ledger)?);

    let listener = TcpListener::bind(bind_addr).await?;
    log::info!(
        "builderclub.io attestation & entitlement issuer listening on http://{bind_addr} (issuer_key_id={issuer_kid})"
    );
    axum::serve(listener, build_router(state)).await?;
    Ok(())
}
