use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use directories::ProjectDirs;
use sha2::{Digest, Sha256};

/// Target Stadia Controller firmware mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirmwareTarget {
    /// Official Wi-Fi stable build 282115 (Gotham PVT-A) — recommended for StadiaWave Adapter.
    WifiGotham282115,
    /// Official Bluetooth LE build 337784 (Bruce PVT-A) — standard Bluetooth gamepad only.
    BluetoothBruce337784,
}

impl FirmwareTarget {
    pub fn id(self) -> &'static str {
        match self {
            Self::WifiGotham282115 => "gotham-282115",
            Self::BluetoothBruce337784 => "bruce-337784",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::WifiGotham282115 => "Wi-Fi 官方稳定版 (282115)",
            Self::BluetoothBruce337784 => "蓝牙官方版 (337784)",
        }
    }

    pub fn entry(self) -> &'static ArtifactSpec {
        match self {
            Self::WifiGotham282115 => &GOTHAM_282115_PVT_A,
            Self::BluetoothBruce337784 => &BRUCE_337784_PVT_A,
        }
    }
}

/// Immutable descriptor for a community-archived binary artifact.
/// No proprietary Google/NXP binaries are committed to this repository;
/// artifacts are fetched on demand, cached locally, and strictly verified by SHA-256.
#[derive(Clone, Copy, Debug)]
pub struct ArtifactSpec {
    pub filename: &'static str,
    pub urls: &'static [&'static str],
    pub expected_size: usize,
    pub sha256: &'static str,
}

pub const GOTHAM_282115_PVT_A: ArtifactSpec = ArtifactSpec {
    filename: "ota.282115.stable-channel.gotham-pvt-a.214f6fe20f7b993046c77a9245c5805b056882dc.bin",
    urls: &[
        "https://raw.githubusercontent.com/luigimannoni/stadia-controller-flasher/0.x/src/data/ota.282115.stable-channel.gotham-pvt-a.214f6fe20f7b993046c77a9245c5805b056882dc.bin",
        "https://raw.githubusercontent.com/StadiaMemories/firmware/main/ota.282115.stable-channel.gotham-pvt-a.214f6fe20f7b993046c77a9245c5805b056882dc.bin",
    ],
    expected_size: 4_163_944,
    sha256: "269bb21160ea6d1366e71bb9c9b148e2782ea967b81c7b6ff038e7d49b61e00f",
};

pub const BRUCE_337784_PVT_A: ArtifactSpec = ArtifactSpec {
    filename: "bruce_pvt_a_prod_signed.bin",
    urls: &[
        "https://raw.githubusercontent.com/luigimannoni/stadia-controller-flasher/0.x/src/data/bruce_pvt_a_prod_signed.bin",
    ],
    expected_size: 1_050_984,
    sha256: "466ddd2dbcd8d1a66e2826f25849a6e5e45d9bb7e696e3fe0d500af56a5507a3",
};

pub const RESTRICTED_IVT_FLASHLOADER: ArtifactSpec = ArtifactSpec {
    filename: "restricted_ivt_flashloader.bin",
    urls: &[
        "https://raw.githubusercontent.com/luigimannoni/stadia-controller-flasher/0.x/src/data/restricted_ivt_flashloader.bin",
    ],
    expected_size: 100_672,
    sha256: "c39ea8962cc3094a9167ba80634f1ea0652b747b4572d1de2802d9f2f4e144c5",
};

pub const FLASHLOADER_FCB_W25Q128JW: ArtifactSpec = ArtifactSpec {
    filename: "flashloader_fcb_w25q128jw.bin",
    urls: &[
        "https://raw.githubusercontent.com/luigimannoni/stadia-controller-flasher/0.x/src/data/flashloader_fcb_w25q128jw.bin",
    ],
    expected_size: 512,
    sha256: "c33b647b308ff189ab3c4daab1af0651247dbe0e7834185717f988aa3b9719fd",
};

pub const FLASHLOADER_FCB_GET_VENDOR_ID: ArtifactSpec = ArtifactSpec {
    filename: "flashloader_fcb_get_vendor_id.bin",
    urls: &[
        "https://raw.githubusercontent.com/luigimannoni/stadia-controller-flasher/0.x/src/data/flashloader_fcb_get_vendor_id.bin",
    ],
    expected_size: 512,
    sha256: "9fb11e0bf9816b502d9abf42a4895aeaad6ff516ac09beeea2bf0b3c756349d0",
};

/// Compute lowercase hex SHA-256 digest of a byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Verify that `bytes` matches the expected size and SHA-256 of `spec`.
pub fn verify_artifact(spec: &ArtifactSpec, bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() == spec.expected_size,
        "镜像 {} 大小不匹配：期望 {} 字节，实际 {} 字节",
        spec.filename,
        spec.expected_size,
        bytes.len()
    );
    let actual = sha256_hex(bytes);
    ensure!(
        actual.eq_ignore_ascii_case(spec.sha256),
        "镜像 {} SHA-256 校验失败：期望 {}，实际 {}",
        spec.filename,
        spec.sha256,
        actual
    );
    Ok(())
}

/// Local cache directory for downloaded firmware artifacts.
pub fn firmware_cache_dir() -> PathBuf {
    ProjectDirs::from("dev", "stadiawave", "companion")
        .map(|dirs| dirs.cache_dir().join("firmware"))
        .unwrap_or_else(|| std::env::temp_dir().join("stadiawave-firmware"))
}

/// Return cached bytes if present and SHA-256 valid, otherwise download from
/// the community mirrors, verify SHA-256, cache on disk, and return.
pub async fn fetch_or_load(spec: &ArtifactSpec) -> Result<Vec<u8>> {
    let cache_dir = firmware_cache_dir();
    let cache_path = cache_dir.join(spec.filename);
    if let Ok(cached) = fs::read(&cache_path)
        && verify_artifact(spec, &cached).is_ok()
    {
        return Ok(cached);
    }

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .build()
        .context("创建 HTTP 下载客户端失败")?;

    let mut last_err = None;
    for &url in spec.urls {
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                Ok(body) => {
                    let bytes = body.to_vec();
                    verify_artifact(spec, &bytes)?;
                    let _ = fs::create_dir_all(&cache_dir);
                    let _ = fs::write(&cache_path, &bytes);
                    return Ok(bytes);
                }
                Err(err) => last_err = Some(anyhow::Error::from(err)),
            },
            Ok(resp) => {
                last_err = Some(anyhow::anyhow!("下载 {} 返回 HTTP {}", url, resp.status()));
            }
            Err(err) => last_err = Some(anyhow::Error::from(err)),
        }
    }

    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("无法下载镜像 {}", spec.filename)))
}

// ============================================================================
// OTA Header, IVT, and FlexSPI Partition Parser (1:1 with official flasher Ri)
// ============================================================================

/// NXP i.MX RT IVT header magic (`0xD1 0x00 0x20 0x41`).
const IVT_MAGIC: [u8; 4] = [0xD1, 0x00, 0x20, 0x41];
/// Stadia build info header magic (`1953699234` = `0x747315A2`).
const BUILD_INFO_HEADER_MAGIC: u32 = 1_953_699_234;
/// Stadia build info footer magic (`1200016776` = `0x4786B988`).
const BUILD_INFO_FOOTER_MAGIC: u32 = 1_200_016_776;
const BUILD_INFO_SIZE: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartitionSlot {
    ApplicationA,
    ApplicationB,
    BootloaderA,
    BootloaderB,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Partition {
    pub slot: PartitionSlot,
    pub name: &'static str,
    pub offset: u32,
    pub max_size: u32,
    /// Boot flag written to GPR register `0x400F4038` (`1` = App A, `2` = App B).
    pub boot_flag: Option<u32>,
}

pub fn partition_for_reset_handler(reset_handler: u32) -> Result<Partition> {
    match reset_handler {
        0x6004_0000..=0x6080_0000 => Ok(Partition {
            slot: PartitionSlot::ApplicationA,
            name: "Application A",
            offset: 0x6004_0000,
            max_size: 8_126_464,
            boot_flag: Some(1),
        }),
        0x6084_0000..=0x6100_0000 => Ok(Partition {
            slot: PartitionSlot::ApplicationB,
            name: "Application B",
            offset: 0x6084_0000,
            max_size: 8_126_464,
            boot_flag: Some(2),
        }),
        0x6080_0001..=0x6080_2000 => Ok(Partition {
            slot: PartitionSlot::BootloaderA,
            name: "Bootloader A",
            offset: 0x6080_0000,
            max_size: 131_072,
            boot_flag: None,
        }),
        0x6082_0000..=0x6082_2000 => Ok(Partition {
            slot: PartitionSlot::BootloaderB,
            name: "Bootloader B",
            offset: 0x6082_0000,
            max_size: 131_072,
            boot_flag: None,
        }),
        other => bail!("无法根据 reset handler 0x{other:08X} 匹配合法的 Stadia 分区"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtaImageInfo {
    /// True when the image starts with a 4096-byte NXP IVT block (`0xD1 0x00 0x20 0x41`).
    pub has_ivt: bool,
    pub ivt_offset: usize,
    pub ivt_length: usize,
    pub build_id_low: u32,
    pub build_id_high: u32,
    pub reset_handler: u32,
    pub partition: Partition,
    pub total_size: usize,
}

fn read_u32_le(buf: &[u8], offset: usize) -> Result<u32> {
    let slice = buf
        .get(offset..offset + 4)
        .with_context(|| format!("镜像过短，无法读取偏移 0x{offset:X} 处的 u32"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Validate and parse a Stadia Controller OTA `.bin` image (both community and local imports).
pub fn parse_ota_image(bytes: &[u8]) -> Result<OtaImageInfo> {
    ensure!(
        bytes.len() >= 1024 + 256,
        "镜像文件过小，不是合法的 Stadia 固件"
    );
    let has_ivt = bytes[0..4] == IVT_MAGIC;
    let build_info_start = if has_ivt { 1024 + 4096 } else { 1024 };
    ensure!(
        bytes.len() >= build_info_start + 256,
        "镜像文件不完整，缺少 256 字节 Build Info 区块"
    );

    let header = read_u32_le(bytes, build_info_start)?;
    let size = read_u32_le(bytes, build_info_start + 8)?;
    let build_id_low = read_u32_le(bytes, build_info_start + 16)?;
    let build_id_high = read_u32_le(bytes, build_info_start + 20)?;
    let footer = read_u32_le(bytes, build_info_start + 252)?;

    ensure!(
        header == BUILD_INFO_HEADER_MAGIC,
        "Build Info 头部魔数不匹配：期望 0x{BUILD_INFO_HEADER_MAGIC:08X}，实际 0x{header:08X}"
    );
    ensure!(
        footer == BUILD_INFO_FOOTER_MAGIC,
        "Build Info 尾部魔数不匹配：期望 0x{BUILD_INFO_FOOTER_MAGIC:08X}，实际 0x{footer:08X}"
    );
    ensure!(
        size == BUILD_INFO_SIZE,
        "Build Info 长度异常：期望 {BUILD_INFO_SIZE}，实际 {size}"
    );

    let reset_offset = if has_ivt { 4 + 4096 } else { 4 };
    let reset_handler = read_u32_le(bytes, reset_offset)?;
    let partition = partition_for_reset_handler(reset_handler)?;
    ensure!(
        bytes.len() <= partition.max_size as usize,
        "镜像大小 ({} 字节) 超出目标分区 {} 容量 ({} 字节)",
        bytes.len(),
        partition.name,
        partition.max_size
    );

    Ok(OtaImageInfo {
        has_ivt,
        ivt_offset: 0,
        ivt_length: if has_ivt { 4096 } else { 0 },
        build_id_low,
        build_id_high,
        reset_handler,
        partition,
        total_size: bytes.len(),
    })
}

/// Load a user-supplied local `.bin` file and verify its Stadia OTA structure.
pub fn load_local_firmware(path: &Path) -> Result<(Vec<u8>, OtaImageInfo, String)> {
    let bytes = fs::read(path).with_context(|| format!("无法读取固件文件：{}", path.display()))?;
    let info = parse_ota_image(&bytes)?;
    let digest = sha256_hex(&bytes);
    Ok((bytes, info, digest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_ota(has_ivt: bool, reset_handler: u32) -> Vec<u8> {
        let base = if has_ivt { 4096 } else { 0 };
        let mut buf = vec![0u8; base + 1024 + 256 + 64];
        if has_ivt {
            buf[0..4].copy_from_slice(&IVT_MAGIC);
        }
        buf[base + 4..base + 8].copy_from_slice(&reset_handler.to_le_bytes());
        let bi = base + 1024;
        buf[bi..bi + 4].copy_from_slice(&BUILD_INFO_HEADER_MAGIC.to_le_bytes());
        buf[bi + 8..bi + 12].copy_from_slice(&BUILD_INFO_SIZE.to_le_bytes());
        buf[bi + 16..bi + 20].copy_from_slice(&282115u32.to_le_bytes());
        buf[bi + 252..bi + 256].copy_from_slice(&BUILD_INFO_FOOTER_MAGIC.to_le_bytes());
        buf
    }

    #[test]
    fn parses_application_a_with_ivt_and_application_b_without_ivt() {
        let img_a = synthetic_ota(true, 0x6004_1234);
        let parsed_a = parse_ota_image(&img_a).unwrap();
        assert!(parsed_a.has_ivt);
        assert_eq!(parsed_a.ivt_length, 4096);
        assert_eq!(parsed_a.partition.slot, PartitionSlot::ApplicationA);
        assert_eq!(parsed_a.partition.offset, 0x6004_0000);
        assert_eq!(parsed_a.partition.boot_flag, Some(1));

        let img_b = synthetic_ota(false, 0x6084_5678);
        let parsed_b = parse_ota_image(&img_b).unwrap();
        assert!(!parsed_b.has_ivt);
        assert_eq!(parsed_b.partition.slot, PartitionSlot::ApplicationB);
        assert_eq!(parsed_b.partition.offset, 0x6084_0000);
        assert_eq!(parsed_b.partition.boot_flag, Some(2));
    }

    #[test]
    fn rejects_invalid_magic_or_out_of_range_reset_handler() {
        let mut bad_magic = synthetic_ota(false, 0x6004_1000);
        bad_magic[1024] ^= 0xFF;
        assert!(parse_ota_image(&bad_magic).is_err());

        let bad_addr = synthetic_ota(false, 0x2000_0400);
        assert!(parse_ota_image(&bad_addr).is_err());
    }
}
