use std::path::PathBuf;

use anyhow::{Result, bail};
use wave_flasher::{
    FirmwareTarget, UsbDeviceState, detect_usb_state, flash_unlocked_controller,
    load_local_firmware, prepare_local_bundle, prepare_target_bundle, verify_oem_controller,
};

fn usage() {
    eprintln!("StadiaWave Controller Flasher CLI");
    eprintln!();
    eprintln!("Usage:");
    eprintln!(
        "  wave-flasher probe                      Detect USB Stadia Controller & read Verify info"
    );
    eprintln!("  wave-flasher inspect <file.bin>         Validate a Stadia OTA .bin image");
    eprintln!(
        "  wave-flasher flash wifi                 Flash official Wi-Fi 282115 to an unlocked controller"
    );
    eprintln!(
        "  wave-flasher flash bluetooth            Flash official Bluetooth 337784 to an unlocked controller"
    );
    eprintln!(
        "  wave-flasher flash <file.bin>           Flash a local verified .bin to an unlocked controller"
    );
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
                    println!(
                        "未检测到 USB 直连的 Stadia 手柄。请用 USB 数据线直连电脑（不要插在适配器上）。"
                    );
                }
                UsbDeviceState::NxpSdp => {
                    println!(
                        "手柄当前处于 NXP SDP 解锁模式 (1FC9:0135)，已准备好执行 flash 命令。"
                    );
                    println!("如需退出此模式：拔掉 USB 线并长按 Stadia 键 10 秒硬复位。");
                }
                UsbDeviceState::NxpFlashloader => {
                    println!(
                        "手柄当前处于 NXP Flashloader/mboot 模式 (15A2:0073)，已准备好执行 flash 命令。"
                    );
                    println!("如需退出此模式：拔掉 USB 线并长按 Stadia 键 10 秒硬复位。");
                }
                UsbDeviceState::OemController { .. } => {
                    let report = verify_oem_controller()?;
                    println!("Serial Number : {}", report.serial_number);
                    println!("Hardware Rev  : {:?}", report.hardware);
                    println!(
                        "Build Number  : {} ({})",
                        report.build_number,
                        report.mode.label()
                    );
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
            println!(
                "Has IVT       : {} ({} bytes)",
                info.has_ivt, info.ivt_length
            );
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
        "flash" => {
            let Some(target_arg) = args.next() else {
                bail!("请指定目标：wifi / bluetooth / <本地.bin路径>");
            };
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let bundle = match target_arg.as_str() {
                "wifi" => rt.block_on(prepare_target_bundle(
                    FirmwareTarget::WifiGotham282115,
                    |s| println!("[准备] {s}"),
                ))?,
                "bluetooth" => rt.block_on(prepare_target_bundle(
                    FirmwareTarget::BluetoothBruce337784,
                    |s| println!("[准备] {s}"),
                ))?,
                local => {
                    let (bytes, info, _) = load_local_firmware(&PathBuf::from(local))?;
                    println!(
                        "[本地镜像] Build={} 分区={} @ 0x{:08X}",
                        info.build_id_high, info.partition.name, info.partition.offset
                    );
                    rt.block_on(prepare_local_bundle(bytes, |s| println!("[准备] {s}")))?
                }
            };
            let mut last_pct = 255u8;
            flash_unlocked_controller(&bundle, |p| {
                if p.percent != last_pct {
                    last_pct = p.percent;
                    println!("[{:>3}%] {}", p.percent, p.message);
                }
            })?;
            println!("✓ 刷写完成！请拔掉 USB 线，长按 Stadia 键 4 秒开机。");
        }
        _ => {
            usage();
            bail!("未知子命令：{cmd}");
        }
    }

    Ok(())
}
