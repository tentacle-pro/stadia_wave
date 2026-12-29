use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use flate2::read::GzDecoder;
use nsh_base::{button, dialog};
use nsh_core::element::video;
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use wave_flasher::{
    FirmwareMode, FirmwareTarget, MIN_BATTERY_PERCENT, UsbDeviceState, VerifyReport,
    detect_usb_state, flash_unlocked_controller, prepare_bundled_bundle, verify_oem_controller,
};

use crate::i18n::{self, Locale};
use crate::pages::{INK, MINT, MUTED, control, rule};

const STADIAMEMORIES_FIRMWARE_URL: &str = "https://github.com/StadiaMemories/firmware";
const RECOMMENDED_WIFI_BUILD: u32 = 282_115;
const BATTERY_POLL_INTERVAL: Duration = Duration::from_secs(60);

const VIDEO_STEP1_FILE: &str = "unlock-step1-plug.mp4";
const VIDEO_STEP2_FILE: &str = "unlock-step2-combo.mp4";

const STORAGE_UNLOCK_VOICE_ENABLED: &str = "flasher.unlock_voice.enabled";

const VOICE_STEP1_ZH: &[u8] = include_bytes!("../assets/voice/unlock_step1_zh.wav.gz");
const VOICE_STEP2_ZH: &[u8] = include_bytes!("../assets/voice/unlock_step2_zh.wav.gz");
const VOICE_UNLOCKED_ZH: &[u8] = include_bytes!("../assets/voice/unlock_unlocked_zh.wav.gz");
const VOICE_STEP1_EN: &[u8] = include_bytes!("../assets/voice/unlock_step1_en.wav.gz");
const VOICE_STEP2_EN: &[u8] = include_bytes!("../assets/voice/unlock_step2_en.wav.gz");
const VOICE_UNLOCKED_EN: &[u8] = include_bytes!("../assets/voice/unlock_unlocked_en.wav.gz");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnlockVoiceStage {
    Step1Plug,
    Step2Combo,
    Unlocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnlockVoiceAction {
    None,
    Stop,
    Play(UnlockVoiceStage, Locale),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct UnlockVoiceTracker {
    active: bool,
    saw_unplug: bool,
    stage: Option<UnlockVoiceStage>,
    last_spoken: Option<(UnlockVoiceStage, Locale)>,
}

impl UnlockVoiceTracker {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn current_stage(&self) -> UnlockVoiceStage {
        self.stage.unwrap_or(UnlockVoiceStage::Step1Plug)
    }

    fn mark_spoken(&mut self, stage: UnlockVoiceStage, locale: Locale) {
        self.last_spoken = Some((stage, locale));
    }

    fn sync(
        &mut self,
        in_step2: bool,
        usb: &UsbDeviceState,
        locale: Locale,
        voice_enabled: bool,
    ) -> UnlockVoiceAction {
        if !in_step2 {
            if self.active {
                self.reset();
                return UnlockVoiceAction::Stop;
            }
            return UnlockVoiceAction::None;
        }

        let is_unlocked = matches!(usb, UsbDeviceState::NxpSdp | UsbDeviceState::NxpFlashloader);
        let is_disconnected = matches!(usb, UsbDeviceState::Disconnected);
        let is_oem = matches!(usb, UsbDeviceState::OemController { .. });

        if !self.active {
            self.active = true;
            self.saw_unplug = is_disconnected;
            self.stage = Some(if is_unlocked {
                UnlockVoiceStage::Unlocked
            } else {
                UnlockVoiceStage::Step1Plug
            });
        } else if is_unlocked {
            self.stage = Some(UnlockVoiceStage::Unlocked);
        } else if is_disconnected {
            self.saw_unplug = true;
            self.stage = Some(UnlockVoiceStage::Step1Plug);
        } else if is_oem {
            self.stage = Some(if self.saw_unplug {
                UnlockVoiceStage::Step2Combo
            } else {
                UnlockVoiceStage::Step1Plug
            });
        }

        let cur_stage = self.current_stage();
        if !voice_enabled {
            self.last_spoken = Some((cur_stage, locale));
            return UnlockVoiceAction::None;
        }
        if self.last_spoken != Some((cur_stage, locale)) {
            self.last_spoken = Some((cur_stage, locale));
            return UnlockVoiceAction::Play(cur_stage, locale);
        }
        UnlockVoiceAction::None
    }
}

fn decompress_voice_wav(stage: UnlockVoiceStage, locale: Locale) -> anyhow::Result<Vec<u8>> {
    let gz: &'static [u8] = match (locale, stage) {
        (Locale::ZhHans, UnlockVoiceStage::Step1Plug) => VOICE_STEP1_ZH,
        (Locale::ZhHans, UnlockVoiceStage::Step2Combo) => VOICE_STEP2_ZH,
        (Locale::ZhHans, UnlockVoiceStage::Unlocked) => VOICE_UNLOCKED_ZH,
        (Locale::En, UnlockVoiceStage::Step1Plug) => VOICE_STEP1_EN,
        (Locale::En, UnlockVoiceStage::Step2Combo) => VOICE_STEP2_EN,
        (Locale::En, UnlockVoiceStage::Unlocked) => VOICE_UNLOCKED_EN,
    };
    let mut decoder = GzDecoder::new(gz);
    let mut wav = Vec::new();
    decoder.read_to_end(&mut wav)?;
    Ok(wav)
}

fn play_unlock_voice(stage: UnlockVoiceStage, locale: Locale) {
    match decompress_voice_wav(stage, locale) {
        Ok(wav) => wave_adapter::audio::play_voice_wav(wav),
        Err(err) => log::debug!("play_unlock_voice: decompress failed: {err}"),
    }
}

fn load_voice_enabled() -> bool {
    match Storage::get_item(STORAGE_UNLOCK_VOICE_ENABLED).as_deref() {
        Some("0") | Some("false") => false,
        _ => true,
    }
}

const BUNDLED_WIFI_282115: &[u8] = include_bytes!(
    "../assets/ota.282115.stable-channel.gotham-pvt-a.214f6fe20f7b993046c77a9245c5805b056882dc.bin"
);
const BUNDLED_BT_337784: &[u8] = include_bytes!("../assets/bruce_pvt_a_prod_signed.bin");
const BUNDLED_FLASHLOADER: &[u8] = include_bytes!("../assets/restricted_ivt_flashloader.bin");
const BUNDLED_FCB_GET_VENDOR_ID: &[u8] =
    include_bytes!("../assets/flashloader_fcb_get_vendor_id.bin");
const BUNDLED_FCB_W25Q128JW: &[u8] = include_bytes!("../assets/flashloader_fcb_w25q128jw.bin");

#[derive(Clone, Default)]
struct FlashWorkerState {
    running: bool,
    percent: u8,
    message: String,
    error: Option<String>,
    done: bool,
}

#[derive(Clone, Default)]
struct VerifyWorkerState {
    checking: bool,
    report: Option<VerifyReport>,
    error: Option<String>,
    seq: u64,
}

#[derive(Default)]
struct BatteryPollState {
    auto_verified: bool,
    last_seq: u64,
    low_battery_seen: bool,
    ready_chime_played: bool,
    next_poll_at: Option<Instant>,
}

fn path_to_file_url(path: &Path) -> Option<String> {
    reqwest::Url::from_file_path(path)
        .ok()
        .map(|u| u.to_string())
}

pub(crate) fn find_bundled_video_url(filename: &str) -> Option<String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        candidates.push(exe_dir.join("../Resources/assets").join(filename));
        candidates.push(exe_dir.join("../Resources/nsh/assets").join(filename));
        candidates.push(exe_dir.join("assets").join(filename));
        candidates.push(exe_dir.join("nsh/assets").join(filename));
    }
    candidates.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join(filename),
    );
    let found = candidates.into_iter().find(|p| p.is_file())?;
    let abs = std::fs::canonicalize(&found).unwrap_or(found);
    path_to_file_url(&abs)
}

fn step_pill(idx: usize, label: String, current: usize) -> impl IntoElement {
    let active = idx == current;
    let done = idx < current;
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .px_2()
        .py_1()
        .rounded_full()
        .bg(rgb(if active {
            0xd7efe8
        } else if done {
            0xedf7f4
        } else {
            0xf2f5f4
        }))
        .child(
            text(if done {
                format!("✓ {label}")
            } else {
                format!("{}. {label}", idx + 1)
            })
            .text_size(px(11.0))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(rgb(if active || done { MINT } else { MUTED })),
        )
}

fn key_cap(label: &'static str) -> impl IntoElement {
    view()
        .px_2()
        .py_1()
        .rounded_sm()
        .bg(rgb(0x28403c))
        .border_1()
        .border_color(rgb(0x4a756c))
        .child(
            text(label)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(0xeaf5f2)),
        )
}

fn unlock_video_card(
    locale: Signal<Locale>,
    title_key: &'static str,
    desc_key: &'static str,
    filename: &'static str,
    combo_labels: &'static [&'static str],
    highlight: bool,
    completed: bool,
) -> impl IntoElement {
    let border_hex = if completed || highlight {
        MINT
    } else {
        0xdde8e4
    };
    let bg_hex = if completed {
        0xf2faf7
    } else if highlight {
        0xf8fcfb
    } else {
        0xffffff
    };
    let video_url = find_bundled_video_url(filename);

    let media = if let Some(url) = video_url {
        view()
            .w_full()
            .h(px(142.0))
            .rounded_md()
            .overflow_hidden()
            .bg(rgb(0x162220))
            .child(
                video(url)
                    .muted(true)
                    .repeat(true)
                    .controls(false)
                    .paused(false)
                    .w_full()
                    .h(px(142.0)),
            )
            .into_element()
    } else {
        let mut keys_row = view()
            .flex_row()
            .items_center()
            .justify_center()
            .gap_1()
            .flex_wrap();
        for (idx, lbl) in combo_labels.iter().enumerate() {
            if idx > 0 {
                keys_row = keys_row.child(
                    text("+")
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0x8bb0a8)),
                );
            }
            keys_row = keys_row.child(key_cap(lbl));
        }
        view()
            .w_full()
            .h(px(142.0))
            .p_3()
            .gap_2()
            .items_center()
            .justify_center()
            .rounded_md()
            .bg(rgb(0x162220))
            .border_1()
            .border_color(rgb(0x2d4440))
            .child(
                view()
                    .w(px(34.0))
                    .h(px(34.0))
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgba(0xffffff22))
                    .border_1()
                    .border_color(rgba(0xffffff44))
                    .child(text("▶").text_size(px(13.0)).text_color(rgb(0xdff2ec))),
            )
            .child(keys_row)
            .child(
                text(i18n::tfr(
                    locale,
                    "flasher.video_placeholder_tag",
                    &[("file", &format!("assets/{filename}"))],
                ))
                .text_size(px(9.5))
                .text_color(rgb(0x90aaa4)),
            )
            .into_element()
    };

    view()
        .flex_1()
        .p_3()
        .gap_2()
        .rounded_lg()
        .bg(rgb(bg_hex))
        .border_1()
        .border_color(rgb(border_hex))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(i18n::tr(locale, title_key))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if completed { MINT } else { INK })),
                )
                .child(when(
                    move || completed,
                    move || {
                        text("✓")
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(MINT))
                    },
                )),
        )
        .child(media)
        .child(
            text(i18n::tr(locale, desc_key))
                .text_size(px(11.0))
                .text_color(rgb(MUTED)),
        )
}

pub(crate) fn wizard(
    locale: Signal<Locale>,
    open: Signal<bool>,
    ble_wizard: Signal<bool>,
) -> impl IntoElement {
    // 0 = Verify OEM, 1 = Select target, 2 = Unlock SDP, 3 = Flashing, 4 = Done
    let step = signal(0usize);
    let target = signal(FirmwareTarget::WifiGotham282115);

    let usb_state = signal(UsbDeviceState::Disconnected);
    let manual_battery_ok = signal(false);
    let poll_countdown_secs: Signal<Option<u8>> = signal(None);
    let battery_unlocked_notice = signal(false);

    let verify_shared = Arc::new(Mutex::new(VerifyWorkerState::default()));
    let poll_shared = Arc::new(Mutex::new(BatteryPollState::default()));
    let verify_checking = signal(false);
    let verify_report: Signal<Option<VerifyReport>> = signal(None);
    let verify_error = signal(String::new());

    let flash_shared = Arc::new(Mutex::new(FlashWorkerState::default()));
    let flash_running = signal(false);
    let flash_percent = signal(0u8);
    let flash_message = signal(String::new());
    let flash_error = signal(String::new());

    let voice_enabled = signal(load_voice_enabled());
    let current_voice_stage = signal(UnlockVoiceStage::Step1Plug);
    let voice_tracker = Arc::new(Mutex::new(UnlockVoiceTracker::default()));

    // Background poller: only active while modal is open
    let v_poll = verify_shared.clone();
    let p_poll = poll_shared.clone();
    let f_poll = flash_shared.clone();
    let voice_tracker_poll = voice_tracker.clone();
    set_interval(Duration::from_millis(220), move || {
        if !open.get() {
            let action = voice_tracker_poll.lock().unwrap().sync(
                false,
                &UsbDeviceState::Disconnected,
                locale.get(),
                voice_enabled.get(),
            );
            if matches!(action, UnlockVoiceAction::Stop) {
                wave_adapter::audio::stop_voice();
            }
            return;
        }
        let cur_step = step.get();
        if cur_step == 0 || cur_step == 2 {
            let next_usb = detect_usb_state();
            if next_usb != usb_state.get() {
                let is_oem = matches!(next_usb, UsbDeviceState::OemController { .. });
                let is_disconnected = matches!(next_usb, UsbDeviceState::Disconnected);
                usb_state.set(next_usb);
                if !is_oem {
                    let mut p = p_poll.lock().unwrap();
                    p.auto_verified = false;
                    p.low_battery_seen = false;
                    p.ready_chime_played = false;
                    p.next_poll_at = None;
                    poll_countdown_secs.set(None);
                    battery_unlocked_notice.set(false);
                    if is_disconnected {
                        let mut v = v_poll.lock().unwrap();
                        v.report = None;
                        v.error = None;
                        verify_report.set(None);
                        verify_error.set(String::new());
                        manual_battery_ok.set(false);
                    }
                }
            }
            if cur_step == 0 && matches!(usb_state.get(), UsbDeviceState::OemController { .. }) {
                let need_initial = {
                    let mut p = p_poll.lock().unwrap();
                    if !p.auto_verified && !verify_checking.get() {
                        p.auto_verified = true;
                        true
                    } else {
                        false
                    }
                };
                if need_initial {
                    trigger_verify(v_poll.clone(), false);
                }
            }
        }
        {
            let (voice_action, voice_stage_now) = {
                let mut vt = voice_tracker_poll.lock().unwrap();
                let act = vt.sync(
                    cur_step == 2,
                    &usb_state.get(),
                    locale.get(),
                    voice_enabled.get(),
                );
                (act, vt.current_stage())
            };
            if current_voice_stage.get() != voice_stage_now {
                current_voice_stage.set(voice_stage_now);
            }
            match voice_action {
                UnlockVoiceAction::Play(stage, loc) => play_unlock_voice(stage, loc),
                UnlockVoiceAction::Stop => wave_adapter::audio::stop_voice(),
                UnlockVoiceAction::None => {}
            }
        }
        {
            let v = v_poll.lock().unwrap();
            if v.checking != verify_checking.get() {
                verify_checking.set(v.checking);
            }
            let err_s = v.error.clone().unwrap_or_default();
            if err_s != verify_error.get() {
                verify_error.set(err_s);
            }
            let changed = match (&v.report, verify_report.get()) {
                (Some(a), Some(b)) => {
                    a.serial_number != b.serial_number
                        || a.build_number != b.build_number
                        || a.battery_percent != b.battery_percent
                }
                (None, None) => false,
                _ => true,
            };
            if changed {
                verify_report.set(v.report.clone());
            }

            let mut p = p_poll.lock().unwrap();
            if v.seq != p.last_seq {
                p.last_seq = v.seq;
                if cur_step == 0 && v.error.is_none() {
                    match v.report.as_ref().and_then(|r| r.battery_percent) {
                        Some(pct) if pct < MIN_BATTERY_PERCENT => {
                            p.low_battery_seen = true;
                            p.next_poll_at = Some(Instant::now() + BATTERY_POLL_INTERVAL);
                            battery_unlocked_notice.set(false);
                        }
                        Some(_) => {
                            p.next_poll_at = None;
                            poll_countdown_secs.set(None);
                            if p.low_battery_seen && !p.ready_chime_played {
                                p.ready_chime_played = true;
                                battery_unlocked_notice.set(true);
                                std::thread::spawn(wave_adapter::audio::play_ready_chime);
                            }
                        }
                        None => {
                            p.next_poll_at = None;
                            poll_countdown_secs.set(None);
                        }
                    }
                } else {
                    p.next_poll_at = None;
                    poll_countdown_secs.set(None);
                }
            }

            if cur_step == 0 {
                if let Some(deadline) = p.next_poll_at {
                    let now = Instant::now();
                    if now >= deadline && !v.checking {
                        p.next_poll_at = None;
                        poll_countdown_secs.set(None);
                        drop(p);
                        drop(v);
                        trigger_verify(v_poll.clone(), true);
                    } else {
                        let rem = deadline
                            .saturating_duration_since(now)
                            .as_secs_f32()
                            .ceil()
                            .clamp(0.0, 60.0) as u8;
                        if poll_countdown_secs.get() != Some(rem) {
                            poll_countdown_secs.set(Some(rem));
                        }
                    }
                } else if poll_countdown_secs.get().is_some() {
                    poll_countdown_secs.set(None);
                }
            } else if poll_countdown_secs.get().is_some() {
                poll_countdown_secs.set(None);
            }
        }
        {
            let mut f = f_poll.lock().unwrap();
            if f.running != flash_running.get() {
                flash_running.set(f.running);
            }
            if f.percent != flash_percent.get() {
                flash_percent.set(f.percent);
            }
            if f.message != flash_message.get() {
                flash_message.set(f.message.clone());
            }
            let err_s = f.error.clone().unwrap_or_default();
            if err_s != flash_error.get() {
                flash_error.set(err_s);
            }
            if f.done && step.get() == 3 {
                f.done = false;
                step.set(4);
            }
        }
    });

    let reset_all = {
        let v_reset = verify_shared.clone();
        let p_reset = poll_shared.clone();
        let f_reset = flash_shared.clone();
        let vt_reset = voice_tracker.clone();
        move || {
            if flash_running.get() {
                return;
            }
            wave_adapter::audio::stop_voice();
            vt_reset.lock().unwrap().reset();
            current_voice_stage.set(UnlockVoiceStage::Step1Plug);
            step.set(0);
            target.set(FirmwareTarget::WifiGotham282115);
            manual_battery_ok.set(false);
            poll_countdown_secs.set(None);
            battery_unlocked_notice.set(false);
            verify_report.set(None);
            verify_error.set(String::new());
            flash_percent.set(0);
            flash_message.set(String::new());
            flash_error.set(String::new());
            *v_reset.lock().unwrap() = VerifyWorkerState::default();
            *p_reset.lock().unwrap() = BatteryPollState::default();
            *f_reset.lock().unwrap() = FlashWorkerState::default();
            open.set(false);
        }
    };

    let start_flash = {
        let f_start = flash_shared.clone();
        let vt_flash = voice_tracker.clone();
        move || {
            wave_adapter::audio::stop_voice();
            vt_flash.lock().unwrap().reset();
            let sel = target.get();
            let fw_bytes: &'static [u8] = match sel {
                FirmwareTarget::WifiGotham282115 => BUNDLED_WIFI_282115,
                FirmwareTarget::BluetoothBruce337784 => BUNDLED_BT_337784,
            };
            {
                let mut f = f_start.lock().unwrap();
                f.running = true;
                f.percent = 0;
                f.message = i18n::t("flasher.status_preparing").into();
                f.error = None;
                f.done = false;
            }
            step.set(3);
            let f_bg = f_start.clone();
            std::thread::spawn(move || {
                let res: anyhow::Result<()> = (|| {
                    let bundle = prepare_bundled_bundle(
                        fw_bytes,
                        BUNDLED_FLASHLOADER,
                        BUNDLED_FCB_GET_VENDOR_ID,
                        BUNDLED_FCB_W25Q128JW,
                    )?;
                    flash_unlocked_controller(&bundle, |p| {
                        let mut guard = f_bg.lock().unwrap();
                        guard.percent = p.percent;
                        guard.message = p.message;
                    })
                })();
                let mut guard = f_bg.lock().unwrap();
                guard.running = false;
                match res {
                    Ok(()) => {
                        guard.percent = 100;
                        guard.message = i18n::t("flasher.status_done").into();
                        guard.done = true;
                    }
                    Err(err) => {
                        guard.error = Some(format!("{err:#}"));
                    }
                }
            });
        }
    };

    when(
        move || open.get(),
        move || {
            let close_x = reset_all.clone();
            let close_cancel = reset_all.clone();
            let close_done = reset_all.clone();
            let close_to_ble = reset_all.clone();
            let close_step0_to_ble = reset_all.clone();
            let v_retry = verify_shared.clone();
            let p_retry = poll_shared.clone();
            let do_flash = start_flash.clone();
            let do_retry_flash = start_flash.clone();
            let vt_step2 = voice_tracker.clone();

            dialog()
                .on_cancel(move || close_cancel())
                .child(
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x17232166))
                        .child(
                            view()
                                .w(px(620.0))
                                .p_5()
                                .gap_3()
                                .rounded_lg()
                                .bg(rgb(0xffffff))
                                .border_1()
                                .border_color(rgb(0xb8ddd4))
                                .child(
                                    // Title bar
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            text(move || i18n::tr(locale, "flasher.title"))
                                                .text_size(px(15.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(INK)),
                                        )
                                        .child(
                                            button()
                                                .disabled(move || flash_running.get())
                                                .on_press(move || close_x())
                                                .child(
                                                    text("✕")
                                                        .text_size(px(13.0))
                                                        .text_color(rgb(MUTED)),
                                                ),
                                        ),
                                )
                                .child(
                                    // Stepper pills: Verify -> Target -> Unlock -> Flash -> Done
                                    dynamic(move || {
                                        let _ = locale.get();
                                        let cur = step.get();
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .flex_wrap()
                                            .child(step_pill(0, i18n::tr(locale, "flasher.step_verify"), cur))
                                            .child(step_pill(1, i18n::tr(locale, "flasher.step_target"), cur))
                                            .child(step_pill(2, i18n::tr(locale, "flasher.step_unlock"), cur))
                                            .child(step_pill(3, i18n::tr(locale, "flasher.step_flash"), cur))
                                            .child(step_pill(4, i18n::tr(locale, "flasher.step_done"), cur))
                                    }),
                                )
                                .child(rule())
                                // Step 0: USB Direct Verify (18D1:9400) + Charging Wait
                                .child(when(
                                    move || step.get() == 0,
                                    move || {
                                        let v_retry = v_retry.clone();
                                        let p_retry = p_retry.clone();
                                        let close_step0_to_ble = close_step0_to_ble.clone();
                                        let is_latest_wifi_now = move || {
                                            verify_report.get().is_some_and(|rep| {
                                                rep.build_number == RECOMMENDED_WIFI_BUILD
                                                    && rep.mode == FirmwareMode::WifiGotham
                                            })
                                        };
                                        let can_proceed = move || {
                                            if matches!(
                                                usb_state.get(),
                                                UsbDeviceState::NxpSdp | UsbDeviceState::NxpFlashloader
                                            ) {
                                                return true;
                                            }
                                            let Some(rep) = verify_report.get() else {
                                                return false;
                                            };
                                            rep.is_battery_ready()
                                                || (rep.battery_percent.is_none()
                                                    && manual_battery_ok.get())
                                        };

                                        view()
                                            .gap_3()
                                            .child(
                                                text(move || i18n::tr(locale, "flasher.usb_prompt"))
                                                    .text_size(px(12.0))
                                                    .text_color(rgb(INK)),
                                            )
                                            .child(dynamic(move || match usb_state.get() {
                                                UsbDeviceState::Disconnected => view()
                                                    .p_3()
                                                    .gap_1()
                                                    .rounded_md()
                                                    .bg(rgb(0xf4f8f7))
                                                    .border_1()
                                                    .border_color(rgb(0xdde8e4))
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.waiting_usb"))
                                                            .text_size(px(12.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(INK)),
                                                    )
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.usb_tip"))
                                                            .text_size(px(11.5))
                                                            .text_color(rgb(MUTED)),
                                                    ),
                                                UsbDeviceState::NxpSdp | UsbDeviceState::NxpFlashloader => view()
                                                    .p_3()
                                                    .gap_1()
                                                    .rounded_md()
                                                    .bg(rgb(0xedf7f4))
                                                    .border_1()
                                                    .border_color(rgb(0xb8ddd4))
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.already_unlocked"))
                                                            .text_size(px(12.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(MINT)),
                                                    )
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.already_unlocked_tip"))
                                                            .text_size(px(11.5))
                                                            .text_color(rgb(MUTED)),
                                                    ),
                                                UsbDeviceState::OemController { .. } => {
                                                    let rep_opt = verify_report.get();
                                                    let is_checking = verify_checking.get();
                                                    let go_ble_step0 = close_step0_to_ble.clone();
                                                    if is_checking && rep_opt.is_none() {
                                                        return view()
                                                            .p_3()
                                                            .rounded_md()
                                                            .bg(rgb(0xf4f8f7))
                                                            .child(
                                                                text(i18n::tr(locale, "flasher.reading_info"))
                                                                    .text_size(px(12.5))
                                                                    .text_color(rgb(MINT)),
                                                            );
                                                    }
                                                    let err = verify_error.get();
                                                    if !err.is_empty() && rep_opt.is_none() {
                                                        return view()
                                                            .p_3()
                                                            .gap_1()
                                                            .rounded_md()
                                                            .bg(rgb(0xfdf2f2))
                                                            .border_1()
                                                            .border_color(rgb(0xf5c2c7))
                                                            .child(
                                                                text(i18n::tfr(locale, "flasher.verify_failed", &[("err", &err)]))
                                                                    .text_size(px(12.0))
                                                                    .text_color(rgb(0xb91c1c)),
                                                            );
                                                    }
                                                    if let Some(rep) = rep_opt {
                                                        let batt_str = match rep.battery_percent {
                                                            Some(pct) => format!("{pct}%"),
                                                            None => i18n::tr(locale, "flasher.unreadable"),
                                                        };
                                                        let low_batt = rep
                                                            .battery_percent
                                                            .filter(|&pct| pct < MIN_BATTERY_PERCENT);
                                                        let need_manual = rep.battery_percent.is_none();
                                                        let is_latest_wifi = rep.build_number
                                                            == RECOMMENDED_WIFI_BUILD
                                                            && rep.mode == FirmwareMode::WifiGotham;
                                                        return view()
                                                            .gap_2()
                                                            .child(
                                                                view()
                                                                    .p_3()
                                                                    .gap_2()
                                                                    .rounded_md()
                                                                    .bg(rgb(0xf4faf8))
                                                                    .border_1()
                                                                    .border_color(rgb(0xb8ddd4))
                                                                    .child(
                                                                        view()
                                                                            .flex_row()
                                                                            .items_center()
                                                                            .justify_between()
                                                                            .child(
                                                                                text(i18n::tr(locale, "flasher.oem_detected"))
                                                                                    .text_size(px(12.5))
                                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                                    .text_color(rgb(MINT)),
                                                                            )
                                                                            .child(when(
                                                                                move || is_checking,
                                                                                move || {
                                                                                    text(i18n::tr(locale, "flasher.refreshing_battery"))
                                                                                        .text_size(px(11.0))
                                                                                        .text_color(rgb(MUTED))
                                                                                },
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        text(i18n::tfr(
                                                                            locale,
                                                                            "flasher.oem_info",
                                                                            &[
                                                                                ("serial", &rep.serial_number),
                                                                                ("rev", &format!("{:?}", rep.hardware)),
                                                                                ("fw", &rep.build_number.to_string()),
                                                                                ("kind", rep.mode.label()),
                                                                                ("bat", &batt_str),
                                                                            ],
                                                                        ))
                                                                        .text_size(px(11.5))
                                                                        .text_color(rgb(INK)),
                                                                    )
                                                                    .child(when(
                                                                        move || need_manual,
                                                                        move || {
                                                                            button()
                                                                                .on_press(move || {
                                                                                    manual_battery_ok.set(!manual_battery_ok.get());
                                                                                })
                                                                                .child(
                                                                                    text(move || {
                                                                                        if manual_battery_ok.get() {
                                                                                            i18n::tr(locale, "flasher.battery_checked")
                                                                                        } else {
                                                                                            i18n::tr(locale, "flasher.battery_unchecked")
                                                                                        }
                                                                                    })
                                                                                    .text_size(px(11.5))
                                                                                    .text_color(rgb(0xb45309)),
                                                                                )
                                                                        },
                                                                    )),
                                                            )
                                                            .child(when(
                                                                move || is_latest_wifi,
                                                                move || {
                                                                    let go_ble = go_ble_step0.clone();
                                                                    view()
                                                                        .p_3()
                                                                        .gap_2()
                                                                        .rounded_md()
                                                                        .bg(rgb(0xedf7f4))
                                                                        .border_1()
                                                                        .border_color(rgb(0x9ecfc1))
                                                                        .child(
                                                                            text(i18n::tr(
                                                                                locale,
                                                                                "flasher.already_wifi_282115_title",
                                                                            ))
                                                                            .text_size(px(12.5))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(rgb(MINT)),
                                                                        )
                                                                        .child(
                                                                            text(i18n::tr(
                                                                                locale,
                                                                                "flasher.already_wifi_282115_desc",
                                                                            ))
                                                                            .text_size(px(11.5))
                                                                            .text_color(rgb(INK)),
                                                                        )
                                                                        .child(
                                                                            view()
                                                                                .flex_row()
                                                                                .justify_end()
                                                                                .child(
                                                                                    button()
                                                                                        .on_press(move || {
                                                                                            go_ble();
                                                                                            ble_wizard.set(true);
                                                                                        })
                                                                                        .child(
                                                                                            view()
                                                                                                .px_4()
                                                                                                .py(px(6.0))
                                                                                                .rounded_full()
                                                                                                .bg(rgb(MINT))
                                                                                                .hover(|s| s.bg(rgb(0x0f5a4a)))
                                                                                                .child(
                                                                                                    text(move || i18n::tr(locale, "flasher.go_pair_now"))
                                                                                                        .text_size(px(12.0))
                                                                                                        .font_weight(FontWeight::MEDIUM)
                                                                                                        .text_color(rgb(0xffffff)),
                                                                                                ),
                                                                                        ),
                                                                                ),
                                                                        )
                                                                },
                                                            ))
                                                            .child(when(
                                                                move || low_batt.is_some(),
                                                                move || {
                                                                    let pct = low_batt.unwrap_or(0);
                                                                    view()
                                                                        .p_3()
                                                                        .gap_1()
                                                                        .rounded_md()
                                                                        .bg(rgb(0xfffbeb))
                                                                        .border_1()
                                                                        .border_color(rgb(0xfde68a))
                                                                        .child(
                                                                            text(i18n::tfr(
                                                                                locale,
                                                                                "flasher.charging_wait_title",
                                                                                &[("pct", &pct.to_string())],
                                                                            ))
                                                                            .text_size(px(12.0))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(rgb(0x92400e)),
                                                                        )
                                                                        .child(
                                                                            text(move || {
                                                                                let sec = poll_countdown_secs
                                                                                    .get()
                                                                                    .unwrap_or(60);
                                                                                i18n::tfr(
                                                                                    locale,
                                                                                    "flasher.charging_wait_countdown",
                                                                                    &[("sec", &sec.to_string())],
                                                                                )
                                                                            })
                                                                            .text_size(px(11.5))
                                                                            .text_color(rgb(0xb45309)),
                                                                        )
                                                                },
                                                            ))
                                                            .child(when(
                                                                move || battery_unlocked_notice.get(),
                                                                move || {
                                                                    view()
                                                                        .p_2()
                                                                        .rounded_md()
                                                                        .bg(rgb(0xedf7f4))
                                                                        .border_1()
                                                                        .border_color(rgb(0xb8ddd4))
                                                                        .child(
                                                                            text(i18n::tr(
                                                                                locale,
                                                                                "flasher.battery_ready_notice",
                                                                            ))
                                                                            .text_size(px(11.5))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(rgb(MINT)),
                                                                        )
                                                                },
                                                            ));
                                                    }
                                                    view()
                                                }
                                            }))
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_end()
                                                    .gap_2()
                                                    .child(
                                                        button()
                                                            .disabled(move || verify_checking.get())
                                                            .on_press(move || {
                                                                {
                                                                    let mut p = p_retry.lock().unwrap();
                                                                    p.next_poll_at = None;
                                                                }
                                                                poll_countdown_secs.set(None);
                                                                trigger_verify(v_retry.clone(), false);
                                                            })
                                                            .child(
                                                                view()
                                                                    .px_4()
                                                                    .py(px(5.0))
                                                                    .rounded_full()
                                                                    .border_1()
                                                                    .border_color(rgb(0xb9cbc5))
                                                                    .bg(rgb(0xffffff))
                                                                    .hover(|s| s.bg(rgb(0xedf4f2)))
                                                                    .child(
                                                                        text(move || i18n::tr(locale, "flasher.reverify"))
                                                                            .text_size(px(12.0))
                                                                            .text_color(rgb(INK)),
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        button()
                                                            .disabled(move || !can_proceed())
                                                            .on_press(move || step.set(1))
                                                            .child(dynamic(move || {
                                                                let enabled = can_proceed();
                                                                let muted_secondary =
                                                                    enabled && is_latest_wifi_now();
                                                                let (bg_hex, border_hex, hover_hex, fg_hex) =
                                                                    if !enabled {
                                                                        (0xc5d3ce, 0xc5d3ce, 0xc5d3ce, 0xffffff)
                                                                    } else if muted_secondary {
                                                                        (0xf4f8f6, 0xcbdad5, 0xe8f1ee, MUTED)
                                                                    } else {
                                                                        (MINT, MINT, 0x0f5a4a, 0xffffff)
                                                                    };
                                                                view()
                                                                    .px_4()
                                                                    .py(px(5.0))
                                                                    .rounded_full()
                                                                    .border_1()
                                                                    .border_color(rgb(border_hex))
                                                                    .bg(rgb(bg_hex))
                                                                    .hover(move |s| s.bg(rgb(hover_hex)))
                                                                    .child(
                                                                        text(move || {
                                                                            i18n::tr(
                                                                                locale,
                                                                                "flasher.next_target",
                                                                            )
                                                                        })
                                                                        .text_size(px(12.0))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(rgb(fg_hex)),
                                                                    )
                                                            })),
                                                    ),
                                            )
                                    },
                                ))
                                // Step 1: Select Bundled Official Firmware Target
                                .child(when(
                                    move || step.get() == 1,
                                    move || {
                                        let gate_err = move || {
                                            verify_report
                                                .get()
                                                .and_then(|rep| rep.check_allowed(target.get()).err())
                                                .map(|e| format!("{e:#}"))
                                        };
                                        let can_proceed = move || gate_err().is_none();

                                        view()
                                            .gap_3()
                                            .child(when(
                                                move || verify_report.get().is_some(),
                                                move || {
                                                    let rep = verify_report.get().unwrap();
                                                    let bat = rep
                                                        .battery_percent
                                                        .map(|p| format!("{p}%"))
                                                        .unwrap_or_else(|| {
                                                            i18n::tr(locale, "flasher.unreadable")
                                                        });
                                                    view()
                                                        .px_3()
                                                        .py_2()
                                                        .rounded_md()
                                                        .bg(rgb(0xf4f8f7))
                                                        .border_1()
                                                        .border_color(rgb(0xdbe7e3))
                                                        .child(
                                                            text(i18n::tfr(
                                                                locale,
                                                                "flasher.current_fw_banner",
                                                                &[
                                                                    ("fw", &rep.build_number.to_string()),
                                                                    ("kind", rep.mode.label()),
                                                                    ("bat", &bat),
                                                                ],
                                                            ))
                                                            .text_size(px(11.5))
                                                            .text_color(rgb(INK)),
                                                        )
                                                },
                                            ))
                                            .child(
                                                text(move || i18n::tr(locale, "flasher.select_prompt"))
                                                    .text_size(px(12.0))
                                                    .text_color(rgb(MUTED)),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .gap_3()
                                                    .child(
                                                        button()
                                                            .flex_1()
                                                            .on_press(move || {
                                                                target.set(FirmwareTarget::WifiGotham282115);
                                                            })
                                                            .child(
                                                                view()
                                                                    .flex_1()
                                                                    .p_3()
                                                                    .gap_2()
                                                                    .rounded_lg()
                                                                    .bg(move || {
                                                                        rgb(if target.get() == FirmwareTarget::WifiGotham282115 {
                                                                            0xf2faf7
                                                                        } else {
                                                                            0xffffff
                                                                        })
                                                                    })
                                                                    .border_1()
                                                                    .border_color(move || {
                                                                        rgb(if target.get() == FirmwareTarget::WifiGotham282115 {
                                                                            MINT
                                                                        } else {
                                                                            0xdde8e4
                                                                        })
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .flex_row()
                                                                            .items_center()
                                                                            .gap_2()
                                                                            .child(
                                                                                text(move || i18n::tr(locale, "flasher.wifi_mode"))
                                                                                    .text_size(px(14.0))
                                                                                    .font_weight(FontWeight::SEMIBOLD),
                                                                            )
                                                                            .child(
                                                                                view()
                                                                                    .px_2()
                                                                                    .py_1()
                                                                                    .rounded_sm()
                                                                                    .bg(rgb(0xd7efe8))
                                                                                    .child(
                                                                                        text(move || i18n::tr(locale, "flasher.wifi_recommended"))
                                                                                            .text_size(px(10.0))
                                                                                            .font_weight(FontWeight::MEDIUM)
                                                                                            .text_color(rgb(MINT)),
                                                                                    ),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        text(move || i18n::tr(locale, "flasher.wifi_desc"))
                                                                            .text_size(px(11.5))
                                                                            .text_color(rgb(MUTED)),
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        button()
                                                            .flex_1()
                                                            .on_press(move || {
                                                                target.set(FirmwareTarget::BluetoothBruce337784);
                                                            })
                                                            .child(
                                                                view()
                                                                    .flex_1()
                                                                    .p_3()
                                                                    .gap_2()
                                                                    .rounded_lg()
                                                                    .bg(move || {
                                                                        rgb(if target.get() == FirmwareTarget::BluetoothBruce337784 {
                                                                            0xfef9f2
                                                                        } else {
                                                                            0xffffff
                                                                        })
                                                                    })
                                                                    .border_1()
                                                                    .border_color(move || {
                                                                        rgb(if target.get() == FirmwareTarget::BluetoothBruce337784 {
                                                                            0xd97706
                                                                        } else {
                                                                            0xdde8e4
                                                                        })
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .flex_row()
                                                                            .items_center()
                                                                            .gap_2()
                                                                            .child(
                                                                                text(move || i18n::tr(locale, "flasher.bt_mode"))
                                                                                    .text_size(px(14.0))
                                                                                    .font_weight(FontWeight::SEMIBOLD),
                                                                            )
                                                                            .child(
                                                                                view()
                                                                                    .px_2()
                                                                                    .py_1()
                                                                                    .rounded_sm()
                                                                                    .bg(rgb(0xedf4f2))
                                                                                    .child(
                                                                                        text("337784")
                                                                                            .text_size(px(10.0))
                                                                                            .text_color(rgb(MUTED)),
                                                                                    ),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        text(move || i18n::tr(locale, "flasher.bt_desc"))
                                                                            .text_size(px(11.5))
                                                                            .text_color(rgb(0xb45309)),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                            .child(when(
                                                move || gate_err().is_some(),
                                                move || {
                                                    view()
                                                        .p_2()
                                                        .rounded_md()
                                                        .bg(rgb(0xfdf2f2))
                                                        .border_1()
                                                        .border_color(rgb(0xf5c2c7))
                                                        .child(
                                                            text(move || gate_err().unwrap_or_default())
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(0xb91c1c)),
                                                        )
                                                },
                                            ))
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.source_credit_prefix"))
                                                            .text_size(px(11.0))
                                                            .text_color(rgb(MUTED)),
                                                    )
                                                    .child(
                                                        button()
                                                            .on_press(move || {
                                                                spawn(async move {
                                                                    let _ = open_url(STADIAMEMORIES_FIRMWARE_URL).await;
                                                                });
                                                            })
                                                            .child(
                                                                text(move || i18n::tr(locale, "flasher.source_credit_link"))
                                                                    .text_size(px(11.0))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(rgb(MINT)),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .child(
                                                        button()
                                                            .on_press(move || step.set(0))
                                                            .child(
                                                                control().child(
                                                                    text(move || i18n::tr(locale, "flasher.prev_step"))
                                                                        .text_size(px(12.0)),
                                                                ),
                                                            ),
                                                    )
                                                    .child(
                                                        view()
                                                            .flex_row()
                                                            .items_center()
                                                            .gap_3()
                                                            .child(
                                                                text(move || match target.get() {
                                                                    FirmwareTarget::WifiGotham282115 => {
                                                                        i18n::tr(locale, "flasher.target_wifi")
                                                                    }
                                                                    FirmwareTarget::BluetoothBruce337784 => {
                                                                        i18n::tr(locale, "flasher.target_bt")
                                                                    }
                                                                })
                                                                .text_size(px(11.5))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(rgb(MINT)),
                                                            )
                                                            .child(
                                                                button()
                                                                    .disabled(move || !can_proceed())
                                                                    .on_press(move || step.set(2))
                                                                    .child(
                                                                        view()
                                                                            .px_4()
                                                                            .py_1()
                                                                            .rounded_md()
                                                                            .bg(move || {
                                                                                rgb(if can_proceed() {
                                                                                    MINT
                                                                                } else {
                                                                                    0xc5d3ce
                                                                                })
                                                                            })
                                                                            .child(
                                                                                text(move || i18n::tr(locale, "flasher.next_unlock"))
                                                                                    .text_size(px(12.0))
                                                                                    .font_weight(FontWeight::MEDIUM)
                                                                                    .text_color(rgb(0xffffff)),
                                                                            ),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                    },
                                ))
                                // Step 2: Official 4-button Unlock with 2 Short-Video Slots
                                .child(when(
                                    move || step.get() == 2,
                                    move || {
                                        let do_flash = do_flash.clone();
                                        let vt_toggle = vt_step2.clone();
                                        let vt_back = vt_step2.clone();
                                        let unlocked = move || {
                                            matches!(
                                                usb_state.get(),
                                                UsbDeviceState::NxpSdp | UsbDeviceState::NxpFlashloader
                                            )
                                        };
                                        view()
                                            .gap_3()
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.unlock_title"))
                                                            .flex_1()
                                                            .text_size(px(12.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(INK)),
                                                    )
                                                    .child(
                                                        view()
                                                            .flex_row()
                                                            .items_center()
                                                            .gap_2()
                                                            .child(
                                                                button()
                                                                    .on_press(move || {
                                                                        play_unlock_voice(
                                                                            current_voice_stage.get(),
                                                                            locale.get(),
                                                                        );
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .px_2()
                                                                            .py_1()
                                                                            .rounded_full()
                                                                            .bg(rgb(0xf2faf7))
                                                                            .border_1()
                                                                            .border_color(rgb(0xb8ddd4))
                                                                            .child(
                                                                                text(move || {
                                                                                    format!(
                                                                                        "🔊 {}",
                                                                                        i18n::tr(locale, "flasher.voice_replay")
                                                                                    )
                                                                                })
                                                                                .text_size(px(11.0))
                                                                                .font_weight(FontWeight::MEDIUM)
                                                                                .text_color(rgb(MINT)),
                                                                            ),
                                                                    ),
                                                            )
                                                            .child({
                                                                let vt_toggle = vt_toggle.clone();
                                                                button()
                                                                    .on_press(move || {
                                                                        let next = !voice_enabled.get();
                                                                        voice_enabled.set(next);
                                                                        let _ = Storage::set_item(
                                                                            STORAGE_UNLOCK_VOICE_ENABLED,
                                                                            if next { "1" } else { "0" },
                                                                        );
                                                                        if next {
                                                                            let st = current_voice_stage.get();
                                                                            let loc = locale.get();
                                                                            vt_toggle.lock().unwrap().mark_spoken(st, loc);
                                                                            play_unlock_voice(st, loc);
                                                                        } else {
                                                                            wave_adapter::audio::stop_voice();
                                                                        }
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .px_2()
                                                                            .py_1()
                                                                            .rounded_full()
                                                                            .bg(move || {
                                                                                rgb(if voice_enabled.get() {
                                                                                    0xedf7f4
                                                                                } else {
                                                                                    0xf2f5f4
                                                                                })
                                                                            })
                                                                            .border_1()
                                                                            .border_color(move || {
                                                                                rgb(if voice_enabled.get() {
                                                                                    0xb8ddd4
                                                                                } else {
                                                                                    0xdde8e4
                                                                                })
                                                                            })
                                                                            .child(
                                                                                text(move || {
                                                                                    if voice_enabled.get() {
                                                                                        format!(
                                                                                            "🔊 {}",
                                                                                            i18n::tr(locale, "flasher.voice_on")
                                                                                        )
                                                                                    } else {
                                                                                        format!(
                                                                                            "🔇 {}",
                                                                                            i18n::tr(locale, "flasher.voice_muted")
                                                                                        )
                                                                                    }
                                                                                })
                                                                                .text_size(px(11.0))
                                                                                .font_weight(FontWeight::MEDIUM)
                                                                                .text_color(move || {
                                                                                    rgb(if voice_enabled.get() {
                                                                                        MINT
                                                                                    } else {
                                                                                        MUTED
                                                                                    })
                                                                                }),
                                                                            ),
                                                                    )
                                                            }),
                                                    ),
                                            )
                                            .child(dynamic(move || {
                                                let stage = current_voice_stage.get();
                                                let step1_active =
                                                    matches!(stage, UnlockVoiceStage::Step1Plug);
                                                let step1_done = matches!(
                                                    stage,
                                                    UnlockVoiceStage::Step2Combo
                                                        | UnlockVoiceStage::Unlocked
                                                );
                                                let step2_active =
                                                    matches!(stage, UnlockVoiceStage::Step2Combo);
                                                let step2_done =
                                                    matches!(stage, UnlockVoiceStage::Unlocked);
                                                view()
                                                    .flex_row()
                                                    .gap_3()
                                                    .child(unlock_video_card(
                                                        locale,
                                                        "flasher.unlock_video1_title",
                                                        "flasher.unlock_video1_desc",
                                                        VIDEO_STEP1_FILE,
                                                        &["Options (•••)", "USB"],
                                                        step1_active,
                                                        step1_done,
                                                    ))
                                                    .child(unlock_video_card(
                                                        locale,
                                                        "flasher.unlock_video2_title",
                                                        "flasher.unlock_video2_desc",
                                                        VIDEO_STEP2_FILE,
                                                        &["Options", "Assistant", "Y", "A"],
                                                        step2_active,
                                                        step2_done,
                                                    ))
                                            }))
                                            .child(
                                                view()
                                                    .p_2()
                                                    .rounded_md()
                                                    .bg(move || {
                                                        rgb(if unlocked() { 0xedf7f4 } else { 0xf8faf9 })
                                                    })
                                                    .border_1()
                                                    .border_color(move || {
                                                        rgb(if unlocked() { 0xb8ddd4 } else { 0xdde8e4 })
                                                    })
                                                    .child(
                                                        text(move || match usb_state.get() {
                                                            UsbDeviceState::NxpSdp => {
                                                                i18n::tr(locale, "flasher.unlock_sdp")
                                                            }
                                                            UsbDeviceState::NxpFlashloader => {
                                                                i18n::tr(locale, "flasher.unlock_flashloader")
                                                            }
                                                            UsbDeviceState::OemController { .. } => {
                                                                i18n::tr(locale, "flasher.unlock_oem_hint")
                                                            }
                                                            UsbDeviceState::Disconnected => {
                                                                i18n::tr(locale, "flasher.unlock_waiting")
                                                            }
                                                        })
                                                        .text_size(px(12.0))
                                                        .text_color(move || {
                                                            rgb(if unlocked() { MINT } else { MUTED })
                                                        }),
                                                    ),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        button()
                                                            .on_press(move || {
                                                                wave_adapter::audio::stop_voice();
                                                                vt_back.lock().unwrap().reset();
                                                                step.set(1);
                                                            })
                                                            .child(
                                                                control().child(
                                                                    text(move || i18n::tr(locale, "flasher.prev_step"))
                                                                        .text_size(px(12.0)),
                                                                ),
                                                            ),
                                                    )
                                                    .child(
                                                        button()
                                                            .disabled(move || !unlocked())
                                                            .on_press(move || do_flash())
                                                            .child(
                                                                view()
                                                                    .px_4()
                                                                    .py_1()
                                                                    .rounded_md()
                                                                    .bg(move || {
                                                                        rgb(if unlocked() {
                                                                            MINT
                                                                        } else {
                                                                            0xc5d3ce
                                                                        })
                                                                    })
                                                                    .child(
                                                                        text(move || i18n::tr(locale, "flasher.start_flash"))
                                                                            .text_size(px(12.0))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(rgb(0xffffff)),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                    },
                                ))
                                // Step 3: Flashing Progress (100% Offline)
                                .child(when(
                                    move || step.get() == 3,
                                    move || {
                                        let do_retry_flash = do_retry_flash.clone();
                                        view()
                                            .gap_3()
                                            .child(
                                                text(move || {
                                                    let m = flash_message.get();
                                                    if m.is_empty() {
                                                        i18n::tr(locale, "flasher.preparing_flash")
                                                    } else {
                                                        m
                                                    }
                                                })
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(INK)),
                                            )
                                            .child(
                                                view()
                                                    .h(px(10.0))
                                                    .w_full()
                                                    .rounded_full()
                                                    .bg(rgb(0xe4eeeb))
                                                    .child(
                                                        view()
                                                            .h(px(10.0))
                                                            .w(move || {
                                                                px(5.78 * flash_percent.get() as f32)
                                                            })
                                                            .rounded_full()
                                                            .bg(rgb(MINT)),
                                                    ),
                                            )
                                            .child(
                                                text(move || i18n::tr(locale, "flasher.flashing_warning"))
                                                    .text_size(px(11.5))
                                                    .text_color(rgb(MUTED)),
                                            )
                                            .child(when(
                                                move || !flash_error.get().is_empty(),
                                                move || {
                                                    let retry = do_retry_flash.clone();
                                                    view()
                                                        .p_3()
                                                        .gap_2()
                                                        .rounded_md()
                                                        .bg(rgb(0xfdf2f2))
                                                        .border_1()
                                                        .border_color(rgb(0xf5c2c7))
                                                        .child(
                                                            text(move || {
                                                                i18n::tfr(locale, "flasher.flash_interrupted", &[("err", &flash_error.get())])
                                                            })
                                                            .text_size(px(12.0))
                                                            .text_color(rgb(0xb91c1c)),
                                                        )
                                                        .child(
                                                            text(move || i18n::tr(locale, "flasher.no_brick_tip"))
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(INK)),
                                                        )
                                                        .child(
                                                            view()
                                                                .flex_row()
                                                                .gap_2()
                                                                .child(
                                                                    button()
                                                                        .on_press(move || {
                                                                            flash_error.set(String::new());
                                                                            step.set(2);
                                                                        })
                                                                        .child(
                                                                            control().child(
                                                                                text(move || i18n::tr(locale, "flasher.back_unlock"))
                                                                                    .text_size(px(11.5)),
                                                                            ),
                                                                        ),
                                                                )
                                                                .child(
                                                                    button()
                                                                        .on_press(move || retry())
                                                                        .child(
                                                                            control().child(
                                                                                text(move || i18n::tr(locale, "flasher.retry_now"))
                                                                                    .text_size(px(11.5)),
                                                                            ),
                                                                        ),
                                                                ),
                                                        )
                                                },
                                            ))
                                    },
                                ))
                                // Step 4: Done -> Direct handoff to BLE pairing wizard for Wi-Fi
                                .child(when(
                                    move || step.get() == 4,
                                    move || {
                                        let close_done = close_done.clone();
                                        let close_to_ble = close_to_ble.clone();
                                        let is_wifi =
                                            target.get() == FirmwareTarget::WifiGotham282115;
                                        view()
                                            .gap_3()
                                            .child(
                                                view()
                                                    .p_3()
                                                    .gap_2()
                                                    .rounded_md()
                                                    .bg(rgb(0xedf7f4))
                                                    .border_1()
                                                    .border_color(rgb(0xb8ddd4))
                                                    .child(
                                                        text(move || {
                                                            if is_wifi {
                                                                i18n::tr(locale, "flasher.success_wifi_title")
                                                            } else {
                                                                i18n::tr(locale, "flasher.success_bt_title")
                                                            }
                                                        })
                                                        .text_size(px(14.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(MINT)),
                                                    )
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.success_step1"))
                                                            .text_size(px(12.0))
                                                            .text_color(rgb(INK)),
                                                    )
                                                    .child(when(
                                                        move || is_wifi,
                                                        move || {
                                                            text(move || i18n::tr(locale, "flasher.success_wifi_step2"))
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(MUTED))
                                                        },
                                                    ))
                                                    .child(when(
                                                        move || !is_wifi,
                                                        move || {
                                                            text(move || i18n::tr(locale, "flasher.success_bt_step2"))
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(MUTED))
                                                        },
                                                    )),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .justify_end()
                                                    .gap_2()
                                                    .child(
                                                        button()
                                                            .on_press(move || close_done())
                                                            .child(
                                                                control().child(
                                                                    text(move || i18n::tr(locale, "flasher.done_close"))
                                                                        .text_size(px(12.0)),
                                                                ),
                                                            ),
                                                    )
                                                    .child(when(
                                                        move || is_wifi,
                                                        move || {
                                                            let go_ble = close_to_ble.clone();
                                                            button()
                                                                .on_press(move || {
                                                                    go_ble();
                                                                    ble_wizard.set(true);
                                                                })
                                                                .child(
                                                                    view()
                                                                        .px_4()
                                                                        .py_1()
                                                                        .rounded_md()
                                                                        .bg(rgb(MINT))
                                                                        .child(
                                                                            text(move || i18n::tr(locale, "flasher.next_ble_setup"))
                                                                                .text_size(px(12.0))
                                                                                .font_weight(FontWeight::MEDIUM)
                                                                                .text_color(rgb(0xffffff)),
                                                                        ),
                                                                )
                                                        },
                                                    )),
                                            )
                                    },
                                )),
                        ),
                )
        },
    )
}

fn trigger_verify(shared: Arc<Mutex<VerifyWorkerState>>, keep_prev_report: bool) {
    {
        let mut guard = shared.lock().unwrap();
        if guard.checking {
            return;
        }
        guard.checking = true;
        guard.error = None;
        if !keep_prev_report {
            guard.report = None;
        }
    }
    std::thread::spawn(move || {
        let res = verify_oem_controller();
        let mut guard = shared.lock().unwrap();
        guard.checking = false;
        guard.seq = guard.seq.wrapping_add(1);
        match res {
            Ok(rep) => guard.report = Some(rep),
            Err(err) => {
                if !keep_prev_report {
                    guard.error = Some(format!("{err:#}"));
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use wave_flasher::{
        FLASHLOADER_FCB_GET_VENDOR_ID, FLASHLOADER_FCB_W25Q128JW, RESTRICTED_IVT_FLASHLOADER,
        parse_ota_image, verify_artifact,
    };

    #[test]
    fn bundled_firmware_and_helpers_match_expected_sha256_and_ota_headers() {
        verify_artifact(
            FirmwareTarget::WifiGotham282115.entry(),
            BUNDLED_WIFI_282115,
        )
        .expect("Wi-Fi 282115 binary must match SHA-256");
        verify_artifact(
            FirmwareTarget::BluetoothBruce337784.entry(),
            BUNDLED_BT_337784,
        )
        .expect("Bluetooth 337784 binary must match SHA-256");
        verify_artifact(&RESTRICTED_IVT_FLASHLOADER, BUNDLED_FLASHLOADER)
            .expect("NXP flashloader binary must match SHA-256");
        verify_artifact(&FLASHLOADER_FCB_GET_VENDOR_ID, BUNDLED_FCB_GET_VENDOR_ID)
            .expect("FCB vendor ID binary must match SHA-256");
        verify_artifact(&FLASHLOADER_FCB_W25Q128JW, BUNDLED_FCB_W25Q128JW)
            .expect("FCB W25Q128JW binary must match SHA-256");

        parse_ota_image(BUNDLED_WIFI_282115).expect("Wi-Fi 282115 OTA header valid");
        parse_ota_image(BUNDLED_BT_337784).expect("Bluetooth 337784 OTA header valid");
    }

    #[test]
    fn video_url_encoding_handles_spaces_and_resolves_bundled_clips() {
        let mac_path = Path::new(
            "/Applications/StadiaWave Companion.app/Contents/Resources/assets/unlock-step1-plug.mp4",
        );
        assert_eq!(
            path_to_file_url(mac_path).as_deref(),
            Some(
                "file:///Applications/StadiaWave%20Companion.app/Contents/Resources/assets/unlock-step1-plug.mp4"
            )
        );
        assert!(find_bundled_video_url(VIDEO_STEP1_FILE).is_some());
        assert!(find_bundled_video_url(VIDEO_STEP2_FILE).is_some());
        let ble_url = find_bundled_video_url("ble-pair.mp4").expect("ble-pair.mp4 must resolve");
        assert!(ble_url.starts_with("file://"));
        assert!(ble_url.ends_with("ble-pair.mp4"));
    }

    #[test]
    fn bundled_unlock_voice_clips_decompress_and_parse() {
        let stages = [
            UnlockVoiceStage::Step1Plug,
            UnlockVoiceStage::Step2Combo,
            UnlockVoiceStage::Unlocked,
        ];
        let locales = [Locale::ZhHans, Locale::En];
        for locale in locales {
            for stage in stages {
                let wav =
                    decompress_voice_wav(stage, locale).expect("voice clip gzip must decompress");
                let (rate, samples) = wave_adapter::audio::parse_mono_pcm16_wav(&wav)
                    .expect("decompressed voice clip must be valid PCM16 WAV");
                assert_eq!(rate, 16_000, "{locale:?} {stage:?} rate mismatch");
                assert!(
                    samples.len() >= 16_000,
                    "{locale:?} {stage:?} clip unexpectedly short: {} samples",
                    samples.len()
                );
                let rms =
                    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
                assert!(
                    rms > 0.005,
                    "{locale:?} {stage:?} clip appears silent (rms={rms})"
                );
            }
        }
    }

    #[test]
    fn unlock_voice_tracker_handles_full_usb_lifecycle() {
        let oem = UsbDeviceState::OemController {
            serial_number: None,
            product: None,
        };
        let disc = UsbDeviceState::Disconnected;
        let sdp = UsbDeviceState::NxpSdp;

        let mut tracker = UnlockVoiceTracker::default();

        // Entering Step 2 while already plugged in -> play Step 1 (do not mark complete yet).
        assert_eq!(
            tracker.sync(true, &oem, Locale::ZhHans, true),
            UnlockVoiceAction::Play(UnlockVoiceStage::Step1Plug, Locale::ZhHans)
        );
        assert_eq!(
            tracker.sync(true, &oem, Locale::ZhHans, true),
            UnlockVoiceAction::None
        );

        // Unplugging -> stay on Step 1 silently (do not replay Voice 1).
        assert_eq!(
            tracker.sync(true, &disc, Locale::ZhHans, true),
            UnlockVoiceAction::None
        );
        assert_eq!(tracker.current_stage(), UnlockVoiceStage::Step1Plug);

        // Replugging after unplug -> immediately switch to Step 2 and play Voice 2.
        assert_eq!(
            tracker.sync(true, &oem, Locale::ZhHans, true),
            UnlockVoiceAction::Play(UnlockVoiceStage::Step2Combo, Locale::ZhHans)
        );
        assert_eq!(
            tracker.sync(true, &oem, Locale::ZhHans, true),
            UnlockVoiceAction::None
        );

        // Switching language while active -> replay current stage in new language.
        assert_eq!(
            tracker.sync(true, &oem, Locale::En, true),
            UnlockVoiceAction::Play(UnlockVoiceStage::Step2Combo, Locale::En)
        );

        // Muted -> suppress playback when entering Unlocked.
        assert_eq!(
            tracker.sync(true, &sdp, Locale::En, false),
            UnlockVoiceAction::None
        );
        assert_eq!(tracker.current_stage(), UnlockVoiceStage::Unlocked);
        assert_eq!(
            tracker.sync(true, &sdp, Locale::En, true),
            UnlockVoiceAction::None
        );

        // Leaving Step 2 -> Stop and reset.
        assert_eq!(
            tracker.sync(false, &sdp, Locale::En, true),
            UnlockVoiceAction::Stop
        );
        assert_eq!(
            tracker.sync(false, &sdp, Locale::En, true),
            UnlockVoiceAction::None
        );

        // Re-entering Step 2 already unlocked -> play Unlocked immediately.
        assert_eq!(
            tracker.sync(true, &sdp, Locale::En, true),
            UnlockVoiceAction::Play(UnlockVoiceStage::Unlocked, Locale::En)
        );
    }
}
