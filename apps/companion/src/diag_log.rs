use std::{
    collections::VecDeque,
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_LINES: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub seq: u64,
    pub time: String,
    pub tag: &'static str,
    pub message: String,
}

struct Store {
    next_seq: u64,
    lines: VecDeque<LogEntry>,
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| {
        Mutex::new(Store {
            next_seq: 1,
            lines: VecDeque::with_capacity(MAX_LINES + 8),
        })
    })
}

fn timestamp_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Simple UTC+8 / local-offset-free HH:MM:SS modulo 24h for quick delta reading
    let s = secs % 60;
    let m = (secs / 60) % 60;
    let h = (secs / 3600) % 24;
    format!("{h:02}:{m:02}:{s:02}")
}

pub fn push(tag: &'static str, message: impl Into<String>) {
    let msg = message.into();
    log::info!("[{tag}] {msg}");
    let mut guard = store().lock().unwrap();
    let seq = guard.next_seq;
    guard.next_seq += 1;
    if guard.lines.len() >= MAX_LINES {
        guard.lines.pop_front();
    }
    guard.lines.push_back(LogEntry {
        seq,
        time: timestamp_hms(),
        tag,
        message: msg,
    });
}

pub fn version() -> u64 {
    store().lock().unwrap().next_seq
}

pub fn snapshot() -> Vec<LogEntry> {
    store().lock().unwrap().lines.iter().cloned().collect()
}

pub fn clear() {
    let mut guard = store().lock().unwrap();
    guard.lines.clear();
    guard.next_seq += 1;
}

pub fn format_all() -> String {
    snapshot()
        .into_iter()
        .map(|e| format!("[{}][{}] {}", e.time, e.tag, e.message))
        .collect::<Vec<_>>()
        .join("\n")
}
