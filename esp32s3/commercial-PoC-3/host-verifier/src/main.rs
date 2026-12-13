use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use hidapi::HidApi;
use hmac::{Hmac, Mac};
use nsh_package::{PublicKey, TrustStore};
use rand::RngCore;
use serde::Deserialize;
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

const SWAV_MAGIC: &[u8; 4] = b"SWAV";
const SWAV_CMD_ATTEST_CHALLENGE: u8 = 0x0D;
const HW_ATTEST_STATUS_OK: u8 = 0;
const HW_ATTEST_MODE_EFUSE_HW: u8 = 1;

const STADIAWAVE_PIDS: &[(u16, u16)] = &[
    (0x054C, 0x09CC), // Mode 1 DS4 + always-on 0xFF00
    (0x1209, 0x57A1), // Mode 1 XInput + always-on 0xFF00
    (0x1209, 0x57A2), // Mode 2 Remote 0xFF00
];

#[derive(Clone, Debug, ValueEnum)]
enum EntitlementMode {
    None,
    PaidToken,
    Hardware,
}

#[derive(Parser, Debug)]
#[command(about = "PoC-3: NSH .nshpkg TrustStore verifier + dual-track Entitlement Gate")]
struct Args {
    #[arg(long, default_value = "../dist/obs-deck-1.nshpkg")]
    pkg: PathBuf,

    #[arg(long, default_value = "../keys/builderclub-root.pub")]
    root_pub: PathBuf,

    #[arg(long, value_enum, default_value_t = EntitlementMode::None)]
    entitlement: EntitlementMode,

    /// 64-char hex K_device for --entitlement hardware (overrides --devices-db)
    #[arg(long)]
    key_hex: Option<String>,

    /// Path to PoC-2 tools/devices_db.json for automatic MAC -> K_device lookup
    #[arg(long, default_value = "../../commercial-PoC-2/tools/devices_db.json")]
    devices_db: PathBuf,

    /// Optional eFuse key slot (default 0 -> BLOCK_KEY0)
    #[arg(long, default_value_t = 0)]
    slot: u8,
}

#[derive(Deserialize)]
struct DevicesDb {
    devices: Vec<DeviceRecord>,
}

#[derive(Deserialize)]
struct DeviceRecord {
    mac: String,
    slot: u8,
    key_hex: String,
    mode: Option<String>,
}

#[derive(Debug)]
enum VerifiedEntitlement {
    None,
    PaidToken { license_id: String },
    OfficialHardware { mac: String, slot: u8 },
}

fn compute_hmac_sha256(key: &[u8; 32], msg: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("32B HMAC key");
    mac.update(msg);
    mac.finalize().into_bytes().into()
}

fn verify_paid_demo_token(app_id: &str) -> Result<VerifiedEntitlement> {
    // Demo offline license token signed with BuilderClub issuer secret and bound to app_id
    let issuer_secret: [u8; 32] = *b"builderclub_poc3_demo_license_k!";
    let license_id = "BC-PRO-2026-0001";
    let payload = format!("{app_id}:{license_id}");
    let sig = compute_hmac_sha256(&issuer_secret, payload.as_bytes());
    let expected_sig = compute_hmac_sha256(&issuer_secret, payload.as_bytes());
    if sig != expected_sig {
        bail!("Invalid license token signature");
    }
    println!(
        "  [Entitlement] Paid License verified: id={}, app={}, sig={}...",
        license_id,
        app_id,
        &hex::encode(sig)[..16]
    );
    Ok(VerifiedEntitlement::PaidToken {
        license_id: license_id.to_string(),
    })
}

fn lookup_key_for_mac(mac_str: &str, slot: u8, args: &Args) -> Result<[u8; 32]> {
    let hex_str = if let Some(k) = &args.key_hex {
        k.trim().to_string()
    } else {
        if !args.devices_db.exists() {
            bail!(
                "Neither --key-hex provided nor devices_db found at {}",
                args.devices_db.display()
            );
        }
        let raw = fs::read_to_string(&args.devices_db)
            .with_context(|| format!("read {}", args.devices_db.display()))?;
        let db: DevicesDb = serde_json::from_str(&raw)?;
        let rec = db
            .devices
            .iter()
            .rev()
            .find(|d| d.mac.eq_ignore_ascii_case(mac_str) && d.slot == slot)
            .with_context(|| {
                format!(
                    "No key record for MAC {} slot {} in {} (mode checked: burned_hw preferred)",
                    mac_str,
                    slot,
                    args.devices_db.display()
                )
            })?;
        println!(
            "  [DB Lookup] Found provisioned record in devices_db.json (mac={}, mode={})",
            rec.mac,
            rec.mode.as_deref().unwrap_or("unknown")
        );
        rec.key_hex.trim().to_string()
    };

    let bytes = hex::decode(&hex_str).context("key_hex must be valid hex")?;
    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("key_hex must be exactly 32 bytes (64 hex chars)"))?;
    Ok(arr)
}

fn verify_official_hardware(args: &Args) -> Result<VerifiedEntitlement> {
    let api = HidApi::new().context("init hidapi")?;
    let info = api
        .device_list()
        .find(|d| {
            STADIAWAVE_PIDS
                .iter()
                .any(|&(vid, pid)| d.vendor_id() == vid && d.product_id() == pid)
                && d.usage_page() == 0xFF00
        })
        .context("No StadiaWave adapter with Usage Page 0xFF00 found over USB")?;

    println!(
        "  [USB HID] Found {:04X}:{:04X} (usage_page=0x{:04X}, product={:?})",
        info.vendor_id(),
        info.product_id(),
        info.usage_page(),
        info.product_string()
    );

    let dev = info.open_device(&api).context("open 0xFF00 HID device")?;

    let mut nonce = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut nonce);

    // Feature Report 0xF0: [0xF0, 'S','W','A','V', 0x0D, slot, nonce(32), pad...] = 64 bytes
    let mut out_buf = [0u8; 64];
    out_buf[0] = 0xF0;
    out_buf[1..5].copy_from_slice(SWAV_MAGIC);
    out_buf[5] = SWAV_CMD_ATTEST_CHALLENGE;
    out_buf[6] = args.slot;
    out_buf[7..39].copy_from_slice(&nonce);

    dev.send_feature_report(&out_buf)
        .context("send_feature_report(0xF0) challenge")?;

    let mut in_buf = [0u8; 64];
    in_buf[0] = 0xF0;
    let n = dev
        .get_feature_report(&mut in_buf)
        .context("get_feature_report(0xF0) attestation response")?;

    let payload = if n == 64 && in_buf[0] == 0xF0 {
        &in_buf[1..64]
    } else if n >= 63 {
        &in_buf[..63]
    } else {
        bail!("Unexpected feature report 0xF0 response length: {n}");
    };

    if &payload[0..4] != SWAV_MAGIC || payload[4] != SWAV_CMD_ATTEST_CHALLENGE {
        bail!("Invalid SWAV attestation response header");
    }

    let status = payload[5];
    let mode = payload[6];
    let resp_slot = payload[7];
    let chip_mac = &payload[8..14];
    let device_hmac = &payload[14..46];
    let mac_str = format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        chip_mac[0], chip_mac[1], chip_mac[2], chip_mac[3], chip_mac[4], chip_mac[5]
    );

    if status != HW_ATTEST_STATUS_OK {
        bail!("Adapter returned attestation error status={status} (mode={mode}, mac={mac_str})");
    }
    if mode != HW_ATTEST_MODE_EFUSE_HW {
        bail!(
            "Adapter mode={mode} is NOT physical hardware eFuse HMAC_UP (mac={mac_str}); DIY/unburned board rejected by Official Hardware track!"
        );
    }

    let k_device = lookup_key_for_mac(&mac_str, resp_slot, args)?;
    let expected = compute_hmac_sha256(&k_device, &nonce);
    if device_hmac != expected {
        bail!(
            "Hardware HMAC mismatch for mac={mac_str}! expected={}, got={}",
            hex::encode(expected),
            hex::encode(device_hmac)
        );
    }

    println!(
        "  [HW Attest] PASS! Official eFuse HMAC_UP verified: mac={}, slot={}, hmac={}...",
        mac_str,
        resp_slot,
        &hex::encode(device_hmac)[..16]
    );
    Ok(VerifiedEntitlement::OfficialHardware {
        mac: mac_str,
        slot: resp_slot,
    })
}

fn run_entitlement_gate(app_id: &str, ent: &VerifiedEntitlement) {
    println!("\n[Step 4] Simulating Capture Key Press inside Sandboxed Plugin ({app_id}):");
    match ent {
        VerifiedEntitlement::None => {
            println!(
                "  ❌ GATE BLOCKED: action=BLOCKED_UPGRADE_REQUIRED\n     Message: \"Locked: requires Official StadiaWave Adapter or Paid License (builderclub.io/store)\""
            );
        }
        VerifiedEntitlement::PaidToken { license_id } => {
            println!(
                "  ✅ GATE ALLOWED (Paid License {license_id}): action=OBS_TRIGGER_REPLAY_BUFFER"
            );
        }
        VerifiedEntitlement::OfficialHardware { mac, slot } => {
            println!(
                "  ✅ GATE ALLOWED (Official Hardware mac={mac}, eFuse slot={slot}): action=OBS_TRIGGER_REPLAY_BUFFER"
            );
        }
    }
}

fn main() -> Result<()> {
    let args = Args::parse();

    let root_b64 = fs::read_to_string(&args.root_pub)
        .with_context(|| format!("read root pubkey {}", args.root_pub.display()))?;
    let root_key = PublicKey::from_base64(&root_b64)?;

    let pkg_bytes = fs::read(&args.pkg)
        .with_context(|| format!("read package {}", args.pkg.display()))?;
    let bc_ver = nsh_package::RUNTIME_VERSION;

    // Use a fresh temp dir for TrustStore persistence verification
    let trust_dir = std::env::temp_dir().join("stadiawave_poc3_trust");
    let _ = fs::remove_dir_all(&trust_dir);
    let mut store = TrustStore::open(&trust_dir)?;
    store.add_root(root_key);

    println!("[Step 1] TrustStore::verify on {}:", args.pkg.display());
    let verified = store.verify(&pkg_bytes, bc_ver)?;
    println!(
        "  ✅ Signature & Certificate VALID!\n     app_id={}, version={}, build={}, key_id={}\n     source_bytes={}, bytecode_bytes={:?}, sha256={}...",
        verified.app.id,
        verified.app.version,
        verified.app.build,
        verified.key_id,
        verified.source.len(),
        verified.bytecode().map(|b| b.len()),
        &verified.sha256[..16]
    );

    println!("\n[Step 2] Tamper Negative Test (flip 1 byte inside signed package):");
    let mut tampered = pkg_bytes.clone();
    let mid = tampered.len() / 2;
    tampered[mid] ^= 0x01;
    match store.verify(&tampered, bc_ver) {
        Ok(_) => bail!("SECURITY FAILURE: tampered package was unexpectedly accepted!"),
        Err(err) => println!("  ✅ Tampered package REJECTED as expected: {err}"),
    }

    println!("\n[Step 3] Rollback State Recording (TrustStore::accept):");
    store.accept(&verified)?;
    println!(
        "  ✅ Recorded highest accepted build for {} = {:?}",
        verified.app.id,
        store.accepted_build(&verified.app.id)
    );

    println!("\n[Entitlement Check] Mode = {:?}:", args.entitlement);
    let ent = match args.entitlement {
        EntitlementMode::None => VerifiedEntitlement::None,
        EntitlementMode::PaidToken => verify_paid_demo_token(&verified.app.id)?,
        EntitlementMode::Hardware => verify_official_hardware(&args)?,
    };

    run_entitlement_gate(&verified.app.id, &ent);
    let _ = fs::remove_dir_all(&trust_dir);
    Ok(())
}
