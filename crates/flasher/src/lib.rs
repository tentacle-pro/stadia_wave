//! Cross-platform Google Stadia Controller official firmware verifier and flasher.
//!
//! - Phase 1 (current): Firmware catalog with strict SHA-256 verification,
//!   Stadia OTA header & A/B partition parser, and USB direct-connect Verify
//!   (`18D1:9400` serial / hardware revision / build number / battery level).
//! - Phase 2 (next): NXP SDP (`1FC9:0135`) flashloader upload & NXP mboot
//!   (`15A2:0073`) FlexSPI erase/program/reset engine.

pub mod catalog;
pub mod probe;

pub use catalog::{
    ArtifactSpec, FirmwareTarget, OtaImageInfo, Partition, PartitionSlot, fetch_or_load,
    firmware_cache_dir, load_local_firmware, parse_ota_image, sha256_hex, verify_artifact,
};
pub use probe::{
    FirmwareMode, HardwareRevision, UsbDeviceState, VerifyReport, classify_build, classify_serial,
    detect_usb_state, verify_oem_controller,
};
