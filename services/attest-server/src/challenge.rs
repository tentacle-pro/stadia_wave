use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::Result;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct PendingChallenge {
    pub nonce: [u8; 32],
    pub expires_at: i64,
}

#[derive(Debug, Default)]
pub struct ChallengeStore {
    pending: Mutex<HashMap<String, PendingChallenge>>,
}

impl ChallengeStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn issue(&self, now_unix: i64, ttl_secs: i64) -> Result<(String, [u8; 32], i64)> {
        let mut nonce = [0u8; 32];
        getrandom::getrandom(&mut nonce)
            .map_err(|e| anyhow::anyhow!("Generate challenge nonce failed: {e}"))?;
        let challenge_id = Uuid::new_v4().to_string();
        let expires_at = now_unix + ttl_secs;

        let mut guard = self.pending.lock().unwrap();
        guard.retain(|_, ch| ch.expires_at >= now_unix);
        guard.insert(challenge_id.clone(), PendingChallenge { nonce, expires_at });
        Ok((challenge_id, nonce, expires_at))
    }

    pub fn consume(&self, challenge_id: &str, now_unix: i64) -> Option<[u8; 32]> {
        let mut guard = self.pending.lock().unwrap();
        guard.retain(|_, ch| ch.expires_at >= now_unix);
        guard
            .remove(challenge_id)
            .filter(|ch| ch.expires_at >= now_unix)
            .map(|ch| ch.nonce)
    }
}
