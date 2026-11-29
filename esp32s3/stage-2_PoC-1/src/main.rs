use std::io::{self, BufRead};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use hidapi::{HidApi, HidDevice};

const VID_DS4: u16 = 0x054C;
const PID_DS4: u16 = 0x09CC;
const VID_STADIAWAVE: u16 = 0x1209;
const PID_XINPUT: u16 = 0x57A1;
const PID_REMOTE: u16 = 0x57A2;

const REPORT_ID_REMOTE_IN: u8 = 0x10;
const REPORT_ID_REMOTE_OUT: u8 = 0x20;
const REPORT_ID_FEATURE_CTRL: u8 = 0xF0;

const SWAV_MAGIC: &[u8; 4] = b"SWAV";
const CMD_ENTER_REMOTE: u8 = 0x01;
const CMD_RETURN_GAMEPAD: u8 = 0x02;
const CMD_RUMBLE: u8 = 0x03;
const CMD_MIC_MODE: u8 = 0x04;
const CMD_BLE_PROV: u8 = 0x05;

const BUTTON_NAMES: [(u32, &str); 17] = [
    (0, "DPadUp"),
    (1, "DPadDown"),
    (2, "DPadLeft"),
    (3, "DPadRight"),
    (4, "Menu"),
    (5, "Options"),
    (6, "L3"),
    (7, "R3"),
    (8, "L1"),
    (9, "R1"),
    (10, "Assistant"),
    (11, "Capture"),
    (12, "A"),
    (13, "B"),
    (14, "X"),
    (15, "Y"),
    (16, "Stadia"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RemoteReport {
    proto_ver: u8,
    seq: u8,
    flags: u8,
    buttons: u32,
    lx: i16,
    ly: i16,
    rx: i16,
    ry: i16,
    l2: u8,
    r2: u8,
    battery_pct: u8,
    gamepad_mode: u8,
}

impl RemoteReport {
    fn parse(buf: &[u8]) -> Option<Self> {
        if buf.len() < 20 || buf[0] != REPORT_ID_REMOTE_IN {
            return None;
        }
        Some(Self {
            proto_ver: buf[1],
            seq: buf[2],
            flags: buf[3],
            buttons: u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]),
            lx: i16::from_le_bytes([buf[8], buf[9]]),
            ly: i16::from_le_bytes([buf[10], buf[11]]),
            rx: i16::from_le_bytes([buf[12], buf[13]]),
            ry: i16::from_le_bytes([buf[14], buf[15]]),
            l2: buf[16],
            r2: buf[17],
            battery_pct: buf[18],
            gamepad_mode: buf[19],
        })
    }

    fn format_buttons(&self) -> String {
        let mut names = Vec::new();
        for &(bit, name) in &BUTTON_NAMES {
            if (self.buttons & (1u32 << bit)) != 0 {
                names.push(name);
            }
        }
        if names.is_empty() {
            "-".to_string()
        } else {
            names.join("+")
        }
    }

    fn format_flags(&self) -> String {
        let ready = (self.flags & 0x01) != 0;
        let headset = (self.flags & 0x02) != 0;
        let mic_on = (self.flags & 0x04) != 0;
        let charging = (self.flags & 0x08) != 0;
        let rumble = (self.flags & 0x10) != 0;
        let batt = if self.battery_pct == 0xFF {
            "??%".to_string()
        } else {
            format!("{}%", self.battery_pct)
        };
        let fb = if self.gamepad_mode == 1 { "XInput" } else { "DS4" };
        format!(
            "ready={} headset={} mic={} chg={} rumble={} batt={} fallback={}",
            ready, headset, mic_on, charging, rumble, batt, fb
        )
    }
}

fn build_cmd_report(report_id: u8, cmd: u8, args: &[u8]) -> [u8; 64] {
    let mut buf = [0u8; 64];
    buf[0] = report_id;
    buf[1..5].copy_from_slice(SWAV_MAGIC);
    buf[5] = cmd;
    let copy_len = args.len().min(64 - 6);
    buf[6..6 + copy_len].copy_from_slice(&args[..copy_len]);
    buf
}

fn open_remote_hid(api: &HidApi) -> Option<HidDevice> {
    for info in api.device_list() {
        if info.vendor_id() == VID_STADIAWAVE && info.product_id() == PID_REMOTE {
            if let Ok(dev) = info.open_device(api) {
                return Some(dev);
            }
        }
    }
    None
}

fn try_wake_from_ds4(api: &HidApi) -> Result<bool, String> {
    for info in api.device_list() {
        if info.vendor_id() == VID_DS4 && info.product_id() == PID_DS4 {
            let product = info.product_string().unwrap_or("");
            let mfg = info.manufacturer_string().unwrap_or("");
            if !product.contains("StadiaWave") && !mfg.contains("StadiaWave") {
                continue;
            }
            println!(
                "[wake] Found DS4 adapter ({:04X}:{:04X} \"{}\" / \"{}\"), sending Feature 0xF0 ENTER_REMOTE...",
                info.vendor_id(),
                info.product_id(),
                mfg,
                product
            );
            let dev = info
                .open_device(api)
                .map_err(|e| format!("Failed to open DS4 HID: {e}"))?;
            let report = build_cmd_report(REPORT_ID_FEATURE_CTRL, CMD_ENTER_REMOTE, &[]);
            dev.send_feature_report(&report)
                .map_err(|e| format!("send_feature_report(0xF0) failed: {e}"))?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn try_wake_from_xinput_winusb() -> Result<bool, String> {
    let devices = nusb::list_devices().map_err(|e| format!("nusb::list_devices failed: {e}"))?;
    for info in devices {
        if info.vendor_id() == VID_STADIAWAVE && info.product_id() == PID_XINPUT {
            println!(
                "[wake] Found XInput adapter ({:04X}:{:04X}), sending WinUSB Vendor Control bRequest=0x57...",
                info.vendor_id(),
                info.product_id()
            );
            let dev = info
                .open()
                .map_err(|e| format!("Failed to open XInput USB device: {e}"))?;
            let itf = dev
                .claim_interface(5)
                .map_err(|e| format!("Failed to claim WinUSB Interface 5: {e}"))?;
            let ctrl = nusb::transfer::Control {
                control_type: nusb::transfer::ControlType::Vendor,
                recipient: nusb::transfer::Recipient::Interface,
                request: 0x57,
                value: 0x0001,
                index: 5,
            };
            itf.control_out_blocking(ctrl, &[], Duration::from_secs(2))
                .map_err(|e| format!("WinUSB Vendor Control 0x57 failed: {e}"))?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn send_return_gamepad(dev: &HidDevice) {
    let rep = build_cmd_report(REPORT_ID_REMOTE_OUT, CMD_RETURN_GAMEPAD, &[]);
    match dev.write(&rep) {
        Ok(_) => println!("[cmd] Sent CMD_RETURN_GAMEPAD -> adapter returning to Gamepad mode."),
        Err(e) => eprintln!("[cmd] Failed to send CMD_RETURN_GAMEPAD: {e}"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let no_return = args.iter().any(|a| a == "--no-return");
    let return_only = args.iter().any(|a| a == "--return-only");
    let rumble_on_connect = args.iter().any(|a| a == "--rumble-on-connect");

    println!("=== StadiaWave Stage-2 PoC-1 (Remote HID Verification CLI) ===");

    let mut api = HidApi::new().expect("Failed to initialize HidApi");

    let remote_dev = if let Some(dev) = open_remote_hid(&api) {
        println!("[info] Adapter is already in StadiaWave Remote mode (1209:57A2).");
        dev
    } else {
        if return_only {
            println!("[info] Adapter is not in Remote mode (1209:57A2); nothing to return.");
            return;
        }
        let mut woke = false;
        match try_wake_from_ds4(&api) {
            Ok(true) => woke = true,
            Ok(false) => {}
            Err(e) => eprintln!("[warn] DS4 wake attempt failed: {e}"),
        }
        if !woke {
            match try_wake_from_xinput_winusb() {
                Ok(true) => woke = true,
                Ok(false) => {}
                Err(e) => eprintln!("[warn] XInput WinUSB wake attempt failed: {e}"),
            }
        }
        if !woke {
            eprintln!("[error] No StadiaWave Adapter found (checked 1209:57A2, 054C:09CC, 1209:57A1).");
            std::process::exit(1);
        }

        println!("[wait] Waiting up to 5s for 1209:57A2 (StadiaWave Remote) to enumerate...");
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut found = None;
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(150));
            let _ = api.refresh_devices();
            if let Some(dev) = open_remote_hid(&api) {
                found = Some(dev);
                break;
            }
        }
        match found {
            Some(dev) => {
                println!("[ok] Connected to StadiaWave Remote (1209:57A2)!");
                dev
            }
            None => {
                eprintln!("[error] Timed out waiting for 1209:57A2 to appear after wake.");
                std::process::exit(2);
            }
        }
    };

    if return_only {
        send_return_gamepad(&remote_dev);
        return;
    }

    // Read Feature Report 0xF0 status
    let mut feat = [0u8; 64];
    feat[0] = REPORT_ID_FEATURE_CTRL;
    if let Ok(n) = remote_dev.get_feature_report(&mut feat) {
        if n >= 7 && &feat[1..5] == SWAV_MAGIC {
            println!(
                "[feat 0xF0] proto=v{}, cur_mode={}, fallback_gamepad_mode={}",
                feat[5], feat[6], feat[7]
            );
        }
    }

    if rumble_on_connect {
        let rep = build_cmd_report(REPORT_ID_REMOTE_OUT, CMD_RUMBLE, &[180, 180, 250, 0]);
        let _ = remote_dev.write(&rep);
        println!("[cmd] Sent initial test rumble (180/180, 250ms).");
    }

    let running = Arc::new(AtomicBool::new(true));
    let r_flag = running.clone();
    let _ = ctrlc::set_handler(move || {
        r_flag.store(false, Ordering::SeqCst);
    });

    println!("Interactive commands (type + Enter):");
    println!("  r       -> Rumble pulse (left=200, right=200, 300ms)");
    println!("  m0      -> Force Mic OFF");
    println!("  m1      -> Force Mic ON");
    println!("  m2      -> Auto PTT Mic (default)");
    println!("  ble     -> Trigger BLE Wi-Fi provisioning");
    println!("  q       -> Return to Gamepad mode & quit (Ctrl+C also returns)");
    println!("Listening for 100Hz Remote Input Report (0x10)...");

    let (cmd_tx, cmd_rx) = mpsc::channel::<String>();
    thread::spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines().flatten() {
            let trimmed = line.trim().to_lowercase();
            if cmd_tx.send(trimmed.clone()).is_err() || trimmed == "q" {
                break;
            }
        }
    });

    let mut buf = [0u8; 64];
    let mut last: Option<RemoteReport> = None;
    let mut pkt_count: u64 = 0;
    let mut last_rate_ts = Instant::now();

    while running.load(Ordering::SeqCst) {
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd.as_str() {
                "r" => {
                    let dur: u16 = 300;
                    let d = dur.to_le_bytes();
                    let rep = build_cmd_report(REPORT_ID_REMOTE_OUT, CMD_RUMBLE, &[200, 200, d[0], d[1]]);
                    match remote_dev.write(&rep) {
                        Ok(_) => println!("[cmd] Rumble 200/200 for 300ms sent"),
                        Err(e) => eprintln!("[cmd] Rumble write error: {e}"),
                    }
                }
                "m0" | "m1" | "m2" => {
                    let mode = match cmd.as_str() {
                        "m0" => 0u8,
                        "m1" => 1u8,
                        _ => 2u8,
                    };
                    let rep = build_cmd_report(REPORT_ID_REMOTE_OUT, CMD_MIC_MODE, &[mode]);
                    match remote_dev.write(&rep) {
                        Ok(_) => println!("[cmd] Mic mode -> {mode} sent"),
                        Err(e) => eprintln!("[cmd] Mic mode write error: {e}"),
                    }
                }
                "ble" => {
                    let rep = build_cmd_report(REPORT_ID_REMOTE_OUT, CMD_BLE_PROV, &[]);
                    let _ = remote_dev.write(&rep);
                    println!("[cmd] BLE provisioning trigger sent");
                }
                "q" => {
                    running.store(false, Ordering::SeqCst);
                    break;
                }
                "" => {}
                other => println!("[help] Unknown command: '{other}' (use r, m0, m1, m2, ble, q)"),
            }
        }

        if !running.load(Ordering::SeqCst) {
            break;
        }

        match remote_dev.read_timeout(&mut buf, 50) {
            Ok(n) if n > 0 => {
                pkt_count += 1;
                if let Some(rep) = RemoteReport::parse(&buf[..n]) {
                    let changed = match last {
                        None => true,
                        Some(prev) => {
                            prev.buttons != rep.buttons
                                || prev.flags != rep.flags
                                || prev.battery_pct != rep.battery_pct
                                || prev.gamepad_mode != rep.gamepad_mode
                                || prev.l2.abs_diff(rep.l2) > 4
                                || prev.r2.abs_diff(rep.r2) > 4
                                || prev.lx.abs_diff(rep.lx) > 1200
                                || prev.ly.abs_diff(rep.ly) > 1200
                                || prev.rx.abs_diff(rep.rx) > 1200
                                || prev.ry.abs_diff(rep.ry) > 1200
                        }
                    };
                    if changed {
                        println!(
                            "[0x10 seq={:3}] btns=[{}] L=({:6},{:6}) R=({:6},{:6}) trig=({:3},{:3}) | {}",
                            rep.seq,
                            rep.format_buttons(),
                            rep.lx,
                            rep.ly,
                            rep.rx,
                            rep.ry,
                            rep.l2,
                            rep.r2,
                            rep.format_flags()
                        );
                        last = Some(rep);
                    }
                }
                if last_rate_ts.elapsed() >= Duration::from_secs(5) {
                    let hz = pkt_count as f64 / last_rate_ts.elapsed().as_secs_f64();
                    println!("[stats] Remote HID stream rate: {:.1} Hz", hz);
                    pkt_count = 0;
                    last_rate_ts = Instant::now();
                }
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("[warn] HID read error (adapter unplugged?): {e}");
                break;
            }
        }
    }

    if !no_return {
        send_return_gamepad(&remote_dev);
        thread::sleep(Duration::from_millis(100));
    }
    println!("Done.");
}
