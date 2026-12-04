use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use hidapi::{HidApi, HidDevice};

use crate::probe::{NXP_SDP_PID, NXP_SDP_VID};

const SDP_CMD_WRITE_FILE: u16 = 0x0404;
const SDP_CMD_JUMP_ADDRESS: u16 = 0x0B0B;
const FLASHLOADER_LOAD_ADDR: u32 = 0x2000_0000;
const FLASHLOADER_JUMP_ADDR: u32 = 0x2000_0400;

/// Parse a raw USB HID report descriptor to find the exact byte length of each
/// Output Report ID (excluding the leading 1-byte Report ID prefix).
pub(crate) fn parse_output_report_lengths(desc: &[u8]) -> HashMap<u8, usize> {
    let mut lengths: HashMap<u8, usize> = HashMap::new();
    let mut report_id: u8 = 0;
    let mut report_size: usize = 0;
    let mut report_count: usize = 0;
    let mut i = 0;
    while i < desc.len() {
        let b = desc[i];
        if b == 0xFE {
            // Long item
            if i + 2 >= desc.len() {
                break;
            }
            let data_len = desc[i + 1] as usize;
            i += 3 + data_len;
            continue;
        }
        let size_code = b & 0x03;
        let data_len = match size_code {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 4,
        };
        if i + 1 + data_len > desc.len() {
            break;
        }
        let val: u32 = match data_len {
            0 => 0,
            1 => desc[i + 1] as u32,
            2 => u16::from_le_bytes([desc[i + 1], desc[i + 2]]) as u32,
            4 => u32::from_le_bytes([desc[i + 1], desc[i + 2], desc[i + 3], desc[i + 4]]),
            _ => 0,
        };
        let item_type = (b >> 2) & 0x03;
        let item_tag = (b >> 4) & 0x0F;
        match (item_type, item_tag) {
            (1, 7) => report_size = val as usize,  // Global: Report Size
            (1, 8) => report_id = val as u8,       // Global: Report ID
            (1, 9) => report_count = val as usize, // Global: Report Count
            (0, 9) => {
                // Main: Output item -> accumulate bits for current report_id
                let bits = report_size * report_count;
                *lengths.entry(report_id).or_insert(0) += bits;
            }
            _ => {}
        }
        i += 1 + data_len;
    }
    for bits in lengths.values_mut() {
        *bits /= 8;
    }
    lengths
}

pub(crate) fn output_report_len(dev: &HidDevice, report_id: u8, fallback: usize) -> usize {
    let mut desc = [0u8; 4096];
    match dev.get_report_descriptor(&mut desc) {
        Ok(n) if n > 0 => parse_output_report_lengths(&desc[..n])
            .get(&report_id)
            .copied()
            .filter(|&len| len > 0)
            .unwrap_or(fallback),
        _ => fallback,
    }
}

/// Build the 16-byte big-endian NXP SDP command packet (without the leading Report ID byte).
pub(crate) fn build_sdp_command(
    cmd: u16,
    address: u32,
    format: u8,
    count: u32,
    data: u32,
) -> [u8; 16] {
    let mut buf = [0u8; 16];
    buf[0..2].copy_from_slice(&cmd.to_be_bytes());
    buf[2..6].copy_from_slice(&address.to_be_bytes());
    buf[6] = format;
    buf[7..11].copy_from_slice(&count.to_be_bytes());
    buf[11..15].copy_from_slice(&data.to_be_bytes());
    buf[15] = 0;
    buf
}

fn send_sdp_command(
    dev: &HidDevice,
    report1_len: usize,
    cmd: u16,
    address: u32,
    count: u32,
) -> Result<()> {
    let mut pkt = vec![0u8; 1 + report1_len.max(16)];
    pkt[0] = 1; // Output Report ID 1
    let payload = build_sdp_command(cmd, address, 0, count, 0);
    pkt[1..17].copy_from_slice(&payload);
    dev.write(&pkt)
        .with_context(|| format!("发送 NXP SDP 指令 0x{cmd:04X} 失败"))?;
    Ok(())
}

/// Upload `restricted_ivt_flashloader.bin` over NXP SDP (`1FC9:0135`) into RAM
/// at `0x2000_0000` and jump to `0x2000_0400` so the controller re-enumerates
/// in NXP mboot / flashloader mode (`15A2:0073`).
pub fn upload_flashloader(flashloader: &[u8]) -> Result<()> {
    ensure!(!flashloader.is_empty(), "flashloader 镜像为空");
    let api = HidApi::new().context("初始化 HID 接口失败")?;
    let dev = api
        .open(NXP_SDP_VID, NXP_SDP_PID)
        .context("无法打开 NXP SDP 设备 (1FC9:0135)，请确认手柄已解锁进入刷机模式")?;

    let report1_len = output_report_len(&dev, 1, 16);
    let report2_len = output_report_len(&dev, 2, 1024);
    log::info!(
        "Opened NXP SDP 1FC9:0135 (report1={}B, report2={}B), uploading {}B flashloader",
        report1_len,
        report2_len,
        flashloader.len()
    );

    // 1. WRITE_FILE to 0x2000_0000
    send_sdp_command(
        &dev,
        report1_len,
        SDP_CMD_WRITE_FILE,
        FLASHLOADER_LOAD_ADDR,
        flashloader.len() as u32,
    )?;

    // 2. Stream flashloader chunks via Output Report ID 2
    let mut pkt = vec![0u8; 1 + report2_len];
    for chunk in flashloader.chunks(report2_len) {
        pkt.fill(0);
        pkt[0] = 2;
        pkt[1..1 + chunk.len()].copy_from_slice(chunk);
        dev.write(&pkt)
            .context("写入 flashloader 数据块失败（请勿拔掉 USB 线）")?;
    }

    // 3. Wait for Input Report ID 4 (SDP completion status)
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut in_buf = [0u8; 64];
    let mut status = None;
    while Instant::now() < deadline {
        let n = dev
            .read_timeout(&mut in_buf, 500)
            .context("读取 NXP SDP 响应失败")?;
        if n >= 5 && in_buf[0] == 4 {
            let code = u32::from_be_bytes([in_buf[1], in_buf[2], in_buf[3], in_buf[4]]);
            status = Some(code);
            break;
        }
    }
    let Some(code) = status else {
        bail!("等待 NXP SDP 加载响应超时");
    };
    log::info!("NXP SDP WRITE_FILE status = 0x{code:08X}");

    // 4. JUMP_ADDRESS to 0x2000_0400 -> device re-enumerates as 15A2:0073
    let _ = send_sdp_command(
        &dev,
        report1_len,
        SDP_CMD_JUMP_ADDRESS,
        FLASHLOADER_JUMP_ADDR,
        0,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_exact_big_endian_sdp_commands() {
        let wr = build_sdp_command(SDP_CMD_WRITE_FILE, FLASHLOADER_LOAD_ADDR, 0, 100_672, 0);
        assert_eq!(&wr[0..2], &[0x04, 0x04]);
        assert_eq!(&wr[2..6], &[0x20, 0x00, 0x00, 0x00]);
        assert_eq!(wr[6], 0);
        assert_eq!(&wr[7..11], &100_672u32.to_be_bytes());
        assert_eq!(&wr[11..16], &[0, 0, 0, 0, 0]);

        let jmp = build_sdp_command(SDP_CMD_JUMP_ADDRESS, FLASHLOADER_JUMP_ADDR, 0, 0, 0);
        assert_eq!(&jmp[0..2], &[0x0B, 0x0B]);
        assert_eq!(&jmp[2..6], &[0x20, 0x00, 0x04, 0x00]);
    }
}
