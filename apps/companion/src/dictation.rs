use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use tokio::sync::watch;

use crate::{asr, desktop, network::ReceivedRecording, obsidian};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VoiceIntent {
    #[default]
    Auto,
    ObsidianDaily,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeliveryTarget {
    #[default]
    Paste,
    Obsidian,
}

#[derive(Clone, PartialEq)]
pub enum Phase {
    Working,
    Error(String),
    Ready,
}

#[derive(Clone, PartialEq)]
pub struct Draft {
    recording: ReceivedRecording,
    controller: String,
    bridge: String,
    target: Option<desktop::Target>,
    pub intent: VoiceIntent,
    pub delivery: DeliveryTarget,
    manual_delivery: bool,
    pub phase: Phase,
    pub text: String,
}

impl Draft {
    pub fn id(&self) -> &str {
        &self.recording.id
    }

    pub fn target_name(&self) -> Option<&str> {
        self.target.as_ref().map(|target| target.name.as_str())
    }
}

#[derive(Clone)]
struct Job {
    recording: ReceivedRecording,
    target: asr::Target,
    language: String,
}

#[derive(Clone, Copy)]
enum Action {
    Confirm,
    Discard,
    ToggleDelivery,
}

#[derive(Clone)]
struct RecordingContext {
    id: String,
    target: Option<desktop::Target>,
    intent: VoiceIntent,
    focus_editable: Option<bool>,
}

#[derive(Default)]
struct State {
    recording: Option<RecordingContext>,
    draft: Option<Draft>,
    notice: String,
    action: Option<Action>,
    paste_deadline: Option<Instant>,
    obsidian_writing: bool,
    obsidian_result: Option<(String, Result<String, String>)>,
    rumble_pending: bool,
}

pub struct DesktopUpdate {
    pub draft: Option<Draft>,
    pub notice: String,
    pub rumble: bool,
}

struct Inner {
    state: State,
    target: asr::Target,
    language: String,
}

#[derive(Clone)]
pub struct Dictation {
    inner: Arc<Mutex<Inner>>,
    jobs: watch::Sender<Option<Job>>,
}

impl Dictation {
    pub fn start(target: asr::Target, language: String) -> Self {
        let inner = Arc::new(Mutex::new(Inner {
            state: State::default(),
            target,
            language,
        }));
        let (jobs, mut queue) = watch::channel::<Option<Job>>(None);
        let shared = Arc::downgrade(&inner);
        std::thread::spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    if let Some(inner) = shared.upgrade() {
                        inner.lock().unwrap().state.notice =
                            crate::i18n::tf("dictation.err_start", &[("err", &error.to_string())]);
                    }
                    return;
                }
            };
            let model = std::env::var("WAVE_ASR_MODEL")
                .ok()
                .filter(|id| !id.is_empty());
            runtime.block_on(async move {
                while queue.changed().await.is_ok() {
                    let job = queue.borrow_and_update().clone();
                    let Some(job) = job else { continue };
                    let mut replacement = queue.clone();
                    let result = tokio::select! {
                        biased;
                        _ = replacement.changed() => continue,
                        result = asr::transcribe(
                            &job.target,
                            model.as_deref(),
                            &job.language,
                            &job.recording.path,
                        ) => result,
                    };
                    let Some(inner) = shared.upgrade() else { break };
                    let mut inner = inner.lock().unwrap();
                    let Some(draft) = inner.state.draft.as_mut() else {
                        continue;
                    };
                    if draft.id() != job.recording.id {
                        continue;
                    }
                    match result {
                        Ok(text) => {
                            crate::statistics::update(|stats| stats.success += 1);
                            draft.text = text;
                            draft.phase = Phase::Ready;
                        }
                        Err(error) => {
                            crate::statistics::update(|stats| stats.failure += 1);
                            draft.phase = Phase::Error(format!("{error:#}"));
                        }
                    }
                }
            });
        });
        Self { inner, jobs }
    }

    pub fn provider(&self, provider: String) {
        self.inner.lock().unwrap().target.provider = provider;
    }

    pub fn endpoint(&self, endpoint: String) {
        self.inner.lock().unwrap().target.endpoint = endpoint;
    }

    pub fn model(&self, model: String) {
        self.inner.lock().unwrap().target.model = model;
    }

    pub fn api_key(&self, api_key: String) {
        self.inner.lock().unwrap().target.api_key = api_key;
    }

    pub fn app_id(&self, app_id: String) {
        self.inner.lock().unwrap().target.app_id = app_id;
    }

    #[cfg(test)]
    pub fn language(&self, language: String) {
        self.inner.lock().unwrap().language = language;
    }

    pub fn uses_voxtmini(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.inner.lock().unwrap().target.provider == asr::VOXTMINI_ID
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    pub fn uses_streaming(&self) -> bool {
        asr::provider_by_id(&self.inner.lock().unwrap().target.provider).is_streaming()
    }

    /// Open a real-time WebSocket streaming ASR session immediately on PTT press.
    /// Returns an unbounded sender for 16 kHz mono PCM16 chunks; dropping the
    /// sender signals end-of-speech and finalizes the transcript.
    pub fn start_streaming(
        &self,
        id: String,
        controller: String,
        bridge: String,
        intent: VoiceIntent,
        focus_editable: Option<bool>,
    ) -> Option<tokio::sync::mpsc::UnboundedSender<Vec<u8>>> {
        let frontmost = desktop::frontmost_target();
        let obsidian_enabled = obsidian::load_config().enabled;
        let delivery = resolve_delivery(intent, focus_editable, &frontmost, obsidian_enabled);
        let (target, language) = {
            let mut inner = self.inner.lock().unwrap();
            if inner.state.draft.is_some() {
                inner.state.notice = crate::i18n::t("dictation.notice_pending_draft").into();
                return None;
            }
            inner.state.notice.clear();
            inner.state.draft = Some(Draft {
                recording: ReceivedRecording {
                    id: id.clone(),
                    path: std::path::PathBuf::new(),
                    seconds: 0.0,
                },
                controller,
                bridge,
                target: frontmost,
                intent,
                delivery,
                manual_delivery: false,
                phase: Phase::Working,
                text: String::new(),
            });
            (inner.target.clone(), inner.language.clone())
        };

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let shared = Arc::downgrade(&self.inner);
        std::thread::spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(error) => {
                    if let Some(inner) = shared.upgrade() {
                        let mut guard = inner.lock().unwrap();
                        if let Some(draft) = guard.state.draft.as_mut()
                            && draft.id() == id
                        {
                            draft.phase = Phase::Error(crate::i18n::tf(
                                "dictation.err_start_stream",
                                &[("err", &error.to_string())],
                            ));
                        }
                    }
                    return;
                }
            };
            let shared_partial = shared.clone();
            let id_partial = id.clone();
            let result = runtime.block_on(crate::asr_stream::run_stream(
                &target,
                &language,
                rx,
                move |partial| {
                    if let Some(inner) = shared_partial.upgrade() {
                        let mut guard = inner.lock().unwrap();
                        if let Some(draft) = guard.state.draft.as_mut()
                            && draft.id() == id_partial
                            && draft.phase == Phase::Working
                        {
                            draft.text = partial;
                        }
                    }
                },
            ));
            let Some(inner) = shared.upgrade() else {
                return;
            };
            let mut guard = inner.lock().unwrap();
            let Some(draft) = guard.state.draft.as_mut() else {
                return;
            };
            if draft.id() != id {
                return;
            }
            match result {
                Ok(text) if !text.trim().is_empty() => {
                    crate::statistics::update(|stats| stats.success += 1);
                    draft.text = text;
                    draft.phase = Phase::Ready;
                }
                Ok(_) => {
                    crate::statistics::update(|stats| stats.failure += 1);
                    draft.phase = Phase::Error(crate::i18n::t("asr.err_no_speech").into());
                }
                Err(error) => {
                    crate::statistics::update(|stats| stats.failure += 1);
                    draft.phase = Phase::Error(format!("{error:#}"));
                }
            }
        });
        Some(tx)
    }

    /// Attach the locally saved WAV file to an active streaming draft so Retry works.
    pub fn attach_recording_path(&self, id: &str, recording: ReceivedRecording) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(draft) = inner.state.draft.as_mut()
            && draft.id() == id
        {
            draft.recording = recording;
        }
    }

    pub fn receive_external_text(
        &self,
        id: String,
        text: String,
        controller: String,
        bridge: String,
    ) {
        let obsidian_enabled = obsidian::load_config().enabled;
        let mut inner = self.inner.lock().unwrap();
        let rec = inner
            .state
            .recording
            .take()
            .filter(|pending| pending.id == id);
        let (target, intent, focus_editable) = match rec {
            Some(ctx) => (ctx.target, ctx.intent, ctx.focus_editable),
            None => (None, VoiceIntent::Auto, None),
        };
        if inner.state.draft.is_some() {
            log::warn!("receive_external_text ignored ({id}): pending draft already exists");
            inner.state.notice = crate::i18n::t("dictation.notice_pending_draft").into();
            return;
        }
        let delivery = resolve_delivery(intent, focus_editable, &target, obsidian_enabled);
        log::info!(
            "receive_external_text accepted ({id}): delivery={delivery:?}, intent={intent:?}, focus_editable={focus_editable:?}, target={:?}",
            target.as_ref().map(|t| t.name.as_str())
        );
        crate::statistics::update(|stats| {
            stats.received += 1;
            stats.success += 1;
        });
        inner.state.notice.clear();
        inner.state.draft = Some(Draft {
            recording: ReceivedRecording {
                id,
                path: std::path::PathBuf::new(),
                seconds: 0.0,
            },
            controller,
            bridge,
            target,
            intent,
            delivery,
            manual_delivery: false,
            phase: Phase::Ready,
            text,
        });
    }

    pub fn receive_external_error(
        &self,
        id: String,
        error: String,
        controller: String,
        bridge: String,
    ) {
        let obsidian_enabled = obsidian::load_config().enabled;
        let mut inner = self.inner.lock().unwrap();
        let rec = inner
            .state
            .recording
            .take()
            .filter(|pending| pending.id == id);
        let (target, intent, focus_editable) = match rec {
            Some(ctx) => (ctx.target, ctx.intent, ctx.focus_editable),
            None => (None, VoiceIntent::Auto, None),
        };
        let delivery = resolve_delivery(intent, focus_editable, &target, obsidian_enabled);
        crate::statistics::update(|stats| stats.failure += 1);
        inner.state.notice.clear();
        inner.state.draft = Some(Draft {
            recording: ReceivedRecording {
                id,
                path: std::path::PathBuf::new(),
                seconds: 0.0,
            },
            controller,
            bridge,
            target,
            intent,
            delivery,
            manual_delivery: false,
            phase: Phase::Error(error),
            text: String::new(),
        });
    }

    pub fn recording_started(&self, id: String, intent: VoiceIntent) {
        self.inner.lock().unwrap().state.recording = Some(RecordingContext {
            id,
            target: desktop::frontmost_target(),
            intent,
            focus_editable: None,
        });
    }

    pub fn set_recording_focus(&self, id: &str, focus_editable: Option<bool>) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(rec) = inner.state.recording.as_mut()
            && rec.id == id
        {
            rec.focus_editable = focus_editable;
        }
    }

    pub fn recording_cancelled(&self, id: &str) {
        let mut inner = self.inner.lock().unwrap();
        if inner
            .state
            .recording
            .as_ref()
            .is_some_and(|pending| pending.id == id)
        {
            inner.state.recording = None;
        }
    }

    pub fn received(&self, recording: ReceivedRecording, controller: String, bridge: String) {
        let obsidian_enabled = obsidian::load_config().enabled;
        let mut inner = self.inner.lock().unwrap();
        let rec = inner
            .state
            .recording
            .take()
            .filter(|pending| pending.id == recording.id);
        let Some(ctx) = rec else { return };
        if let Some(draft) = &inner.state.draft {
            if draft.id() != recording.id {
                inner.state.notice = crate::i18n::t("dictation.notice_pending_saved").into();
            }
            return;
        }
        let delivery = resolve_delivery(
            ctx.intent,
            ctx.focus_editable,
            &ctx.target,
            obsidian_enabled,
        );
        inner.state.notice.clear();
        inner.state.draft = Some(Draft {
            recording: recording.clone(),
            controller,
            bridge,
            target: ctx.target,
            intent: ctx.intent,
            delivery,
            manual_delivery: false,
            phase: Phase::Working,
            text: String::new(),
        });
        self.submit(&mut inner, recording);
    }

    fn submit(&self, inner: &mut Inner, recording: ReceivedRecording) {
        if self
            .jobs
            .send(Some(Job {
                recording,
                target: inner.target.clone(),
                language: inner.language.clone(),
            }))
            .is_err()
            && let Some(draft) = inner.state.draft.as_mut()
        {
            draft.phase = Phase::Error(crate::i18n::t("dictation.err_stopped").into());
        }
    }

    pub fn retry(&self, id: &str) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(draft) = inner.state.draft.as_mut().filter(|draft| draft.id() == id)
            && matches!(draft.phase, Phase::Error(_))
        {
            draft.phase = Phase::Working;
            let recording = draft.recording.clone();
            inner.state.notice.clear();
            self.submit(&mut inner, recording);
        }
    }

    #[allow(dead_code)]
    pub fn copy(&self, id: &str) {
        let mut inner = self.inner.lock().unwrap();
        let Some(draft) = inner.state.draft.as_ref().filter(|draft| draft.id() == id) else {
            return;
        };
        if draft.phase == Phase::Ready && !draft.text.trim().is_empty() {
            inner.state.notice = match desktop::copy(&draft.text) {
                Ok(()) => crate::i18n::t("dictation.notice_copied").into(),
                Err(error) => error.to_string(),
            };
        }
    }

    pub fn confirm(&self, id: &str) {
        let mut state = self.inner.lock().unwrap();
        if state
            .state
            .draft
            .as_ref()
            .is_some_and(|draft| draft.id() == id && draft.phase == Phase::Ready)
            && state.state.paste_deadline.is_none()
            && !state.state.obsidian_writing
        {
            state.state.action = Some(Action::Confirm);
        }
    }

    pub fn toggle_delivery(&self, id: &str) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(draft) = inner.state.draft.as_mut().filter(|d| d.id() == id) {
            draft.delivery = match draft.delivery {
                DeliveryTarget::Paste => DeliveryTarget::Obsidian,
                DeliveryTarget::Obsidian => DeliveryTarget::Paste,
            };
            draft.manual_delivery = true;
        }
    }

    pub fn discard(&self, id: &str) {
        let mut inner = self.inner.lock().unwrap();
        if inner
            .state
            .draft
            .as_ref()
            .is_some_and(|draft| draft.id() == id)
        {
            inner
                .state
                .clear_draft(crate::i18n::t("dictation.notice_discarded"));
            let _ = self.jobs.send(None);
        }
    }

    pub fn mapping_blocked(&self) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.state.action.is_some()
            || inner.state.paste_deadline.is_some()
            || inner.state.obsidian_writing
    }

    /// Filter out buttons owned by the dictation overlay (A/B/Y) so D-pad,
    /// sticks, and X (left-click) remain usable in the target editor.
    pub fn filter_mapping_held(&self, held: &[String]) -> Vec<String> {
        let inner = self.inner.lock().unwrap();
        if inner.state.draft.is_none() {
            return held.to_vec();
        }
        held.iter()
            .filter(|b| {
                let lower = b.to_ascii_lowercase();
                !matches!(lower.as_str(), "a" | "b" | "y")
            })
            .cloned()
            .collect()
    }

    pub fn controller_input(&self, bridge: &str, controller: &str, pressed: &[String]) {
        let mut inner = self.inner.lock().unwrap();
        let state = &mut inner.state;
        if state.action.is_some() || state.paste_deadline.is_some() || state.obsidian_writing {
            return;
        }
        let Some(draft) = state
            .draft
            .as_ref()
            .filter(|draft| draft.bridge == bridge && draft.controller == controller)
        else {
            return;
        };
        if pressed.iter().any(|name| name.eq_ignore_ascii_case("b")) {
            state.action = Some(Action::Discard);
        } else if pressed.iter().any(|name| name.eq_ignore_ascii_case("y")) {
            state.action = Some(Action::ToggleDelivery);
        } else if draft.phase == Phase::Ready
            && pressed.iter().any(|name| name.eq_ignore_ascii_case("a"))
        {
            state.action = Some(Action::Confirm);
        }
    }

    pub fn update_desktop(&self, active_bridge: Option<&str>) -> DesktopUpdate {
        let mut inner = self.inner.lock().unwrap();
        let state = &mut inner.state;
        if let Some((done_id, result)) = state.obsidian_result.take() {
            state.obsidian_writing = false;
            if state.draft.as_ref().is_some_and(|d| d.id() == done_id) {
                match result {
                    Ok(vault_name) => {
                        state.clear_draft(&crate::i18n::tf(
                            "dictation.notice_obsidian_appended",
                            &[("vault", &vault_name)],
                        ));
                        state.rumble_pending = true;
                    }
                    Err(err) => {
                        state.notice =
                            crate::i18n::tf("dictation.err_obsidian_append", &[("err", &err)]);
                    }
                }
            }
        }

        let connected = state
            .draft
            .as_ref()
            .is_some_and(|draft| Some(draft.bridge.as_str()) == active_bridge);
        if let Some(action) = state.action.take() {
            match action {
                Action::Discard => {
                    state.clear_draft(crate::i18n::t("dictation.notice_discarded"));
                    let _ = self.jobs.send(None);
                }
                Action::ToggleDelivery => {
                    if let Some(draft) = state.draft.as_mut() {
                        draft.delivery = match draft.delivery {
                            DeliveryTarget::Paste => DeliveryTarget::Obsidian,
                            DeliveryTarget::Obsidian => DeliveryTarget::Paste,
                        };
                        draft.manual_delivery = true;
                    }
                }
                Action::Confirm => {
                    let is_obsidian = state
                        .draft
                        .as_ref()
                        .is_some_and(|d| d.delivery == DeliveryTarget::Obsidian);
                    if is_obsidian {
                        if let Some(draft) = state.draft.as_ref() {
                            if draft.text.trim().is_empty() {
                                state.notice = crate::i18n::t("dictation.err_empty_draft").into();
                            } else {
                                let id = draft.id().to_owned();
                                let text = draft.text.clone();
                                let cfg = obsidian::load_config();
                                state.obsidian_writing = true;
                                state.notice =
                                    crate::i18n::t("dictation.notice_obsidian_writing").into();
                                let shared = Arc::downgrade(&self.inner);
                                std::thread::spawn(move || {
                                    let res = obsidian::append_daily(&cfg, &text)
                                        .map_err(|e| format!("{e:#}"));
                                    if let Some(inner) = shared.upgrade() {
                                        inner.lock().unwrap().state.obsidian_result =
                                            Some((id, res));
                                    }
                                });
                            }
                        }
                    } else if connected {
                        // Re-check if the frontmost app lost editable focus after ASR finished,
                        // unless the user explicitly toggled the delivery target via Y / button,
                        // or the target is a known custom-drawn editor/terminal.
                        let obsidian_enabled = obsidian::load_config().enabled;
                        let allow_fallback = obsidian_enabled
                            && state.draft.as_ref().is_some_and(|d| {
                                !d.manual_delivery
                                    && !d.target.as_ref().is_some_and(|t| {
                                        t.is_companion() || obsidian::is_known_editable_app(&t.name)
                                    })
                            });
                        let fallback_to_obsidian = allow_fallback
                            && state.draft.as_ref().is_some_and(|d| d.target.is_none());
                        #[cfg(target_os = "macos")]
                        let fallback_to_obsidian = fallback_to_obsidian
                            || (allow_fallback
                                && crate::voxtmini::check_focus().is_some_and(|f| {
                                    !f.editable && !obsidian::is_known_editable_app(&f.app)
                                }));
                        if fallback_to_obsidian {
                            if let Some(draft) = state.draft.as_mut() {
                                draft.delivery = DeliveryTarget::Obsidian;
                                let id = draft.id().to_owned();
                                let text = draft.text.clone();
                                let cfg = obsidian::load_config();
                                state.obsidian_writing = true;
                                state.notice =
                                    crate::i18n::t("dictation.notice_obsidian_writing").into();
                                let shared = Arc::downgrade(&self.inner);
                                std::thread::spawn(move || {
                                    let res = obsidian::append_daily(&cfg, &text)
                                        .map_err(|e| format!("{e:#}"));
                                    if let Some(inner) = shared.upgrade() {
                                        inner.lock().unwrap().state.obsidian_result =
                                            Some((id, res));
                                    }
                                });
                            }
                        } else if let Err(error) = state.prepare_paste() {
                            state.notice = error.to_string();
                        }
                    } else {
                        state.notice = crate::i18n::t("dictation.notice_reconnect_bridge").into();
                    }
                }
            }
        }
        if let Some(deadline) = state.paste_deadline {
            let result = if connected {
                state.try_paste(deadline)
            } else {
                Err(anyhow::anyhow!(
                    "{}",
                    crate::i18n::t("dictation.err_bridge_disconnected")
                ))
            };
            match result {
                Ok(true) => state.clear_draft(crate::i18n::t("dictation.notice_paste_sent")),
                Ok(false) => {}
                Err(error) => {
                    state.paste_deadline = None;
                    state.notice = error.to_string();
                }
            }
        }
        let rumble = state.rumble_pending;
        state.rumble_pending = false;
        DesktopUpdate {
            draft: state.draft.clone(),
            notice: state.notice.clone(),
            rumble,
        }
    }
}

fn resolve_delivery(
    intent: VoiceIntent,
    focus_editable: Option<bool>,
    target: &Option<desktop::Target>,
    obsidian_enabled: bool,
) -> DeliveryTarget {
    if intent == VoiceIntent::ObsidianDaily {
        return DeliveryTarget::Obsidian;
    }
    if target
        .as_ref()
        .is_some_and(|t| t.is_companion() || obsidian::is_known_editable_app(&t.name))
    {
        return DeliveryTarget::Paste;
    }
    if obsidian_enabled && (focus_editable == Some(false) || target.is_none()) {
        return DeliveryTarget::Obsidian;
    }
    DeliveryTarget::Paste
}

impl State {
    fn clear_draft(&mut self, notice: &str) {
        self.draft = None;
        self.action = None;
        self.paste_deadline = None;
        self.obsidian_writing = false;
        self.obsidian_result = None;
        self.notice = notice.into();
    }

    fn prepare_paste(&mut self) -> anyhow::Result<()> {
        use anyhow::{Context, ensure};
        let draft = self
            .draft
            .as_ref()
            .with_context(|| crate::i18n::t("dictation.err_no_draft").to_string())?;
        ensure!(
            !draft.text.trim().is_empty(),
            "{}",
            crate::i18n::t("dictation.err_empty_draft")
        );
        draft
            .target
            .as_ref()
            .with_context(|| crate::i18n::t("dictation.err_no_target_app").to_string())?
            .prepare()?;
        self.paste_deadline = Some(Instant::now() + Duration::from_secs(1));
        Ok(())
    }

    fn try_paste(&self, deadline: Instant) -> anyhow::Result<bool> {
        let draft = self.draft.as_ref().unwrap();
        let target = draft.target.as_ref().unwrap();
        anyhow::ensure!(
            Instant::now() <= deadline,
            "{}",
            crate::i18n::tf("dictation.err_switch_app", &[("app", &target.name)])
        );
        target.paste_if_frontmost(&draft.text)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn focused_plugin_composer_stays_a_paste_target_when_external_focus_check_disagrees() {
        let target = Some(desktop::Target::companion_test_target());
        assert_eq!(
            resolve_delivery(VoiceIntent::Auto, Some(false), &target, true),
            DeliveryTarget::Paste,
        );
        assert_eq!(
            resolve_delivery(VoiceIntent::ObsidianDaily, Some(true), &target, true),
            DeliveryTarget::Obsidian,
        );
        assert_eq!(
            resolve_delivery(VoiceIntent::Auto, Some(false), &None, true),
            DeliveryTarget::Obsidian,
        );
    }

    #[test]
    fn only_originating_controller_can_discard_and_failed_paste_keeps_draft() {
        let (jobs, _queue) = watch::channel(None);
        let dictation = Dictation {
            inner: Arc::new(Mutex::new(Inner {
                state: State {
                    draft: Some(Draft {
                        recording: ReceivedRecording {
                            id: "recording".into(),
                            path: PathBuf::new(),
                            seconds: 1.0,
                        },
                        controller: "c0".into(),
                        bridge: "bridge".into(),
                        target: None,
                        intent: VoiceIntent::Auto,
                        delivery: DeliveryTarget::Paste,
                        manual_delivery: false,
                        phase: Phase::Ready,
                        text: "测试".into(),
                    }),
                    ..State::default()
                },
                target: asr::Target {
                    provider: "custom".into(),
                    endpoint: "http://127.0.0.1:58078".into(),
                    model: "whisper-1".into(),
                    api_key: String::new(),
                    app_id: String::new(),
                },
                language: "zh".into(),
            })),
            jobs,
        };

        dictation.controller_input("other bridge", "c0", &["b".into()]);
        dictation.controller_input("bridge", "c1", &["b".into()]);
        assert!(dictation.update_desktop(Some("bridge")).draft.is_some());

        dictation.controller_input("bridge", "c0", &["a".into()]);
        let upd = dictation.update_desktop(None);
        assert_eq!(upd.draft.unwrap().text, "测试");
        assert!(upd.notice.contains("reconnect") || upd.notice.contains("重新连接"));

        // Toggle delivery via Y button and verify it switches to Obsidian
        dictation.controller_input("bridge", "c0", &["y".into()]);
        let upd = dictation.update_desktop(Some("bridge"));
        assert_eq!(upd.draft.unwrap().delivery, DeliveryTarget::Obsidian);

        // Toggle back to Paste
        dictation.controller_input("bridge", "c0", &["y".into()]);
        let upd = dictation.update_desktop(Some("bridge"));
        assert_eq!(upd.draft.unwrap().delivery, DeliveryTarget::Paste);

        dictation.controller_input("bridge", "c0", &["b".into()]);
        assert!(dictation.update_desktop(Some("bridge")).draft.is_none());
    }

    #[test]
    fn retry_uses_the_original_recording_and_updated_settings() {
        let (jobs, queue) = watch::channel(None);
        let dictation = Dictation {
            inner: Arc::new(Mutex::new(Inner {
                state: State {
                    recording: Some(RecordingContext {
                        id: "recording".into(),
                        target: None,
                        intent: VoiceIntent::Auto,
                        focus_editable: Some(true),
                    }),
                    ..State::default()
                },
                target: asr::Target {
                    provider: "custom".into(),
                    endpoint: "http://127.0.0.1:58078".into(),
                    model: "whisper-1".into(),
                    api_key: String::new(),
                    app_id: String::new(),
                },
                language: "zh".into(),
            })),
            jobs,
        };
        let recording = ReceivedRecording {
            id: "recording".into(),
            path: PathBuf::from("test.ogg"),
            seconds: 1.0,
        };
        dictation.received(recording.clone(), "c0".into(), "bridge".into());
        assert_eq!(
            queue.borrow().as_ref().unwrap().target.endpoint,
            "http://127.0.0.1:58078"
        );

        dictation
            .inner
            .lock()
            .unwrap()
            .state
            .draft
            .as_mut()
            .unwrap()
            .phase = Phase::Error("旧端口无法连接".into());
        dictation.endpoint("http://127.0.0.1:61234".into());
        dictation.language(String::new());
        dictation.retry("recording");

        let job = queue.borrow();
        let job = job.as_ref().unwrap();
        assert_eq!(job.recording.id, recording.id);
        assert_eq!(job.recording.path, recording.path);
        assert_eq!(job.target.endpoint, "http://127.0.0.1:61234");
        assert!(job.language.is_empty());
    }
}
