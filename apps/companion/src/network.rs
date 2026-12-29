use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use directories::ProjectDirs;
use tokio::sync::mpsc;
use uuid::Uuid;
use wave_adapter::{
    AdapterMode, GamepadConnection, GamepadProfile, HidApi, ProfileTarget, RemoteConnection,
    audio::ActiveRecording, diff_buttons,
};
use wave_protocol::{ControllerState, HardwareState};

use crate::dictation::Dictation;

const USB_BRIDGE_ID: &str = "usb-adapter";
const USB_SESSION_ID: &str = "usb-remote";
const CONTROLLER_ID: &str = "stadia-1";

#[derive(Clone, PartialEq)]
pub struct ReceivedRecording {
    pub id: String,
    pub path: PathBuf,
    pub seconds: f64,
}

#[derive(Clone, PartialEq)]
pub struct ViewState {
    pub adapter_mode: AdapterMode,
    pub switching_mode: bool,
    pub status: String,
    pub connected: bool,
    pub active_bridge: Option<String>,
    pub axes: [i32; 4],
    pub triggers: [u8; 2],
    pub held: Vec<String>,
    pub session_id: Option<String>,
    pub hardware: HardwareState,
    pub headset: bool,
    pub mic_on: bool,
    pub charging: bool,
    pub fallback_xinput: bool,
    pub firmware_version: Option<String>,
    pub official_adapter_verified: bool,
    pub official_adapter_mac: Option<String>,
    pub official_adapter_batch_id: Option<String>,
    pub active_profile: crate::commercial_plugins::ActiveProfile,
    pub adapter_attach_gen: u64,
    pub dual_usb_active: bool,
    pub slots_swapped: bool,
    pub tandem_mode: bool,
    pub active_remote_slot: u8,
    pub slots: [wave_adapter::SlotTelemetry; 2],
    pub ds4_profile: GamepadProfile,
    pub xinput_profile: GamepadProfile,
    pub profiles_loaded: bool,
    pub profile_saving: bool,
    pub profile_feedback: String,
    pub profile_feedback_is_error: bool,
    pub profile_sync_seq: u64,
    pub recording: Option<String>,
    pub audio: Option<ReceivedRecording>,
    pub command_result: String,
    pub show_window_seq: u64,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            adapter_mode: AdapterMode::Disconnected,
            switching_mode: false,
            status: crate::i18n::t("network.detecting").into(),
            connected: false,
            active_bridge: None,
            axes: [0; 4],
            triggers: [0; 2],
            held: vec![],
            session_id: None,
            hardware: HardwareState::default(),
            headset: false,
            mic_on: false,
            charging: false,
            fallback_xinput: false,
            firmware_version: None,
            official_adapter_verified: false,
            official_adapter_mac: None,
            official_adapter_batch_id: None,
            active_profile: crate::commercial_plugins::ActiveProfile::BasicRemote,
            adapter_attach_gen: 0,
            dual_usb_active: false,
            slots_swapped: false,
            tandem_mode: false,
            active_remote_slot: 0,
            slots: [wave_adapter::SlotTelemetry::default(); 2],
            ds4_profile: GamepadProfile::default_for(ProfileTarget::Ds4),
            xinput_profile: GamepadProfile::default_for(ProfileTarget::XInput),
            profiles_loaded: false,
            profile_saving: false,
            profile_feedback: String::new(),
            profile_feedback_is_error: false,
            profile_sync_seq: 0,
            recording: None,
            audio: None,
            command_result: String::new(),
            show_window_seq: 0,
        }
    }
}

pub enum Command {
    SwitchToRemote,
    RestoreRemote,
    SwitchToGamepad,
    SetActiveProfile(crate::commercial_plugins::ActiveProfile),
    Rumble {
        left: u8,
        right: u8,
        duration_ms: u16,
    },
    PulseSlot {
        slot: u8,
        count: u8,
    },
    SwapSlots,
    SetRemoteSlot {
        slot: u8,
    },
    SetTandemMode(bool),
    FetchProfiles,
    SaveProfile(GamepadProfile),
    TriggerBleProv,
    EnterBootloader,
    HidKeyboard {
        modifiers: u8,
        keys: [u8; 6],
    },
    HidMouse {
        buttons: u8,
        dx: i8,
        dy: i8,
        wheel: i8,
        pan: i8,
    },
    Shutdown(tokio::sync::oneshot::Sender<()>),
}

pub struct Worker {
    pub state: Arc<Mutex<ViewState>>,
    pub commands: mpsc::UnboundedSender<Command>,
}

pub(crate) fn start_for_desktop(dictation: Option<Dictation>) -> Worker {
    let state = Arc::new(Mutex::new(ViewState::default()));
    let (tx, rx) = mpsc::unbounded_channel();
    crate::desktop::set_hardware_hid_sender(tx.clone());
    let shared = state.clone();
    std::thread::spawn(move || {
        let base_url = crate::attest_client::attest_api_base_url();
        match crate::commercial_plugins::sync_plugin_from_cloud(
            &base_url,
            crate::commercial_plugins::PRESENTER_PRO_SLUG,
            crate::commercial_plugins::PRESENTER_PRO_APP_ID,
            None,
        ) {
            Ok(outcome) => log::debug!("Startup plugin sync: {outcome:?}"),
            Err(err) => log::debug!("Startup plugin sync skipped: {err:#}"),
        }
    });
    std::thread::spawn(move || {
        run_usb_worker(shared, rx, dictation);
    });
    Worker {
        state,
        commands: tx,
    }
}

fn mode_preference_path() -> Option<PathBuf> {
    ProjectDirs::from("dev", "stadiawave", "companion")
        .map(|dirs| dirs.data_dir().join("adapter-mode"))
}

fn save_mode_preference(remote: bool) -> std::io::Result<()> {
    let Some(path) = mode_preference_path() else {
        return Err(std::io::Error::other(
            "Companion data directory is unavailable",
        ));
    };
    std::fs::create_dir_all(path.parent().expect("mode preference directory"))?;
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, if remote { "remote" } else { "gamepad" })?;
    std::fs::rename(temporary, path)
}

#[derive(Default)]
struct ModeRestore {
    prefer_remote: bool,
    attempted: bool,
    in_remote_session: bool,
    disconnected_since: Option<Instant>,
}

impl ModeRestore {
    fn select(&mut self, remote: bool) {
        self.prefer_remote = remote;
        self.attempted = true;
        self.in_remote_session = remote;
        if let Err(error) = save_mode_preference(remote) {
            log::warn!("Could not save adapter mode preference: {error}");
        }
    }

    fn on_remote_attached(&mut self) {
        if !self.prefer_remote {
            self.select(true);
        } else {
            self.in_remote_session = true;
            self.attempted = true;
        }
    }

    fn observe(&mut self, mode: AdapterMode, now: Instant) -> bool {
        if mode == AdapterMode::Disconnected {
            let since = *self.disconnected_since.get_or_insert(now);
            // A failed switch or hardware mode toggle briefly disappears during USB re-enumeration.
            if now.duration_since(since) >= Duration::from_secs(2) {
                self.attempted = false;
                self.in_remote_session = false;
            }
            return false;
        }
        self.disconnected_since = None;
        if mode.is_gamepad() && self.in_remote_session {
            // Adapter transitioned directly from Remote -> Gamepad on hardware (L1 + R1 + Menu).
            // Sync preference to Gamepad so Companion never bounces the user back into Remote.
            self.select(false);
            return false;
        }
        if !mode.is_gamepad() || self.attempted || !self.prefer_remote {
            return false;
        }
        self.attempted = true;
        true
    }
}

fn fetch_profiles_from_adapter(
    conn: &Option<RemoteConnection>,
    gp_conn: &mut Option<GamepadConnection>,
    api: &mut HidApi,
) -> anyhow::Result<(GamepadProfile, GamepadProfile)> {
    if let Some(remote) = conn {
        let ds4 = remote.get_profile(ProfileTarget::Ds4)?;
        let xi = remote.get_profile(ProfileTarget::XInput)?;
        return Ok((ds4, xi));
    }
    if gp_conn.is_none() {
        let mode = wave_adapter::detect_mode(api);
        *gp_conn = GamepadConnection::open(api, mode)?;
    }
    let Some(gp) = gp_conn.as_ref() else {
        anyhow::bail!("{}", crate::i18n::t("network.no_adapter"));
    };
    let ds4 = gp.get_profile(ProfileTarget::Ds4)?;
    let xi = gp.get_profile(ProfileTarget::XInput)?;
    Ok((ds4, xi))
}

fn save_profile_to_adapter(
    conn: &Option<RemoteConnection>,
    gp_conn: &mut Option<GamepadConnection>,
    api: &mut HidApi,
    profile: &GamepadProfile,
) -> anyhow::Result<()> {
    if let Some(remote) = conn {
        return remote.set_profile(profile);
    }
    if gp_conn.is_none() {
        let mode = wave_adapter::detect_mode(api);
        *gp_conn = GamepadConnection::open(api, mode)?;
    }
    let Some(gp) = gp_conn.as_ref() else {
        anyhow::bail!("{}", crate::i18n::t("network.no_adapter"));
    };
    gp.set_profile(profile)
}

fn sync_profiles_into_state(
    state: &Arc<Mutex<ViewState>>,
    conn: &Option<RemoteConnection>,
    gp_conn: &mut Option<GamepadConnection>,
    api: &mut HidApi,
) {
    match fetch_profiles_from_adapter(conn, gp_conn, api) {
        Ok((ds4, xi)) => {
            let mut s = state.lock().unwrap();
            s.ds4_profile = ds4;
            s.xinput_profile = xi;
            s.profiles_loaded = true;
            s.profile_sync_seq = s.profile_sync_seq.wrapping_add(1);
        }
        Err(err) => {
            log::debug!("Could not fetch gamepad profiles: {err:#}");
        }
    }
}

fn recordings_dir() -> PathBuf {
    ProjectDirs::from("dev", "stadiawave", "companion")
        .map(|dirs| dirs.data_dir().join("recordings"))
        .unwrap_or_else(|| std::env::temp_dir().join("stadiawave-recordings"))
}

#[derive(Default)]
struct AttestCoordinator {
    attach_gen: u64,
    started_for_gen: Option<u64>,
    pending_challenge: Arc<Mutex<Option<(u64, crate::attest_client::PendingAttestChallenge)>>>,
}

impl AttestCoordinator {
    fn on_disconnected(&mut self, s: &mut ViewState) {
        self.attach_gen = self.attach_gen.wrapping_add(1);
        self.started_for_gen = None;
        *self.pending_challenge.lock().unwrap() = None;
        s.adapter_attach_gen = self.attach_gen;
        s.official_adapter_verified = false;
        s.official_adapter_mac = None;
        s.official_adapter_batch_id = None;
    }

    fn on_connected(&mut self, s: &mut ViewState) {
        if self.attach_gen == 0 {
            self.attach_gen = 1;
        }
        s.adapter_attach_gen = self.attach_gen;
        if self.started_for_gen == Some(self.attach_gen) {
            return;
        }
        self.started_for_gen = Some(self.attach_gen);
        let attach_gen = self.attach_gen;
        let slot = self.pending_challenge.clone();
        std::thread::spawn(move || {
            let base_url = crate::attest_client::attest_api_base_url();
            match crate::attest_client::fetch_challenge(&base_url) {
                Ok(ch) => {
                    *slot.lock().unwrap() = Some((attach_gen, ch));
                }
                Err(err) => {
                    log::debug!("Official hardware attest challenge skipped/failed: {err:#}");
                }
            }
        });
    }

    fn poll_usb_and_verify(
        &self,
        state: &Arc<Mutex<ViewState>>,
        conn: &Option<RemoteConnection>,
        gp_conn: &Option<GamepadConnection>,
    ) {
        let pending = self.pending_challenge.lock().unwrap().take();
        let Some((ch_gen, ch)) = pending else {
            return;
        };
        if ch_gen != self.attach_gen {
            return;
        }
        let att_res = if let Some(remote) = conn {
            remote.attest_challenge(0, &ch.nonce)
        } else if let Some(gp) = gp_conn {
            gp.attest_challenge(0, &ch.nonce)
        } else {
            *self.pending_challenge.lock().unwrap() = Some((ch_gen, ch));
            return;
        };
        let Ok(att) = att_res else {
            log::debug!("Official hardware attest 0xF0 exchange failed or unsupported");
            return;
        };
        let Some(req) = crate::attest_client::build_verify_request(ch.challenge_id, &att) else {
            log::debug!(
                "Adapter not provisioned with physical eFuse HMAC_UP (status={:?}, mode={:?})",
                att.status,
                att.mode
            );
            return;
        };
        let state_bg = state.clone();
        std::thread::spawn(move || {
            let base_url = crate::attest_client::attest_api_base_url();
            match crate::attest_client::submit_verify(&base_url, &req) {
                Ok(verified) => {
                    let now = crate::commercial_plugins::now_unix_secs();
                    if let Err(err) = crate::commercial_plugins::cache_official_token(
                        &verified.mac,
                        &verified.token,
                        now,
                    ) {
                        log::debug!("Offline official entitlement token cache skipped: {err:#}");
                    }
                    let token_for_sync = verified.token.clone();
                    let sync_base = base_url.clone();
                    std::thread::spawn(move || {
                        if let Err(err) = crate::commercial_plugins::sync_plugin_from_cloud(
                            &sync_base,
                            crate::commercial_plugins::PRESENTER_PRO_SLUG,
                            crate::commercial_plugins::PRESENTER_PRO_APP_ID,
                            Some(&token_for_sync),
                        ) {
                            log::debug!("Post-attest plugin sync skipped: {err:#}");
                        }
                    });
                    let mut s = state_bg.lock().unwrap();
                    if s.adapter_attach_gen == ch_gen && s.adapter_mode.is_connected() {
                        s.official_adapter_verified = true;
                        s.official_adapter_mac = Some(verified.mac);
                        s.official_adapter_batch_id = verified.batch_id;
                    }
                }
                Err(err) => {
                    log::debug!("Official hardware attest verify failed (badge hidden): {err:#}");
                }
            }
        });
    }
}

fn status_for_mode(mode: AdapterMode, controller_ready: bool) -> String {
    match mode {
        AdapterMode::Disconnected => crate::i18n::t("network.mode_disconnected").into(),
        AdapterMode::GamepadDs4 => crate::i18n::t("network.mode_ds4").into(),
        AdapterMode::GamepadXInput => crate::i18n::t("network.mode_xinput").into(),
        AdapterMode::Remote if controller_ready => {
            crate::i18n::t("network.mode_remote_ready").into()
        }
        AdapterMode::Remote => crate::i18n::t("network.mode_remote_waiting").into(),
    }
}

fn clear_remote_session(state: &Arc<Mutex<ViewState>>, mode: AdapterMode) {
    crate::mapping::release();
    crate::presenter::release();
    crate::desktop::set_hardware_hid_active(false);
    let mut s = state.lock().unwrap();
    s.adapter_mode = mode;
    s.switching_mode = false;
    s.connected = false;
    s.active_bridge = None;
    s.session_id = None;
    s.held.clear();
    s.axes = [0; 4];
    s.triggers = [0; 2];
    s.headset = false;
    s.mic_on = false;
    s.charging = false;
    s.dual_usb_active = false;
    s.slots_swapped = false;
    s.tandem_mode = false;
    s.active_remote_slot = 0;
    s.slots = [wave_adapter::SlotTelemetry::default(); 2];
    s.recording = None;
    s.hardware = HardwareState::default();
    s.status = status_for_mode(mode, false);
}

fn build_controller_list(
    slots: &[wave_adapter::SlotTelemetry; 2],
    active_remote_slot: u8,
    held: &[String],
) -> Vec<ControllerState> {
    let mut out = Vec::new();
    for (idx, slot) in slots.iter().enumerate() {
        if slot.ready {
            out.push(ControllerState {
                id: format!("stadia-{}", idx + 1),
                ready: true,
                battery_percent: slot.battery_percent,
                rumble_ready: slot.rumble_ready,
                held: if idx as u8 == active_remote_slot {
                    held.to_vec()
                } else {
                    vec![]
                },
                device_id: Some(format!("Stadia P{}", idx + 1)),
                ip: None,
            });
        }
    }
    out
}

fn run_usb_worker(
    state: Arc<Mutex<ViewState>>,
    mut commands: mpsc::UnboundedReceiver<Command>,
    dictation: Option<Dictation>,
) {
    let mut api = match HidApi::new() {
        Ok(api) => api,
        Err(err) => {
            state.lock().unwrap().status =
                crate::i18n::tf("network.err_hid_init", &[("err", &format!("{err:#}"))]);
            return;
        }
    };

    let mut conn: Option<RemoteConnection> = None;
    let mut gp_conn: Option<GamepadConnection> = None;
    let mut prev_buttons: u32 = 0;
    let mut active_rec: Option<(String, ActiveRecording, bool)> = None;
    let mut voxtmini_rec_id: Option<String> = None;
    let mut mic_restore_at: Option<Instant> = None;
    let mut stadia_solo_pressed_at: Option<Instant> = None;
    let mut last_poll = Instant::now() - Duration::from_secs(1);
    let mut last_gp_tel = Instant::now() - Duration::from_secs(2);
    let mut attest = AttestCoordinator::default();

    let mut restore = ModeRestore {
        prefer_remote: mode_preference_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .is_some_and(|value| value.trim() == "remote"),
        ..ModeRestore::default()
    };
    let mut restore_pending = false;

    loop {
        // 1. Drain any pending UI commands
        while let Some(cmd) = commands
            .try_recv()
            .ok()
            .or_else(|| std::mem::take(&mut restore_pending).then_some(Command::RestoreRemote))
        {
            match cmd {
                Command::SwitchToRemote | Command::RestoreRemote => {
                    if matches!(cmd, Command::SwitchToRemote) {
                        restore.select(true);
                        restore_pending = false;
                    } else if !restore.prefer_remote {
                        continue;
                    }
                    if conn.is_some() {
                        continue;
                    }
                    {
                        let mut s = state.lock().unwrap();
                        s.switching_mode = true;
                        s.command_result.clear();
                        s.status = crate::i18n::t("network.switching_remote").into();
                    }
                    let switch_res = if let Some(gp) = gp_conn.take() {
                        let sent = gp.send_enter_remote();
                        drop(gp);
                        sent.and_then(|()| wave_adapter::wait_for_remote_mode(&mut api))
                    } else {
                        wave_adapter::enter_remote_mode(&mut api)
                    };
                    match switch_res {
                        Ok(()) => match RemoteConnection::open(&mut api) {
                            Ok(Some(remote)) => {
                                let fw_ver = remote
                                    .read_telemetry()
                                    .ok()
                                    .and_then(|t| t.firmware_version);
                                conn = Some(remote);
                                restore.in_remote_session = true;
                                crate::desktop::set_hardware_hid_active(true);
                                prev_buttons = 0;
                                {
                                    let mut s = state.lock().unwrap();
                                    s.adapter_mode = AdapterMode::Remote;
                                    s.switching_mode = false;
                                    s.connected = true;
                                    s.active_bridge = Some(USB_BRIDGE_ID.into());
                                    s.session_id = Some(USB_SESSION_ID.into());
                                    if fw_ver.is_some() {
                                        s.firmware_version = fw_ver;
                                    }
                                    s.status = status_for_mode(AdapterMode::Remote, false);
                                    s.command_result =
                                        crate::i18n::t("network.switched_remote").into();
                                }
                                sync_profiles_into_state(&state, &conn, &mut gp_conn, &mut api);
                            }
                            Ok(None) => {
                                let mode = wave_adapter::detect_mode(&mut api);
                                clear_remote_session(&state, mode);
                                state.lock().unwrap().command_result =
                                    crate::i18n::t("network.err_remote_hid").into();
                            }
                            Err(err) => {
                                let mode = wave_adapter::detect_mode(&mut api);
                                clear_remote_session(&state, mode);
                                state.lock().unwrap().command_result = format!("{err:#}");
                            }
                        },
                        Err(err) => {
                            let mode = wave_adapter::detect_mode(&mut api);
                            clear_remote_session(&state, mode);
                            state.lock().unwrap().command_result = format!("{err:#}");
                        }
                    }
                }
                Command::SwitchToGamepad => {
                    restore.select(false);
                    restore_pending = false;
                    if let Some((rec_id, rec, is_streaming)) = active_rec.take() {
                        drop(rec);
                        if let Some(d) = &dictation {
                            if is_streaming {
                                d.discard(&rec_id);
                            } else {
                                d.recording_cancelled(&rec_id);
                            }
                        }
                    }
                    if let Some(rec_id) = voxtmini_rec_id.take() {
                        #[cfg(target_os = "macos")]
                        std::thread::spawn(|| {
                            let _ = crate::voxtmini::cancel_session();
                        });
                        if let Some(d) = &dictation {
                            d.recording_cancelled(&rec_id);
                        }
                    }
                    mic_restore_at = None;
                    {
                        let mut s = state.lock().unwrap();
                        s.switching_mode = true;
                        s.command_result.clear();
                        s.status = crate::i18n::t("network.switching_gamepad").into();
                    }
                    if let Some(remote) = conn.take() {
                        let _ = remote.return_to_gamepad();
                        drop(remote);
                    } else {
                        let _ = wave_adapter::return_to_gamepad_mode();
                    }
                    std::thread::sleep(Duration::from_millis(550));
                    let mode = wave_adapter::detect_mode(&mut api);
                    clear_remote_session(&state, mode);
                    state.lock().unwrap().command_result =
                        crate::i18n::t("network.switched_gamepad").into();
                }
                Command::SetActiveProfile(next) => {
                    // Always release held key-leases from the previous profile before switching.
                    crate::mapping::release();
                    crate::presenter::release();
                    let changed = {
                        let mut s = state.lock().unwrap();
                        let prev = s.active_profile;
                        s.active_profile = next;
                        prev != next
                    };
                    if changed && let Some(remote) = &conn {
                        let _ = remote.rumble(110, 110, 90);
                    }
                }
                Command::Rumble {
                    left,
                    right,
                    duration_ms,
                } => {
                    if let Some(remote) = &conn {
                        let msg = match remote.rumble(left, right, duration_ms) {
                            Ok(()) => crate::i18n::t("network.rumble_sent").into(),
                            Err(err) => crate::i18n::tf(
                                "network.rumble_failed",
                                &[("err", &format!("{err:#}"))],
                            ),
                        };
                        state.lock().unwrap().command_result = msg;
                    }
                }
                Command::PulseSlot { slot, count } => {
                    let res = if let Some(remote) = &conn {
                        remote.pulse_slot(slot, count)
                    } else if let Some(gp) = &gp_conn {
                        gp.pulse_slot(slot, count)
                    } else {
                        let mode = wave_adapter::detect_mode(&mut api);
                        match GamepadConnection::open(&mut api, mode) {
                            Ok(Some(gp)) => {
                                let r = gp.pulse_slot(slot, count);
                                gp_conn = Some(gp);
                                r
                            }
                            Ok(None) => {
                                Err(anyhow::anyhow!("{}", crate::i18n::t("network.no_adapter")))
                            }
                            Err(err) => Err(err),
                        }
                    };
                    if let Err(err) = res {
                        state.lock().unwrap().command_result = format!("{err:#}");
                    }
                }
                Command::SwapSlots => {
                    let res = if let Some(remote) = &conn {
                        remote.swap_slots()
                    } else if let Some(gp) = &gp_conn {
                        gp.swap_slots()
                    } else {
                        let mode = wave_adapter::detect_mode(&mut api);
                        match GamepadConnection::open(&mut api, mode) {
                            Ok(Some(gp)) => {
                                let r = gp.swap_slots();
                                gp_conn = Some(gp);
                                r
                            }
                            Ok(None) => {
                                Err(anyhow::anyhow!("{}", crate::i18n::t("network.no_adapter")))
                            }
                            Err(err) => Err(err),
                        }
                    };
                    if let Err(err) = res {
                        state.lock().unwrap().command_result = format!("{err:#}");
                    }
                }
                Command::SetRemoteSlot { slot } => {
                    let res = if let Some(remote) = &conn {
                        remote.set_remote_slot(slot)
                    } else if let Some(gp) = &gp_conn {
                        gp.set_remote_slot(slot)
                    } else {
                        Ok(())
                    };
                    if let Err(err) = res {
                        state.lock().unwrap().command_result = format!("{err:#}");
                    }
                }
                Command::SetTandemMode(enabled) => {
                    let res = if let Some(remote) = &conn {
                        remote.set_tandem_mode(enabled)
                    } else if let Some(gp) = &gp_conn {
                        gp.set_tandem_mode(enabled)
                    } else {
                        let mode = wave_adapter::detect_mode(&mut api);
                        match GamepadConnection::open(&mut api, mode) {
                            Ok(Some(gp)) => {
                                let r = gp.set_tandem_mode(enabled);
                                gp_conn = Some(gp);
                                r
                            }
                            Ok(None) => {
                                Err(anyhow::anyhow!("{}", crate::i18n::t("network.no_adapter")))
                            }
                            Err(err) => Err(err),
                        }
                    };
                    match res {
                        Ok(()) => {
                            state.lock().unwrap().tandem_mode = enabled;
                        }
                        Err(err) => {
                            state.lock().unwrap().command_result = format!("{err:#}");
                        }
                    }
                }
                Command::FetchProfiles => {
                    sync_profiles_into_state(&state, &conn, &mut gp_conn, &mut api);
                }
                Command::SaveProfile(profile) => {
                    {
                        let mut s = state.lock().unwrap();
                        s.profile_saving = true;
                        s.profile_feedback.clear();
                        s.profile_feedback_is_error = false;
                    }
                    let clean = profile.sanitized();
                    let res = save_profile_to_adapter(&conn, &mut gp_conn, &mut api, &clean);
                    let mut s = state.lock().unwrap();
                    s.profile_saving = false;
                    match res {
                        Ok(()) => {
                            match clean.target_mode {
                                ProfileTarget::Ds4 => s.ds4_profile = clean,
                                ProfileTarget::XInput => s.xinput_profile = clean,
                            }
                            s.profiles_loaded = true;
                            s.profile_sync_seq = s.profile_sync_seq.wrapping_add(1);
                            s.profile_feedback = crate::i18n::t("gamepad_profile.saved").into();
                            s.profile_feedback_is_error = false;
                        }
                        Err(err) => {
                            if conn.is_none() {
                                gp_conn = None;
                            }
                            s.profile_feedback = crate::i18n::tf(
                                "gamepad_profile.save_failed",
                                &[("err", &format!("{err:#}"))],
                            );
                            s.profile_feedback_is_error = true;
                        }
                    }
                }
                Command::TriggerBleProv => {
                    let both_connected = {
                        let s = state.lock().unwrap();
                        s.slots[0].ready && s.slots[1].ready
                    };
                    if both_connected {
                        state.lock().unwrap().command_result =
                            crate::i18n::t("overview.max_two_controllers").into();
                        continue;
                    }
                    let res = if let Some(remote) = &conn {
                        remote.trigger_ble_prov()
                    } else if let Some(gp) = &gp_conn {
                        gp.trigger_ble_prov()
                    } else {
                        let mode = wave_adapter::detect_mode(&mut api);
                        match GamepadConnection::open(&mut api, mode) {
                            Ok(Some(gp)) => {
                                let r = gp.trigger_ble_prov();
                                gp_conn = Some(gp);
                                r
                            }
                            Ok(None) => {
                                Err(anyhow::anyhow!("{}", crate::i18n::t("network.no_adapter")))
                            }
                            Err(err) => Err(err),
                        }
                    };
                    let msg = match res {
                        Ok(()) => crate::i18n::t("network.ble_sent").into(),
                        Err(err) => {
                            crate::i18n::tf("network.ble_failed", &[("err", &format!("{err:#}"))])
                        }
                    };
                    state.lock().unwrap().command_result = msg;
                }
                Command::EnterBootloader => {
                    restore_pending = false;
                    restore.attempted = true;
                    let res = if let Some(remote) = conn.take() {
                        let r = remote.enter_bootloader();
                        drop(remote);
                        r
                    } else if let Some(gp) = gp_conn.take() {
                        let r = gp.enter_bootloader();
                        drop(gp);
                        r
                    } else {
                        let mode = wave_adapter::detect_mode(&mut api);
                        match GamepadConnection::open(&mut api, mode) {
                            Ok(Some(gp)) => gp.enter_bootloader(),
                            Ok(None) => {
                                Err(anyhow::anyhow!("{}", crate::i18n::t("network.no_adapter")))
                            }
                            Err(err) => Err(err),
                        }
                    };
                    crate::desktop::set_hardware_hid_active(false);
                    let mut s = state.lock().unwrap();
                    match res {
                        Ok(()) => {
                            s.adapter_mode = AdapterMode::Disconnected;
                            s.connected = false;
                            s.firmware_version = None;
                            attest.on_disconnected(&mut s);
                            s.status = crate::i18n::t("network.entering_bootloader").into();
                            s.command_result = crate::i18n::t("network.bootloader_sent").into();
                        }
                        Err(err) => {
                            s.command_result = crate::i18n::tf(
                                "network.bootloader_failed",
                                &[("err", &format!("{err:#}"))],
                            );
                        }
                    }
                }
                Command::HidKeyboard { modifiers, keys } => {
                    if let Some(remote) = &conn {
                        let _ = remote.send_hid_keyboard(modifiers, keys);
                    }
                }
                Command::HidMouse {
                    buttons,
                    dx,
                    dy,
                    wheel,
                    pan,
                } => {
                    if let Some(remote) = &conn {
                        let _ = remote.send_hid_mouse(buttons, dx, dy, wheel, pan);
                    }
                }
                Command::Shutdown(ack) => {
                    drop(gp_conn.take());
                    if let Some((rec_id, rec, is_streaming)) = active_rec.take() {
                        drop(rec);
                        if let Some(d) = &dictation {
                            if is_streaming {
                                d.discard(&rec_id);
                            } else {
                                d.recording_cancelled(&rec_id);
                            }
                        }
                    }
                    if let Some(rec_id) = voxtmini_rec_id.take() {
                        #[cfg(target_os = "macos")]
                        let _ = crate::voxtmini::cancel_session();
                        if let Some(d) = &dictation {
                            d.recording_cancelled(&rec_id);
                        }
                    }
                    crate::mapping::release();
                    if let Some(remote) = conn.take() {
                        let res = remote.return_to_gamepad();
                        log::info!("Shutdown: sent CMD_RETURN_GAMEPAD on open handle: {res:?}");
                        std::thread::sleep(Duration::from_millis(150));
                        drop(remote);
                    } else if let Ok(Some(remote)) = RemoteConnection::open(&mut api) {
                        let res = remote.return_to_gamepad();
                        log::info!(
                            "Shutdown: opened Remote handle & sent CMD_RETURN_GAMEPAD: {res:?}"
                        );
                        std::thread::sleep(Duration::from_millis(150));
                        drop(remote);
                    }
                    let _ = ack.send(());
                    return;
                }
            }
        }

        // 2. If connected in Remote mode, read 100Hz HID input reports
        if let Some(remote) = &conn {
            if mic_restore_at.is_some_and(|t| Instant::now() >= t)
                && active_rec.is_none()
                && voxtmini_rec_id.is_none()
            {
                mic_restore_at = None;
                let _ = remote.set_mic_mode(0);
                let _ = remote.set_mic_mode(2);
            }
            match remote.read_report(20) {
                Ok(Some(tel)) => {
                    let (pressed, released) = diff_buttons(prev_buttons, tel.buttons_mask);
                    prev_buttons = tel.buttons_mask;

                    // Layer 0: solo short press of Stadia button (< 600ms, no combo) focuses Companion window.
                    if pressed.iter().any(|b| b == "stadia") {
                        if tel.held.len() == 1 {
                            stadia_solo_pressed_at = Some(Instant::now());
                        } else {
                            stadia_solo_pressed_at = None;
                        }
                    } else if tel.held.len() > 1 {
                        stadia_solo_pressed_at = None;
                    }
                    if released.iter().any(|b| b == "stadia")
                        && let Some(t) = stadia_solo_pressed_at.take()
                        && t.elapsed() < Duration::from_millis(600)
                    {
                        crate::diag_log::push(
                            "INPUT",
                            "Stadia 独立短按 -> 唤起 Wave Companion 窗口",
                        );
                        state.lock().unwrap().show_window_seq += 1;
                    }

                    // Mid-recording cancel via B button (works for both VoxtMini and local mic)
                    if pressed.iter().any(|b| b == "b") {
                        if let Some(rec_id) = voxtmini_rec_id.take() {
                            mic_restore_at = None;
                            let _ = remote.set_mic_mode(0);
                            let _ = remote.set_mic_mode(2);
                            state.lock().unwrap().recording = None;
                            if let Some(d) = &dictation {
                                d.recording_cancelled(&rec_id);
                            }
                            #[cfg(target_os = "macos")]
                            std::thread::spawn(|| {
                                let _ = crate::voxtmini::cancel_session();
                            });
                        } else if let Some((rec_id, rec, is_streaming)) = active_rec.take() {
                            drop(rec);
                            let _ = remote.set_mic_mode(0);
                            let _ = remote.set_mic_mode(2);
                            state.lock().unwrap().recording = None;
                            if let Some(d) = &dictation {
                                if is_streaming {
                                    d.discard(&rec_id);
                                } else {
                                    d.recording_cancelled(&rec_id);
                                }
                            }
                        }
                    }

                    // Handle Assistant PTT (VoxtMini external trigger on macOS, WebSocket streaming, or local WAV upload)
                    if pressed.iter().any(|b| b == "assistant")
                        && active_rec.is_none()
                        && voxtmini_rec_id.is_none()
                    {
                        mic_restore_at = None;
                        let _ = remote.set_mic_mode(1);
                        let rec_id = Uuid::new_v4().to_string();
                        let intent = if tel.held.iter().any(|b| b == "l2") {
                            crate::dictation::VoiceIntent::ObsidianDaily
                        } else {
                            crate::dictation::VoiceIntent::Auto
                        };
                        if dictation.as_ref().is_some_and(Dictation::uses_voxtmini) {
                            #[cfg(target_os = "macos")]
                            {
                                log::info!(
                                    "Assistant PTT pressed -> VoxtMini trigger start ({rec_id}, intent={intent:?})"
                                );
                                if let Some(d) = &dictation {
                                    d.recording_started(rec_id.clone(), intent);
                                }
                                state.lock().unwrap().recording = Some(rec_id.clone());
                                voxtmini_rec_id = Some(rec_id.clone());
                                let st = state.clone();
                                let dict = dictation.clone();
                                std::thread::spawn(move || {
                                    let mic = crate::voxtmini::selected_mic();
                                    match crate::voxtmini::start_session("transcribe", &mic) {
                                        Ok(focus) => {
                                            if let Some(d) = &dict {
                                                d.set_recording_focus(
                                                    &rec_id,
                                                    focus.map(|f| f.editable),
                                                );
                                            }
                                        }
                                        Err(err) => {
                                            let msg = format!("{err:#}");
                                            {
                                                let mut s = st.lock().unwrap();
                                                s.recording = None;
                                                s.command_result = msg.clone();
                                            }
                                            if let Some(d) = dict {
                                                d.receive_external_error(
                                                    rec_id,
                                                    msg,
                                                    CONTROLLER_ID.to_owned(),
                                                    USB_BRIDGE_ID.to_owned(),
                                                );
                                            }
                                        }
                                    }
                                });
                            }
                        } else if dictation.as_ref().is_some_and(Dictation::uses_streaming) {
                            let focus_editable = {
                                #[cfg(target_os = "macos")]
                                {
                                    crate::voxtmini::check_focus().map(|f| f.editable)
                                }
                                #[cfg(not(target_os = "macos"))]
                                {
                                    None
                                }
                            };
                            let pcm_tx = dictation.as_ref().and_then(|d| {
                                d.start_streaming(
                                    rec_id.clone(),
                                    CONTROLLER_ID.to_owned(),
                                    USB_BRIDGE_ID.to_owned(),
                                    intent,
                                    focus_editable,
                                )
                            });
                            if let Some(tx) = pcm_tx {
                                let mic = crate::voxtmini::selected_mic();
                                match ActiveRecording::start_for_device(
                                    Some(&mic),
                                    Some(Box::new(move |chunk| {
                                        let _ = tx.send(chunk);
                                    })),
                                ) {
                                    Ok(rec) => {
                                        log::info!(
                                            "Assistant PTT pressed -> streaming {} on {}",
                                            rec_id,
                                            rec.device_name()
                                        );
                                        state.lock().unwrap().recording = Some(rec_id.clone());
                                        active_rec = Some((rec_id, rec, true));
                                    }
                                    Err(err) => {
                                        let _ = remote.set_mic_mode(2);
                                        if let Some(d) = &dictation {
                                            d.discard(&rec_id);
                                        }
                                        state.lock().unwrap().command_result = crate::i18n::tf(
                                            "network.err_start_stream_mic",
                                            &[("err", &format!("{err:#}"))],
                                        );
                                    }
                                }
                            } else {
                                let _ = remote.set_mic_mode(2);
                            }
                        } else {
                            let mic = crate::voxtmini::selected_mic();
                            match ActiveRecording::start_for_device(Some(&mic), None) {
                                Ok(rec) => {
                                    log::info!(
                                        "Assistant PTT pressed -> recording {} on {}",
                                        rec_id,
                                        rec.device_name()
                                    );
                                    if let Some(d) = &dictation {
                                        d.recording_started(rec_id.clone(), intent);
                                        #[cfg(target_os = "macos")]
                                        {
                                            let d2 = d.clone();
                                            let rid = rec_id.clone();
                                            std::thread::spawn(move || {
                                                let ed = crate::voxtmini::check_focus()
                                                    .map(|f| f.editable);
                                                d2.set_recording_focus(&rid, ed);
                                            });
                                        }
                                    }
                                    state.lock().unwrap().recording = Some(rec_id.clone());
                                    active_rec = Some((rec_id, rec, false));
                                }
                                Err(err) => {
                                    let _ = remote.set_mic_mode(2);
                                    state.lock().unwrap().command_result = crate::i18n::tf(
                                        "network.err_start_mic",
                                        &[("err", &format!("{err:#}"))],
                                    );
                                }
                            }
                        }
                    }

                    if released.iter().any(|b| b == "assistant") {
                        if let Some(_rec_id) = voxtmini_rec_id.take() {
                            // Keep controller mic open briefly so VoxtMini captures the last syllable
                            mic_restore_at = Some(Instant::now() + Duration::from_millis(180));
                            #[cfg(target_os = "macos")]
                            {
                                let rec_id = _rec_id;
                                let st = state.clone();
                                let dict = dictation.clone();
                                std::thread::spawn(move || {
                                    let res = crate::voxtmini::stop_and_wait();
                                    st.lock().unwrap().recording = None;
                                    match res {
                                        Ok(text) => {
                                            log::info!(
                                                "VoxtMini stop_and_wait ok ({rec_id}, {} chars)",
                                                text.chars().count()
                                            );
                                            if let Some(d) = dict {
                                                d.receive_external_text(
                                                    rec_id,
                                                    text,
                                                    CONTROLLER_ID.to_owned(),
                                                    USB_BRIDGE_ID.to_owned(),
                                                );
                                            }
                                        }
                                        Err(err) => {
                                            let msg = format!("{err:#}");
                                            log::warn!(
                                                "VoxtMini stop_and_wait err ({rec_id}): {msg}"
                                            );
                                            st.lock().unwrap().command_result = msg.clone();
                                            if let Some(d) = dict {
                                                d.receive_external_error(
                                                    rec_id,
                                                    msg,
                                                    CONTROLLER_ID.to_owned(),
                                                    USB_BRIDGE_ID.to_owned(),
                                                );
                                            }
                                        }
                                    }
                                });
                            }
                        } else if let Some((rec_id, rec, is_streaming)) = active_rec.take() {
                            let _ = remote.set_mic_mode(2);
                            let dir = recordings_dir();
                            match rec.stop_and_save(&dir, &rec_id) {
                                Ok((path, seconds)) => {
                                    crate::statistics::update(|stats| stats.received += 1);
                                    let received = ReceivedRecording {
                                        id: rec_id.clone(),
                                        path,
                                        seconds,
                                    };
                                    {
                                        let mut s = state.lock().unwrap();
                                        s.recording = None;
                                        s.audio = Some(received.clone());
                                    }
                                    if let Some(d) = &dictation {
                                        if is_streaming {
                                            d.attach_recording_path(&rec_id, received);
                                        } else {
                                            d.received(
                                                received,
                                                CONTROLLER_ID.to_owned(),
                                                USB_BRIDGE_ID.to_owned(),
                                            );
                                        }
                                    }
                                }
                                Err(err) => {
                                    state.lock().unwrap().recording = None;
                                    state.lock().unwrap().command_result = crate::i18n::tf(
                                        "network.recording_ended",
                                        &[("err", &format!("{err:#}"))],
                                    );
                                    if let Some(d) = &dictation {
                                        if is_streaming {
                                            d.discard(&rec_id);
                                        } else {
                                            d.recording_cancelled(&rec_id);
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Forward discrete button presses to Dictation draft confirmation (A=paste, B=discard)
                    if !pressed.is_empty()
                        && let Some(d) = &dictation
                    {
                        d.controller_input(USB_BRIDGE_ID, CONTROLLER_ID, &pressed);
                    }

                    // Update shared UI state
                    let voice_active = active_rec.is_some()
                        || voxtmini_rec_id.is_some()
                        || dictation.as_ref().is_some_and(Dictation::mapping_blocked);
                    {
                        let mut s = state.lock().unwrap();
                        s.adapter_mode = AdapterMode::Remote;
                        attest.on_connected(&mut s);
                        s.connected = true;
                        s.active_bridge = Some(USB_BRIDGE_ID.into());
                        s.session_id = Some(USB_SESSION_ID.into());
                        s.axes = tel.axes;
                        s.triggers = tel.triggers;
                        s.held = tel.held.clone();
                        s.headset = tel.slots[0].headset;
                        s.mic_on = tel.slots[0].mic_on;
                        s.charging = tel.charging;
                        s.fallback_xinput = tel.fallback_xinput;
                        s.dual_usb_active = tel.dual_usb_active;
                        s.slots_swapped = tel.slots_swapped;
                        s.tandem_mode = tel.tandem_mode;
                        s.active_remote_slot = tel.active_remote_slot;
                        s.slots = tel.slots;
                        let any_ready = tel.ready || tel.slots[0].ready || tel.slots[1].ready;
                        s.status = status_for_mode(AdapterMode::Remote, any_ready);
                        s.hardware = HardwareState {
                            running: true,
                            version: Some(format!("USB Remote v{}", tel.proto_ver)),
                            message: if any_ready {
                                crate::i18n::t("network.ctrl_connected").into()
                            } else {
                                crate::i18n::t("network.ctrl_waiting").into()
                            },
                            controllers: build_controller_list(
                                &tel.slots,
                                tel.active_remote_slot,
                                &tel.held,
                            ),
                            network_blocked: false,
                        };
                    }

                    // Drive active profile engine directly at 100Hz (Active Profile Radio Model)
                    attest.poll_usb_and_verify(&state, &conn, &gp_conn);
                    let (active_profile, ent_ctx) = {
                        let s = state.lock().unwrap();
                        (
                            s.active_profile,
                            crate::commercial_plugins::EntitlementContext {
                                official_adapter_verified: s.official_adapter_verified,
                                official_adapter_mac: s.official_adapter_mac.clone(),
                                official_adapter_batch_id: s.official_adapter_batch_id.clone(),
                                paid_license_token: None,
                            },
                        )
                    };
                    if active_profile == crate::commercial_plugins::ActiveProfile::PresenterPro {
                        crate::presenter::tick_timer();
                    }
                    if tel.ready {
                        let mapping_held = match &dictation {
                            Some(d) => d.filter_mapping_held(&tel.held),
                            None => tel.held.clone(),
                        };
                        match active_profile {
                            crate::commercial_plugins::ActiveProfile::BasicRemote => {
                                crate::mapping::input(
                                    USB_SESSION_ID,
                                    CONTROLLER_ID,
                                    &mapping_held,
                                    Some(tel.axes),
                                    Some(tel.triggers),
                                    voice_active,
                                );
                            }
                            crate::commercial_plugins::ActiveProfile::PresenterPro => {
                                let passthrough = crate::presenter::process_overlay_input(
                                    &mapping_held,
                                    Some(tel.axes),
                                    &ent_ctx,
                                );
                                let triggers = if crate::presenter::is_laser_active() {
                                    // Suppress L2 acceleration while aiming the red laser dot.
                                    [0, tel.triggers[1]]
                                } else {
                                    tel.triggers
                                };
                                crate::mapping::input(
                                    USB_SESSION_ID,
                                    CONTROLLER_ID,
                                    &passthrough,
                                    Some(tel.axes),
                                    Some(triggers),
                                    voice_active,
                                );
                            }
                            crate::commercial_plugins::ActiveProfile::ObsDeckPro => {
                                crate::mapping::release();
                                crate::presenter::release();
                            }
                        }
                    } else {
                        crate::mapping::release();
                        crate::presenter::release();
                    }

                    // Flush any hardware HID keyboard/mouse commands produced by mapping::input immediately
                    if let Some(remote) = &conn {
                        let mut deferred = Vec::new();
                        while let Ok(cmd) = commands.try_recv() {
                            match cmd {
                                Command::HidKeyboard { modifiers, keys } => {
                                    let _ = remote.send_hid_keyboard(modifiers, keys);
                                }
                                Command::HidMouse {
                                    buttons,
                                    dx,
                                    dy,
                                    wheel,
                                    pan,
                                } => {
                                    let _ = remote.send_hid_mouse(buttons, dx, dy, wheel, pan);
                                }
                                other => deferred.push(other),
                            }
                        }
                        if !deferred.is_empty() {
                            for other in deferred {
                                // Re-queue non-HID commands via desktop sender if needed
                                let _ = crate::desktop::requeue_command(other);
                            }
                        }
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    log::warn!("Remote HID read error (device disconnected?): {err}");
                    if let Some((rec_id, rec, is_streaming)) = active_rec.take() {
                        drop(rec);
                        if let Some(d) = &dictation {
                            if is_streaming {
                                d.discard(&rec_id);
                            } else {
                                d.recording_cancelled(&rec_id);
                            }
                        }
                    }
                    conn = None;
                    let mode = wave_adapter::detect_mode(&mut api);
                    if mode.is_gamepad() {
                        restore.observe(mode, Instant::now());
                    }
                    clear_remote_session(&state, mode);
                }
            }
            continue;
        }

        // 3. Not in Remote mode: poll USB adapter presence every 300ms
        if last_poll.elapsed() >= Duration::from_millis(300) {
            last_poll = Instant::now();
            let mode = wave_adapter::detect_mode(&mut api);
            if restore.observe(mode, last_poll) {
                restore_pending = true;
                continue;
            }
            if mode == AdapterMode::Remote {
                gp_conn = None;
                // Adapter is already in Remote mode (e.g. Companion restarted) -> attach automatically
                if let Ok(Some(remote)) = RemoteConnection::open(&mut api) {
                    let fw_ver = remote
                        .read_telemetry()
                        .ok()
                        .and_then(|t| t.firmware_version);
                    conn = Some(remote);
                    restore.on_remote_attached();
                    crate::desktop::set_hardware_hid_active(true);
                    prev_buttons = 0;
                    {
                        let mut s = state.lock().unwrap();
                        s.adapter_mode = AdapterMode::Remote;
                        s.switching_mode = false;
                        s.connected = true;
                        s.active_bridge = Some(USB_BRIDGE_ID.into());
                        s.session_id = Some(USB_SESSION_ID.into());
                        if fw_ver.is_some() {
                            s.firmware_version = fw_ver;
                        }
                        s.status = status_for_mode(AdapterMode::Remote, false);
                    }
                    sync_profiles_into_state(&state, &conn, &mut gp_conn, &mut api);
                    attest.poll_usb_and_verify(&state, &conn, &gp_conn);
                    continue;
                }
            }
            if !mode.is_gamepad() || gp_conn.as_ref().is_some_and(|g| g.mode() != mode) {
                gp_conn = None;
            }
            let mut s = state.lock().unwrap();
            if s.adapter_mode != mode {
                s.adapter_mode = mode;
                s.status = status_for_mode(mode, false);
                if mode == AdapterMode::Disconnected {
                    attest.on_disconnected(&mut s);
                } else {
                    attest.on_connected(&mut s);
                }
                if !mode.is_gamepad() {
                    s.firmware_version = None;
                    s.hardware = HardwareState::default();
                    s.headset = false;
                    s.mic_on = false;
                    s.charging = false;
                    s.dual_usb_active = false;
                    s.slots_swapped = false;
                    s.tandem_mode = false;
                    s.active_remote_slot = 0;
                    s.slots = [wave_adapter::SlotTelemetry::default(); 2];
                    s.profiles_loaded = false;
                    s.profile_feedback.clear();
                    s.profile_feedback_is_error = false;
                }
            }
            let need_profile_sync = mode.is_gamepad() && !s.profiles_loaded;
            drop(s);

            if mode.is_gamepad() && last_gp_tel.elapsed() >= Duration::from_secs(1) {
                last_gp_tel = Instant::now();
                if gp_conn.is_none() {
                    if let Ok(Some(gp)) = GamepadConnection::open(&mut api, mode) {
                        gp_conn = Some(gp);
                    }
                }
                if let Some(gp) = &gp_conn {
                    match gp.read_telemetry() {
                        Ok(tel) => {
                            let mut s = state.lock().unwrap();
                            s.headset = tel.headset;
                            s.mic_on = tel.mic_on;
                            s.charging = tel.charging;
                            s.dual_usb_active = tel.dual_usb_active;
                            s.slots_swapped = tel.slots_swapped;
                            s.tandem_mode = tel.tandem_mode;
                            s.active_remote_slot = tel.active_remote_slot;
                            s.slots = tel.slots;
                            if tel.firmware_version.is_some() {
                                s.firmware_version = tel.firmware_version;
                            }
                            let any_ready = tel.ready || tel.slots[0].ready || tel.slots[1].ready;
                            s.hardware = HardwareState {
                                running: true,
                                version: Some("USB Gamepad".into()),
                                message: if any_ready {
                                    "手柄已通过无线连接".into()
                                } else {
                                    "等待手柄连接".into()
                                },
                                controllers: build_controller_list(
                                    &tel.slots,
                                    tel.active_remote_slot,
                                    &[],
                                ),
                                network_blocked: false,
                            };
                            drop(s);
                            if need_profile_sync {
                                sync_profiles_into_state(&state, &conn, &mut gp_conn, &mut api);
                            }
                            attest.poll_usb_and_verify(&state, &conn, &gp_conn);
                        }
                        Err(_) => {
                            // Device may have unplugged or switched; drop handle so next poll re-opens cleanly
                            gp_conn = None;
                        }
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_remote_once_per_attachment_when_preferred() {
        let now = Instant::now();
        let mut restore = ModeRestore::default();
        assert!(!restore.observe(AdapterMode::GamepadDs4, now));

        restore.prefer_remote = true;
        assert!(restore.observe(AdapterMode::GamepadDs4, now));
        assert!(!restore.observe(AdapterMode::GamepadDs4, now));
        assert!(!restore.observe(AdapterMode::Disconnected, now));
        assert!(!restore.observe(AdapterMode::GamepadDs4, now + Duration::from_millis(500)));

        let unplugged = now + Duration::from_secs(1);
        assert!(!restore.observe(AdapterMode::Disconnected, unplugged));
        let reconnected = unplugged + Duration::from_secs(2);
        assert!(!restore.observe(AdapterMode::Disconnected, reconnected));
        assert!(restore.observe(AdapterMode::GamepadXInput, reconnected));
    }

    #[test]
    fn hardware_remote_to_gamepad_switch_updates_preference_without_bouncing() {
        let now = Instant::now();
        let mut restore = ModeRestore {
            prefer_remote: true,
            attempted: true,
            in_remote_session: true,
            disconnected_since: None,
        };

        // Brief (<2s) USB re-enumeration from L1+R1+Menu switching Remote -> Gamepad
        assert!(!restore.observe(AdapterMode::Disconnected, now));
        assert!(!restore.observe(AdapterMode::GamepadDs4, now + Duration::from_millis(350)));
        assert!(!restore.prefer_remote);
        assert!(!restore.in_remote_session);

        // Contrast: physical unplug >= 2s in Remote mode should restore Remote on replug
        let mut unplug = ModeRestore {
            prefer_remote: true,
            attempted: true,
            in_remote_session: true,
            disconnected_since: None,
        };
        assert!(!unplug.observe(AdapterMode::Disconnected, now));
        assert!(!unplug.observe(AdapterMode::Disconnected, now + Duration::from_secs(2)));
        assert!(unplug.observe(AdapterMode::GamepadXInput, now + Duration::from_secs(3)));
    }
}
