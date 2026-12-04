use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use hidapi::{HidApi, HidDevice};

use crate::{
    catalog::parse_ota_image,
    probe::{NXP_MBOOT_PID, NXP_MBOOT_VID},
    sdp::output_report_len,
};

const CMD_FLASH_ERASE_REGION: u8 = 2;
const CMD_READ_MEMORY: u8 = 3;
const CMD_WRITE_MEMORY: u8 = 4;
const CMD_FILL_MEMORY: u8 = 5;
const CMD_RESET: u8 = 11;
const CMD_CONFIGURE_MEMORY: u8 = 17;

const RESP_GENERIC: u8 = 160; // 0xA0
const RESP_READ_MEMORY: u8 = 163; // 0xA3

const FLEXSPI_MEM_ID: u32 = 9;
const FCB_RAM_ADDR: u32 = 0x0000_2000; // 8192
const IVT_FLASH_ADDR: u32 = 0x6000_1000; // 1610616832
const MCU_ID_ADDR: u32 = 0x400D_8260; // 1074627168
const FLEXSPI_BASE: u32 = 0x402A_8000; // 1076527104
const FLEXSPI_RFDR_ADDR: u32 = 0x402A_8100; // 1076527360
const GPR_FLAG_0: u32 = 0x400F_8030; // 1074757680
const GPR_FLAG_1: u32 = 0x400F_8034; // 1074757684
const GPR_FLAG_2: u32 = 0x400F_8038; // 1074757688

const ERASE_CHUNK: u32 = 16_384;
const WRITE_CHUNK: usize = 512;

#[derive(Clone, Debug)]
pub struct FlashProgress {
    pub percent: u8,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashChip {
    Winbond16m,
    Giga16m,
}

impl FlashChip {
    fn from_vendor_id(v: u32) -> Result<Self> {
        match v {
            6088 => Ok(Self::Giga16m),    // 0x17C8
            6127 => Ok(Self::Winbond16m), // 0x17EF
            other => bail!("未识别的 Flash 芯片型号 0x{other:04X}"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Winbond16m => "Winbond-16m",
            Self::Giga16m => "Giga-16m",
        }
    }
}

struct MbootClient {
    dev: HidDevice,
    report1_len: usize,
    report2_len: usize,
}

#[derive(Debug)]
struct CommandReply {
    tag: u8,
    flags: u8,
    params: Vec<u32>,
}

/// Build an mboot command payload: `[tag, flags, 0, param_count, params_le...]`.
pub(crate) fn encode_mboot_command(tag: u8, flags: u8, params: &[u32]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(4 + params.len() * 4);
    buf.push(tag);
    buf.push(flags);
    buf.push(0);
    buf.push(params.len() as u8);
    for &p in params {
        buf.extend_from_slice(&p.to_le_bytes());
    }
    buf
}

/// Wrap an mboot payload in a HID report frame: `[report_id, 0x00, len_lo, len_hi, payload...]`.
pub(crate) fn wrap_hid_packet(report_id: u8, report_len: usize, payload: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        3 + payload.len() <= report_len,
        "mboot 负载 ({} 字节) 超出 HID 报告长度 ({} 字节)",
        payload.len(),
        report_len
    );
    let mut pkt = vec![0u8; 1 + report_len];
    pkt[0] = report_id;
    pkt[1] = 0;
    let len_bytes = (payload.len() as u16).to_le_bytes();
    pkt[2] = len_bytes[0];
    pkt[3] = len_bytes[1];
    pkt[4..4 + payload.len()].copy_from_slice(payload);
    Ok(pkt)
}

/// Unwrap an incoming mboot HID report (`in_buf[0]` is report_id 3 or 4).
pub(crate) fn unwrap_hid_packet(in_buf: &[u8]) -> Result<(u8, Vec<u8>)> {
    ensure!(in_buf.len() >= 4, "mboot 响应包过短");
    let report_id = in_buf[0];
    let len = u16::from_le_bytes([in_buf[2], in_buf[3]]) as usize;
    ensure!(
        4 + len <= in_buf.len(),
        "mboot 响应包被截断（声明 {len} 字节，实际 {} 字节）",
        in_buf.len() - 4
    );
    Ok((report_id, in_buf[4..4 + len].to_vec()))
}

fn parse_command_reply(payload: &[u8]) -> Result<CommandReply> {
    ensure!(payload.len() >= 4, "mboot 命令回复过短");
    let tag = payload[0];
    let flags = payload[1];
    let count = payload[3] as usize;
    ensure!(payload.len() >= 4 + count * 4, "mboot 命令回复参数被截断");
    let mut params = Vec::with_capacity(count);
    for i in 0..count {
        let o = 4 + i * 4;
        params.push(u32::from_le_bytes([
            payload[o],
            payload[o + 1],
            payload[o + 2],
            payload[o + 3],
        ]));
    }
    Ok(CommandReply { tag, flags, params })
}

impl MbootClient {
    fn open() -> Result<Self> {
        let api = HidApi::new().context("初始化 HID 接口失败")?;
        let dev = api
            .open(NXP_MBOOT_VID, NXP_MBOOT_PID)
            .context("无法打开 NXP Flashloader (15A2:0073)")?;
        let report1_len = output_report_len(&dev, 1, 56);
        let report2_len = output_report_len(&dev, 2, 1020);
        log::info!(
            "Opened NXP mboot 15A2:0073 (report1={}B, report2={}B)",
            report1_len,
            report2_len
        );
        Ok(Self {
            dev,
            report1_len,
            report2_len,
        })
    }

    fn read_packet_raw(&self, timeout: Duration) -> Result<(u8, Vec<u8>, Vec<u8>)> {
        let deadline = Instant::now() + timeout;
        let mut buf = vec![0u8; 1040];
        while Instant::now() < deadline {
            let n = self
                .dev
                .read_timeout(&mut buf, 500)
                .context("读取 mboot HID 响应失败（请勿拔掉 USB 线）")?;
            if n > 0 {
                let raw = buf[..n].to_vec();
                let (rid, payload) = unwrap_hid_packet(&raw)?;
                return Ok((rid, payload, raw));
            }
        }
        bail!("等待 NXP mboot 响应超时")
    }

    fn read_packet(&self, timeout: Duration) -> Result<(u8, Vec<u8>)> {
        let (rid, payload, _) = self.read_packet_raw(timeout)?;
        Ok((rid, payload))
    }

    fn read_generic_response(&self, timeout: Duration) -> Result<()> {
        let (rid, payload) = self.read_packet(timeout)?;
        ensure!(
            rid == 3,
            "期望 mboot 命令回复 (Report 3)，收到 Report {rid}"
        );
        let reply = parse_command_reply(&payload)?;
        if reply.tag == RESP_GENERIC {
            let status = reply.params.first().copied().unwrap_or(0);
            let cmd = reply.params.get(1).copied().unwrap_or(0);
            ensure!(status == 0, "mboot 指令 {cmd} 执行失败，状态码 {status}");
        }
        Ok(())
    }

    fn send_command(&self, tag: u8, flags: u8, params: &[u32], timeout: Duration) -> Result<()> {
        let payload = encode_mboot_command(tag, flags, params);
        let pkt = wrap_hid_packet(1, self.report1_len, &payload)?;
        self.dev
            .write(&pkt)
            .with_context(|| format!("发送 mboot 指令 {tag} 失败"))?;
        self.read_generic_response(timeout)
    }

    fn read_u32(&self, addr: u32) -> Result<u32> {
        let payload = encode_mboot_command(CMD_READ_MEMORY, 0, &[addr, 4, 0]);
        let pkt = wrap_hid_packet(1, self.report1_len, &payload)?;
        self.dev
            .write(&pkt)
            .with_context(|| format!("发送 ReadMemory(0x{addr:08X}) 失败"))?;

        let timeout = Duration::from_secs(5);
        // 1. ReadMemoryResponse (Report 3, tag 0xA3, flags & 1 = has data)
        let (rid, resp_payload, resp_raw) = self.read_packet_raw(timeout)?;
        ensure!(rid == 3, "ReadMemory 期望 Report 3，收到 Report {rid}");
        let reply = parse_command_reply(&resp_payload)?;
        ensure!(
            reply.tag == RESP_READ_MEMORY,
            "ReadMemory 期望回复 0xA3，收到 0x{:02X} (raw={})",
            reply.tag,
            hex::encode(&resp_raw[..resp_raw.len().min(20)])
        );
        let status = reply.params.first().copied().unwrap_or(0);
        ensure!(
            status == 0,
            "ReadMemory(0x{addr:08X}) 失败，状态码 {status}"
        );
        ensure!(
            (reply.flags & 1) != 0,
            "ReadMemory(0x{addr:08X}) 未携带数据阶段"
        );

        // 2. Data packet(s) (Report 4) until final GenericResponse (Report 3)
        let mut collected = Vec::with_capacity(4);
        let mut last_r4_raw = Vec::new();
        loop {
            let (rid, payload, raw) = self.read_packet_raw(timeout)?;
            match rid {
                4 => {
                    last_r4_raw = raw;
                    collected.extend_from_slice(&payload);
                }
                3 => {
                    let final_reply = parse_command_reply(&payload)?;
                    if final_reply.tag == RESP_GENERIC {
                        let st = final_reply.params.first().copied().unwrap_or(0);
                        let cmd = final_reply.params.get(1).copied().unwrap_or(0);
                        ensure!(
                            st == 0,
                            "ReadMemory(0x{addr:08X}) 结束状态失败：cmd={cmd}, status={st}"
                        );
                    }
                    break;
                }
                other => bail!("ReadMemory 收到意外 Report {other}"),
            }
        }
        ensure!(
            collected.len() == 4,
            "ReadMemory(0x{addr:08X}) 返回长度 {} != 4 (0xA3 params={:?}, r4={})",
            collected.len(),
            reply.params,
            hex::encode(&last_r4_raw[..last_r4_raw.len().min(20)])
        );
        let value = u32::from_le_bytes([collected[0], collected[1], collected[2], collected[3]]);
        Ok(value)
    }

    fn write_u32(&self, addr: u32, value: u32) -> Result<()> {
        self.send_command(
            CMD_FILL_MEMORY,
            0,
            &[addr, 4, value],
            Duration::from_secs(5),
        )
    }

    fn rmw_flexspi(&self, offset: u32, value: u32, read_modify_write: bool) -> Result<()> {
        let addr = FLEXSPI_BASE + offset;
        if read_modify_write {
            let current = self.read_u32(addr)?;
            let next = current | value;
            if next == current {
                return Ok(());
            }
            self.write_u32(addr, next)
        } else {
            self.write_u32(addr, value)
        }
    }

    fn configure_flexspi(&self) -> Result<()> {
        self.send_command(
            CMD_CONFIGURE_MEMORY,
            0,
            &[FLEXSPI_MEM_ID, FCB_RAM_ADDR],
            Duration::from_secs(5),
        )
    }

    fn erase_region(&self, mut addr: u32, total: u32, mut on_pct: impl FnMut(f32)) -> Result<()> {
        let mut remaining = total;
        while remaining > 0 {
            let chunk = remaining.min(ERASE_CHUNK);
            self.send_command(
                CMD_FLASH_ERASE_REGION,
                0,
                &[addr, chunk, 0],
                Duration::from_secs(10),
            )?;
            addr += chunk;
            remaining -= chunk;
            on_pct((total - remaining) as f32 / total as f32 * 100.0);
        }
        Ok(())
    }

    fn write_memory(&self, addr: u32, data: &[u8], mut on_pct: impl FnMut(f32)) -> Result<()> {
        self.send_command(
            CMD_WRITE_MEMORY,
            1, // flags = 1 (has data phase)
            &[addr, data.len() as u32, 0],
            Duration::from_secs(10),
        )?;
        let mut written = 0usize;
        for chunk in data.chunks(WRITE_CHUNK) {
            let pkt = wrap_hid_packet(2, self.report2_len, chunk)?;
            self.dev
                .write(&pkt)
                .context("写入固件数据块失败（请勿拔掉 USB 线）")?;
            written += chunk.len();
            on_pct(written as f32 / data.len() as f32 * 100.0);
        }
        self.read_generic_response(Duration::from_secs(15))
    }

    fn reset(&self) {
        let _ = self.send_command(CMD_RESET, 0, &[], Duration::from_secs(2));
    }
}

/// Wait until the controller re-enumerates in NXP Flashloader mode (`15A2:0073`)
/// after SDP `JUMP_ADDRESS`, up to `timeout`.
pub fn wait_for_flashloader(timeout: Duration) -> Result<()> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if crate::probe::detect_usb_state() == crate::probe::UsbDeviceState::NxpFlashloader {
            // Brief settle delay for OS HID driver attachment
            std::thread::sleep(Duration::from_millis(250));
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    bail!("等待手柄进入 NXP Flashloader 模式 (15A2:0073) 超时")
}

/// Execute the full official FlexSPI flash sequence on an active `15A2:0073` device.
pub fn flash_firmware_image(
    image: &[u8],
    fcb_get_vendor_id: &[u8],
    fcb_w25q128jw: &[u8],
    mut on_progress: impl FnMut(FlashProgress),
) -> Result<()> {
    let info = parse_ota_image(image)?;
    let client = MbootClient::open()?;

    let mut report = |pct: u8, msg: &str| {
        on_progress(FlashProgress {
            percent: pct,
            message: msg.to_owned(),
        });
    };

    // 1. Detect MCU type
    report(1, "检测主控芯片型号…");
    let mcu_id = client.read_u32(MCU_ID_ADDR)?;
    let mcu_name = match mcu_id {
        7_077_888 => "106XA0",
        7_077_889 => "106XA1",
        other => bail!("未知的 MCU 型号 0x{other:08X}，已中止写入以保护设备"),
    };
    log::info!("Detected Stadia MCU: {mcu_name} (0x{mcu_id:08X})");

    // 2. Detect Flash chip vendor
    report(2, "检测板载 16MB Flash 型号…");
    client.write_memory(FCB_RAM_ADDR, fcb_get_vendor_id, |_| {})?;
    client.configure_flexspi()?;
    client.rmw_flexspi(128, 0x8000_0000, true)?;
    client.rmw_flexspi(20, 30, true)?;
    client.rmw_flexspi(160, 0, false)?;
    client.rmw_flexspi(184, 1, false)?;
    client.rmw_flexspi(188, 1, false)?;
    client.rmw_flexspi(164, 2, false)?;
    client.rmw_flexspi(176, 1, false)?;

    let flash_deadline = Instant::now() + Duration::from_secs(5);
    let mut vendor_id = 0u32;
    while vendor_id == 0 {
        ensure!(Instant::now() < flash_deadline, "检测板载 Flash 型号超时");
        vendor_id = client.read_u32(FLEXSPI_RFDR_ADDR)?;
    }
    let chip = FlashChip::from_vendor_id(vendor_id)?;
    log::info!("Detected Flash chip: {} (0x{vendor_id:04X})", chip.label());

    // 3. Configure FlexSPI for the detected Flash chip
    report(3, &format!("初始化 {} Flash 控制器…", chip.label()));
    match chip {
        FlashChip::Giga16m => {
            client.write_u32(FCB_RAM_ADDR, 3_221_225_990)?; // 0xC0000206
            client.configure_flexspi()?;
        }
        FlashChip::Winbond16m => {
            client.write_memory(FCB_RAM_ADDR, fcb_w25q128jw, |_| {})?;
            client.configure_flexspi()?;
        }
    }

    // 4. Clear GPR boot flags
    report(4, "清理启动标志寄存器…");
    client.write_u32(GPR_FLAG_0, 0)?;
    client.write_u32(GPR_FLAG_1, 0)?;
    client.write_u32(GPR_FLAG_2, 0)?;

    // 5. Optional IVT flash (when image has leading 4KB IVT)
    if info.has_ivt {
        report(5, "写入引导头 (IVT)…");
        let ivt = &image[info.ivt_offset..info.ivt_offset + info.ivt_length];
        client.erase_region(IVT_FLASH_ADDR, ivt.len() as u32, |_| {})?;
        client.write_memory(IVT_FLASH_ADDR, ivt, |_| {})?;
    }

    // 6. Erase target Application partition (10% -> 54%)
    let part = info.partition;
    log::info!(
        "Flashing {} bytes to {} @ 0x{:08X}",
        image.len(),
        part.name,
        part.offset
    );
    client.erase_region(part.offset, image.len() as u32, |p| {
        let mapped = (10.0 + p * 0.44).round().clamp(10.0, 54.0) as u8;
        report(mapped, &format!("正在擦除 {} 分区… ({mapped}%)", part.name));
    })?;

    // 7. Write firmware image (54% -> 98%)
    client.write_memory(part.offset, image, |p| {
        let mapped = (54.0 + p * 0.44).round().clamp(54.0, 98.0) as u8;
        report(
            mapped,
            &format!("正在写入固件至 {}… ({mapped}%)", part.name),
        );
    })?;

    // 8. Set bootable GPR flag for Application A/B
    if let Some(flag) = part.boot_flag {
        report(99, "设置启动分区标志并重启手柄…");
        client.write_u32(GPR_FLAG_2, flag)?;
    }

    // 9. Reset controller
    client.reset();
    report(100, "固件刷写完成！");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mboot_command_and_hid_packet_roundtrip() {
        let cmd = encode_mboot_command(CMD_READ_MEMORY, 0, &[MCU_ID_ADDR, 4, 0]);
        assert_eq!(cmd.len(), 16);
        assert_eq!(cmd[0], 3);
        assert_eq!(cmd[3], 3);

        let wrapped = wrap_hid_packet(1, 56, &cmd).unwrap();
        assert_eq!(wrapped.len(), 57);
        assert_eq!(wrapped[0], 1);
        let (rid, unwrapped) = unwrap_hid_packet(&wrapped).unwrap();
        assert_eq!(rid, 1);
        assert_eq!(unwrapped, cmd);
    }

    #[test]
    fn flash_chip_vendor_ids_match_official_table() {
        assert_eq!(FlashChip::from_vendor_id(6088).unwrap(), FlashChip::Giga16m);
        assert_eq!(
            FlashChip::from_vendor_id(6127).unwrap(),
            FlashChip::Winbond16m
        );
        assert!(FlashChip::from_vendor_id(0xFFFF).is_err());
    }
}
