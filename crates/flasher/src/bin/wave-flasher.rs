use std::path::PathBuf;

use anyhow::{Result, bail};
use wave_flasher::{
    FirmwareTarget, UsbDeviceState, detect_usb_state, load_local_firmware, verify_oem_controller,
};

fn usage() {
    eprintln!("StadiaWave Controller Flasher CLI (Phase 1 — Read-Only)");
    eprintln!();
    eprintln!("Usage:");
    eprintln!("  wave-flasher probe               Detect USB-connected Stadia Controller & read Verify info");
    eprintln!("  wave-flasher inspect <file.bin>  Validate a Stadia OTA .bin image (magic, IVT, A/B partition, SHA-256)");
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(cmd) = args.next() else {
        usage();
        return Ok(());
    };

    match cmd.as_str() {
        "probe" => {
            let state = detect_usb_state();
            println!("USB State: {state:?}");
            match state {
                UsbDeviceState::Disconnected => {
                    println!("未检测到 USB 直连的 Stadia 手柄。请用 USB 数据线直连电脑（不要插在适配器上）。");
                }
                UsbDeviceState::NxpSdp => {
                    println!("手柄当前处于 NXP SDP 解锁模式 (1FC9:0135)，等待上传 flashloader。");
                    println!("如需退出此模式：拔掉 USB 线并长按 Stadia 键 10 秒硬复位。");
                }
                UsbDeviceState::NxpFlashloader => {
                    println!("手柄当前处于 NXP Flashloader/mboot 模式 (15A2:0073)。");
                    println!("如需退出此模式：拔掉 USB 线并长按 Stadia 键 10 秒硬复位。");
                }
                UsbDeviceState::OemController { .. } => {
                    let report = verify_oem_controller()?;
                    println!("Serial Number : {}", report.serial_number);
                    println!("Hardware Rev  : {:?}", report.hardware);
                    println!("Build Number  : {} ({})", report.build_number, report.mode.label());
                    match report.battery_percent {
                        Some(pct) => println!("Battery Level : {pct}%"),
                        None => println!("Battery Level : 无法读取（刷写前请人工确认电量 ≥ 20%）"),
                    }
                    println!(
                        "Wi-Fi 282115  : {}",
                        match report.check_allowed(FirmwareTarget::WifiGotham282115) {
                            Ok(()) => "允许刷写 ✓".to_owned(),
                            Err(e) => format!("已拦截：{e}"),
                        }
                    );
                    println!(
                        "BT 337784     : {}",
                        match report.check_allowed(FirmwareTarget::BluetoothBruce337784) {
                            Ok(()) => "允许刷写 ✓".to_owned(),
                            Err(e) => format!("已拦截：{e}"),
                        }
                    );
                }
            }
        }
        "inspect" => {
            let Some(path) = args.next() else {
                bail!("请指定要检查的 .bin 固件文件路径");
            };
            let path = PathBuf::from(path);
            let (_bytes, info, sha) = load_local_firmware(&path)?;
            println!("File          : {}", path.display());
            println!("Size          : {} bytes", info.total_size);
            println!("SHA-256       : {sha}");
            println!("Has IVT       : {} ({} bytes)", info.has_ivt, info.ivt_length);
            println!("Reset Handler : 0x{:08X}", info.reset_handler);
            println!(
                "Partition     : {} @ 0x{:08X} (boot_flag={:?})",
                info.partition.name, info.partition.offset, info.partition.boot_flag
            );
            println!(
                "Build Info ID : low={} high={}",
                info.build_id_low, info.build_id_high
            );
        }
        _ => {
            usage();
            bail!("未知子命令：{cmd}");
        }
    }

    Ok(())
}
