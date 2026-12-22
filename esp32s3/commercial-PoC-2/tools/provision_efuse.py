#!/usr/bin/env python3
"""
StadiaWave Official Production Provisioning & Self-Test Tool (Workstream B)

Supports:
  1. `derive-batch`: Founder-side derivation of factory-scoped K_batch + keyless backend JSON.
  2. `provision` (default): One-click firmware flash + two-tier KDF eFuse provisioning
     (BLOCK_KEY{0..5} HMAC_UP + BLOCK_USR_DATA batch_id) + USB HID 0xF0 loopback self-test
     + keyless batch ledger & serial label output.
  3. `self-test`: Standalone USB HID 0xF0 hardware attestation verification.

Default mode for `provision` is --dry-run (zero hardware modification).
Physical burning requires --burn --port <PORT> --confirm-irreversible.
"""

from __future__ import annotations

import argparse
import base64
import csv
import datetime as dt
import hashlib
import hmac
import json
import os
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path
from typing import Any, Callable, Optional, Protocol

DOMAIN_BATCH_KDF = b"stadiawave-batch-v1:"
DOMAIN_DEVICE_KDF = b"stadiawave-dev-v1:"

SWAV_MAGIC = b"SWAV"
REPORT_ID_FEATURE_CTRL = 0xF0
CMD_ATTEST_CHALLENGE = 0x0D
HW_ATTEST_STATUS_OK = 0
HW_ATTEST_MODE_EFUSE_HW = 1
BATCH_ID_MAX_LEN = 8
EFUSE_USER_DATA_BYTES = 32

STADIAWAVE_USB_IDS = (
    (0x054C, 0x09CC),  # Mode 1 DS4 + always-on 0xFF00
    (0x1209, 0x57A1),  # Mode 1 XInput + always-on 0xFF00
    (0x1209, 0x57A2),  # Mode 2 Remote 0xFF00
)
USAGE_PAGE_VENDOR = 0xFF00

FORBIDDEN_LEDGER_KEYS = frozenset(
    {"key_hex", "k_device", "k_batch", "k_master", "secret", "private_key"}
)

DEFAULT_FIRMWARE_DIR = (
    Path(__file__).resolve().parents[2] / "stage-1_firmware" / "build"
)
GITHUB_RELEASES_API_URL = (
    "https://api.github.com/repos/tentacle-pro/stadia_wave/releases?per_page=30"
)
FIRMWARE_TAG_PREFIX = "firmware-v"
REQUIRED_RELEASE_ASSETS = (
    "manifest.json",
    "bootloader.bin",
    "partition-table.bin",
    "stadia_wireless_adapter.bin",
)
DEFAULT_FIRMWARE_CACHE_DIR = Path.home() / ".cache" / "stadiawave" / "firmware"
TOOLS_DIR = Path(__file__).resolve().parent


class HidTransport(Protocol):
    def send_feature_report(self, data: bytes) -> None: ...
    def get_feature_report(self, report_id: int, size: int) -> bytes: ...
    def close(self) -> None: ...


def normalize_mac(raw: str) -> str:
    hex_only = re.sub(r"[:-]", "", raw.strip())
    if len(hex_only) != 12 or not re.fullmatch(r"[0-9a-fA-F]{12}", hex_only):
        raise ValueError(f"Invalid ESP32-S3 MAC address: {raw!r}")
    lower = hex_only.lower()
    return ":".join(lower[i : i + 2] for i in range(0, 12, 2))


def normalize_batch_id(raw: str) -> str:
    trimmed = raw.strip().rstrip("\x00")
    if not trimmed or len(trimmed) > BATCH_ID_MAX_LEN:
        raise ValueError(f"batch_id must be 1..={BATCH_ID_MAX_LEN} ASCII chars, got {raw!r}")
    upper = trimmed.upper()
    if not re.fullmatch(r"[A-Z0-9][A-Z0-9_-]{0,7}", upper):
        raise ValueError(f"Invalid batch_id {raw!r}; allowed: ^[A-Z0-9][A-Z0-9_-]{{0,7}}$")
    return upper


def parse_32b_secret(raw: str) -> bytes:
    trimmed = raw.strip()
    if not trimmed:
        raise ValueError("Secret key material must not be empty")
    if len(trimmed) == 64 and re.fullmatch(r"[0-9a-fA-F]{64}", trimmed):
        return bytes.fromhex(trimmed)
    for decoder in (base64.b64decode, base64.urlsafe_b64decode):
        try:
            padded = trimmed + "=" * ((4 - len(trimmed) % 4) % 4)
            raw_bytes = decoder(padded.encode("ascii"))
            if len(raw_bytes) == 32:
                return raw_bytes
        except Exception:
            pass
    raise ValueError("Unsupported 32-byte key format: expected 64-char hex or base64")


def load_key_material(
    inline_value: Optional[str],
    file_path: Optional[Path],
    env_var: str,
    json_field: Optional[str] = None,
) -> tuple[bytes, Optional[str]]:
    """Load 32-byte key from inline arg, file (raw or JSON handoff), or env var."""
    embedded_batch_id: Optional[str] = None
    if file_path is not None:
        raw_text = file_path.read_text(encoding="utf-8").strip()
        if raw_text.startswith("{"):
            doc = json.loads(raw_text)
            if json_field and json_field in doc:
                key_str = str(doc[json_field])
            elif "k_batch_hex" in doc:
                key_str = str(doc["k_batch_hex"])
            elif "k_master_hex" in doc:
                key_str = str(doc["k_master_hex"])
            else:
                raise ValueError(f"JSON key file {file_path} missing expected key field")
            if "batch_id" in doc and doc["batch_id"]:
                embedded_batch_id = normalize_batch_id(str(doc["batch_id"]))
            return parse_32b_secret(key_str), embedded_batch_id
        return parse_32b_secret(raw_text), None

    if inline_value:
        return parse_32b_secret(inline_value), None

    env_val = os.environ.get(env_var, "").strip()
    if env_val:
        return parse_32b_secret(env_val), None

    raise ValueError(f"Missing key material: provide file, CLI flag, or env {env_var}")


def derive_batch_key(k_master: bytes, batch_id: str) -> bytes:
    if len(k_master) != 32:
        raise ValueError("k_master must be 32 bytes")
    norm_batch = normalize_batch_id(batch_id)
    return hmac.new(
        k_master, DOMAIN_BATCH_KDF + norm_batch.encode("ascii"), hashlib.sha256
    ).digest()


def derive_device_key_from_batch(k_batch: bytes, chip_mac: str) -> bytes:
    if len(k_batch) != 32:
        raise ValueError("k_batch must be 32 bytes")
    norm_mac = normalize_mac(chip_mac)
    return hmac.new(
        k_batch, DOMAIN_DEVICE_KDF + norm_mac.encode("ascii"), hashlib.sha256
    ).digest()


def derive_device_key_direct(k_master: bytes, chip_mac: str) -> bytes:
    if len(k_master) != 32:
        raise ValueError("k_master must be 32 bytes")
    norm_mac = normalize_mac(chip_mac)
    return hmac.new(
        k_master, DOMAIN_DEVICE_KDF + norm_mac.encode("ascii"), hashlib.sha256
    ).digest()


def derive_device_key(
    k_master: bytes, batch_id: Optional[str], chip_mac: str
) -> bytes:
    if batch_id:
        k_batch = derive_batch_key(k_master, batch_id)
        return derive_device_key_from_batch(k_batch, chip_mac)
    return derive_device_key_direct(k_master, chip_mac)


def encode_batch_id_efuse_block(batch_id: str) -> bytes:
    norm = normalize_batch_id(batch_id)
    raw = norm.encode("ascii")
    return raw + b"\x00" * (EFUSE_USER_DATA_BYTES - len(raw))


def decode_batch_id_bytes(raw: bytes) -> Optional[str]:
    trimmed = raw[:BATCH_ID_MAX_LEN].rstrip(b"\x00")
    if not trimmed:
        return None
    if b"\x00" in trimmed:
        raise ValueError("batch_id contains embedded NUL byte")
    return normalize_batch_id(trimmed.decode("ascii"))


def compute_device_hmac(k_device: bytes, nonce: bytes) -> bytes:
    if len(k_device) != 32 or len(nonce) != 32:
        raise ValueError("k_device and nonce must both be 32 bytes")
    return hmac.new(k_device, nonce, hashlib.sha256).digest()


def default_run_cmd(
    cmd: list[str], capture: bool = True, cwd: Optional[Path] = None
) -> subprocess.CompletedProcess:
    return subprocess.run(
        cmd,
        check=True,
        text=True,
        capture_output=capture,
        cwd=str(cwd) if cwd else None,
    )


def read_chip_mac(port: str, run_cmd: Callable[..., Any] = default_run_cmd) -> str:
    res = run_cmd(
        [sys.executable, "-m", "esptool", "--chip", "esp32s3", "--port", port, "read_mac"]
    )
    m = re.search(r"MAC:\s*([0-9a-fA-F:]{17})", res.stdout)
    if not m:
        raise RuntimeError(f"Failed to parse MAC from esptool output:\n{res.stdout}")
    return normalize_mac(m.group(1))


def parse_semver_tuple(raw: str) -> Optional[tuple[int, int, int]]:
    m = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)", raw.strip())
    if not m:
        return None
    return (int(m.group(1)), int(m.group(2)), int(m.group(3)))


def normalize_release_target(raw: str) -> str:
    trimmed = raw.strip()
    if trimmed.lower() == "latest":
        return "latest"
    if trimmed.startswith(FIRMWARE_TAG_PREFIX):
        return trimmed
    if trimmed.startswith("v"):
        return f"{FIRMWARE_TAG_PREFIX}{trimmed[1:]}"
    return f"{FIRMWARE_TAG_PREFIX}{trimmed}"


def default_http_get(url: str, accept: Optional[str] = None) -> bytes:
    headers = {"User-Agent": "stadiawave-provisioner/1.0"}
    if accept:
        headers["Accept"] = accept
    req = urllib.request.Request(url, headers=headers)
    with urllib.request.urlopen(req, timeout=30) as resp:
        return resp.read()


def verify_sha256_and_size(
    data: bytes, expected_sha256: str, expected_size: Optional[int], label: str
) -> None:
    if expected_size is not None and len(data) != expected_size:
        raise RuntimeError(
            f"Size mismatch for {label}: expected {expected_size}B, got {len(data)}B"
        )
    actual = hashlib.sha256(data).hexdigest()
    expected = expected_sha256.strip().lower()
    if actual != expected:
        raise RuntimeError(
            f"SHA-256 mismatch for {label}: expected {expected}, got {actual}"
        )


def select_firmware_release(
    releases: list[dict[str, Any]], target: str
) -> dict[str, Any]:
    norm_target = normalize_release_target(target)
    best_ver: Optional[tuple[int, int, int]] = None
    best_rel: Optional[dict[str, Any]] = None

    for rel in releases:
        if rel.get("draft") or rel.get("prerelease"):
            continue
        tag = str(rel.get("tag_name") or "").strip()
        if not tag.startswith(FIRMWARE_TAG_PREFIX):
            continue
        ver_str = tag[len(FIRMWARE_TAG_PREFIX) :]
        ver_tuple = parse_semver_tuple(ver_str)
        if ver_tuple is None:
            continue
        assets = {
            str(a.get("name")): a
            for a in (rel.get("assets") or [])
            if isinstance(a, dict) and a.get("name") and a.get("browser_download_url")
        }
        if not all(name in assets for name in REQUIRED_RELEASE_ASSETS):
            continue
        if norm_target != "latest":
            if tag == norm_target:
                return {"tag": tag, "version": ver_str, "assets": assets}
            continue
        if best_ver is None or ver_tuple > best_ver:
            best_ver = ver_tuple
            best_rel = {"tag": tag, "version": ver_str, "assets": assets}

    if best_rel is None:
        raise RuntimeError(f"No matching official firmware release found for '{target}'")
    return best_rel


def download_firmware_release(
    target: str,
    cache_dir: Path = DEFAULT_FIRMWARE_CACHE_DIR,
    http_get: Callable[..., bytes] = default_http_get,
    releases_api_url: str = GITHUB_RELEASES_API_URL,
) -> tuple[str, Path]:
    releases_raw = http_get(releases_api_url, accept="application/vnd.github+json")
    releases = json.loads(releases_raw.decode("utf-8"))
    if not isinstance(releases, list):
        raise RuntimeError("Unexpected GitHub releases API response")
    selected = select_firmware_release(releases, target)
    tag: str = selected["tag"]
    assets: dict[str, dict[str, Any]] = selected["assets"]

    out_dir = cache_dir / tag
    out_dir.mkdir(parents=True, exist_ok=True)

    manifest_asset = assets["manifest.json"]
    manifest_bytes = http_get(str(manifest_asset["browser_download_url"]))
    manifest_digest = str(manifest_asset.get("digest") or "")
    if manifest_digest.startswith("sha256:"):
        verify_sha256_and_size(
            manifest_bytes,
            manifest_digest[len("sha256:") :],
            None,
            f"{tag}/manifest.json",
        )
    manifest = json.loads(manifest_bytes.decode("utf-8"))
    (out_dir / "manifest.json").write_bytes(manifest_bytes)

    parts = manifest.get("parts") or []
    if not parts:
        raise RuntimeError(f"{tag}/manifest.json contains no parts")

    flash_cfg = manifest.get("flash") or {}
    flash_mode = str(flash_cfg.get("mode") or "dio")
    flash_freq = str(flash_cfg.get("freq") or "80m")
    flash_size = str(flash_cfg.get("size") or "16MB")
    flash_args_lines = [
        f"--flash-mode {flash_mode} --flash-freq {flash_freq} --flash-size {flash_size}"
    ]

    for part in parts:
        name = str(part["path"])
        offset = str(part["offset"])
        expected_sha = str(part["sha256"])
        expected_size = int(part["size"]) if "size" in part else None
        if name not in assets:
            raise RuntimeError(f"Release {tag} missing asset {name!r} listed in manifest.json")
        dest = out_dir / name
        use_cache = False
        if dest.exists():
            try:
                verify_sha256_and_size(
                    dest.read_bytes(), expected_sha, expected_size, f"{tag}/{name} (cache)"
                )
                use_cache = True
            except RuntimeError:
                use_cache = False
        if not use_cache:
            print(f"  Downloading {tag}/{name}...")
            data = http_get(str(assets[name]["browser_download_url"]))
            verify_sha256_and_size(data, expected_sha, expected_size, f"{tag}/{name}")
            dest.write_bytes(data)
        flash_args_lines.append(f"{offset} {name}")

    (out_dir / "flash_args").write_text("\n".join(flash_args_lines) + "\n", encoding="utf-8")
    return tag, out_dir


def parse_flash_args(firmware_dir: Path) -> tuple[list[str], list[tuple[str, Path]]]:
    flash_args_path = firmware_dir / "flash_args"
    if not flash_args_path.exists():
        raise FileNotFoundError(f"Missing flash_args in {firmware_dir}")
    tokens = flash_args_path.read_text(encoding="utf-8").split()
    options: list[str] = []
    images: list[tuple[str, Path]] = []
    i = 0
    while i < len(tokens):
        tok = tokens[i]
        if tok.startswith("--"):
            options.append(tok)
            if i + 1 < len(tokens) and not tokens[i + 1].startswith("--"):
                options.append(tokens[i + 1])
                i += 2
                continue
            i += 1
        elif re.fullmatch(r"0x[0-9a-fA-F]+", tok):
            if i + 1 >= len(tokens):
                raise ValueError(f"Malformed flash_args near offset {tok}")
            rel = tokens[i + 1]
            img_path = (firmware_dir / rel).resolve()
            if not img_path.exists():
                raise FileNotFoundError(f"Missing firmware artifact {img_path}")
            images.append((tok, img_path))
            i += 2
        else:
            options.append(tok)
            i += 1
    if not images:
        raise ValueError(f"No flash offset/binary pairs found in {flash_args_path}")
    return options, images


def build_flash_command(
    port: str,
    baud: int,
    firmware_dir: Optional[Path] = None,
    merged_bin: Optional[Path] = None,
) -> list[str]:
    base = [
        sys.executable,
        "-m",
        "esptool",
        "--chip",
        "esp32s3",
        "--port",
        port,
        "--baud",
        str(baud),
        "--before",
        "default-reset",
        "--after",
        "hard-reset",
        "write-flash",
    ]
    if merged_bin is not None:
        if not merged_bin.exists():
            raise FileNotFoundError(f"Merged firmware binary not found: {merged_bin}")
        return base + ["0x0", str(merged_bin.resolve())]
    fw_dir = firmware_dir or DEFAULT_FIRMWARE_DIR
    options, images = parse_flash_args(fw_dir)
    flat_images: list[str] = []
    for offset, path in images:
        flat_images.extend([offset, str(path)])
    return base + options + flat_images


def read_efuse_summary_json(
    port: str, run_cmd: Callable[..., Any] = default_run_cmd
) -> Optional[dict[str, Any]]:
    try:
        res = run_cmd(
            [
                sys.executable,
                "-m",
                "espefuse",
                "--chip",
                "esp32s3",
                "--port",
                port,
                "summary",
                "--format",
                "json",
            ]
        )
    except Exception:
        return None
    text = res.stdout.strip()
    start = text.find("{")
    if start < 0:
        return None
    try:
        return json.loads(text[start:])
    except json.JSONDecodeError:
        return None


def _extract_efuse_value(summary: dict[str, Any], field_names: tuple[str, ...]) -> Optional[Any]:
    for name in field_names:
        if name in summary and isinstance(summary[name], dict):
            return summary[name].get("value")
    efuses = summary.get("efuses")
    if isinstance(efuses, dict):
        for name in field_names:
            if name in efuses and isinstance(efuses[name], dict):
                return efuses[name].get("value")
    return None


def check_efuse_ready_for_burn(
    summary: Optional[dict[str, Any]],
    slot: int,
    expected_batch_id: Optional[str],
) -> None:
    if summary is None:
        return
    purpose_val = _extract_efuse_value(
        summary, (f"KEY_PURPOSE_{slot}", f"KEY{slot}_PURPOSE")
    )
    if purpose_val not in (None, 0, "USER", "0"):
        raise RuntimeError(
            f"Refusing to burn: BLOCK_KEY{slot} already has purpose={purpose_val!r}"
        )

    key_val = _extract_efuse_value(summary, (f"BLOCK_KEY{slot}", f"KEY{slot}"))
    if isinstance(key_val, str):
        cleaned = re.sub(r"[^0-9a-fA-F]", "", key_val)
        if cleaned and set(cleaned) != {"0"}:
            raise RuntimeError(f"Refusing to burn: BLOCK_KEY{slot} is not empty")

    if expected_batch_id is not None:
        usr_val = _extract_efuse_value(summary, ("BLOCK_USR_DATA", "USER_DATA"))
        if isinstance(usr_val, str):
            cleaned = re.sub(r"[^0-9a-fA-F]", "", usr_val)
            if cleaned and set(cleaned) != {"0"}:
                try:
                    raw_usr = bytes.fromhex(cleaned)
                    existing = decode_batch_id_bytes(raw_usr[:BATCH_ID_MAX_LEN])
                except Exception:
                    existing = "<non-ascii>"
                if existing != expected_batch_id:
                    raise RuntimeError(
                        f"Refusing to burn: BLOCK_USR_DATA already contains {existing!r}, "
                        f"expected empty or {expected_batch_id!r}"
                    )


def write_secure_temp_file(payload: bytes, prefix: str = "swav_", suffix: str = ".bin") -> Path:
    fd, raw_path = tempfile.mkstemp(prefix=prefix, suffix=suffix)
    try:
        os.chmod(raw_path, 0o600)
        os.write(fd, payload)
    finally:
        os.close(fd)
    return Path(raw_path)


def wipe_and_remove(path: Path) -> None:
    if not path.exists():
        return
    try:
        size = path.stat().st_size
        if size > 0:
            with open(path, "r+b") as fh:
                fh.write(b"\x00" * size)
                fh.flush()
    finally:
        if path.exists():
            path.unlink()


def build_attest_challenge_report(slot: int, nonce: bytes) -> bytes:
    if not (0 <= slot <= 5):
        raise ValueError(f"slot must be 0..5, got {slot}")
    if len(nonce) != 32:
        raise ValueError("nonce must be 32 bytes")
    buf = bytearray(64)
    buf[0] = REPORT_ID_FEATURE_CTRL
    buf[1:5] = SWAV_MAGIC
    buf[5] = CMD_ATTEST_CHALLENGE
    buf[6] = slot
    buf[7:39] = nonce
    return bytes(buf)


def parse_attest_response(report: bytes) -> dict[str, Any]:
    if len(report) >= 64 and report[0] == REPORT_ID_FEATURE_CTRL:
        payload = report[1:64]
    elif len(report) >= 46:
        payload = report
    else:
        raise ValueError(f"Attestation response too short ({len(report)}B)")

    if payload[0:4] != SWAV_MAGIC or payload[4] != CMD_ATTEST_CHALLENGE:
        raise ValueError("Invalid SWAV attestation response header")

    chip_mac = ":".join(f"{b:02x}" for b in payload[8:14])
    batch_id: Optional[str] = None
    if len(payload) >= 54:
        batch_id = decode_batch_id_bytes(payload[46:54])

    return {
        "status": payload[5],
        "mode": payload[6],
        "key_slot": payload[7],
        "chip_mac": chip_mac,
        "hmac": bytes(payload[14:46]),
        "batch_id": batch_id,
    }


class PyHidTransport:
    def __init__(self, device: Any) -> None:
        self._dev = device

    def send_feature_report(self, data: bytes) -> None:
        self._dev.send_feature_report(data)

    def get_feature_report(self, report_id: int, size: int) -> bytes:
        raw = self._dev.get_feature_report(report_id, size)
        return bytes(raw)

    def close(self) -> None:
        self._dev.close()


def open_stadiawave_hid(timeout_secs: float = 15.0) -> HidTransport:
    try:
        import hid  # type: ignore
    except ImportError as exc:
        raise RuntimeError(
            "Python 'hidapi' package is required for USB HID 0xF0 loopback self-test. "
            "Install with: pip install hidapi (or pass --skip-self-test)"
        ) from exc

    deadline = time.monotonic() + timeout_secs
    while True:
        for dev_info in hid.enumerate():
            vid = dev_info.get("vendor_id")
            pid = dev_info.get("product_id")
            usage_page = dev_info.get("usage_page")
            if (vid, pid) in STADIAWAVE_USB_IDS and usage_page == USAGE_PAGE_VENDOR:
                dev = hid.device()
                dev.open_path(dev_info["path"])
                return PyHidTransport(dev)
        if time.monotonic() >= deadline:
            raise TimeoutError(
                f"Timed out after {timeout_secs:.1f}s waiting for StadiaWave USB HID 0xFF00 device"
            )
        time.sleep(0.25)


def verify_attest_loopback(
    transport: HidTransport,
    expected_mac: Optional[str],
    expected_batch_id: Optional[str],
    expected_slot: int,
    k_device: Optional[bytes],
    resolve_device_key: Optional[Callable[[str, Optional[str]], bytes]] = None,
    nonce: Optional[bytes] = None,
) -> dict[str, Any]:
    challenge_nonce = nonce if nonce is not None else secrets.token_bytes(32)
    req = build_attest_challenge_report(expected_slot, challenge_nonce)
    transport.send_feature_report(req)
    raw_resp = transport.get_feature_report(REPORT_ID_FEATURE_CTRL, 64)
    parsed = parse_attest_response(raw_resp)

    if parsed["status"] != HW_ATTEST_STATUS_OK:
        raise RuntimeError(
            f"HID 0xF0 self-test failed: status={parsed['status']} mode={parsed['mode']}"
        )
    if parsed["mode"] != HW_ATTEST_MODE_EFUSE_HW:
        raise RuntimeError(
            f"HID 0xF0 self-test rejected non-eFuse mode={parsed['mode']} (expected 1)"
        )
    if parsed["key_slot"] != expected_slot:
        raise RuntimeError(
            f"HID 0xF0 slot mismatch: expected={expected_slot}, got={parsed['key_slot']}"
        )
    if expected_mac is not None:
        norm_expected = normalize_mac(expected_mac)
        if parsed["chip_mac"] != norm_expected:
            raise RuntimeError(
                f"HID 0xF0 MAC mismatch: expected={norm_expected}, got={parsed['chip_mac']}"
            )
    if expected_batch_id is not None and parsed["batch_id"] != expected_batch_id:
        raise RuntimeError(
            f"HID 0xF0 batch_id mismatch: expected={expected_batch_id!r}, got={parsed['batch_id']!r}"
        )
    if expected_batch_id is None and parsed["batch_id"] is not None:
        raise RuntimeError(
            f"HID 0xF0 unexpected batch_id={parsed['batch_id']!r} on direct device"
        )

    dev_key = (
        k_device
        if k_device is not None
        else resolve_device_key(parsed["chip_mac"], parsed["batch_id"])  # type: ignore[misc]
    )
    expected_hmac = compute_device_hmac(dev_key, challenge_nonce)
    if not hmac.compare_digest(parsed["hmac"], expected_hmac):
        raise RuntimeError(
            f"HID 0xF0 HMAC verification failed for mac={parsed['chip_mac']}"
        )
    return parsed


def append_keyless_ledger(ledger_path: Path, entry: dict[str, Any]) -> dict[str, Any]:
    for bad_key in FORBIDDEN_LEDGER_KEYS:
        if bad_key in entry:
            raise AssertionError(f"SECURITY VIOLATION: secret key {bad_key!r} cannot be written to ledger")
    ledger_path.parent.mkdir(parents=True, exist_ok=True)
    if ledger_path.exists():
        data = json.loads(ledger_path.read_text(encoding="utf-8"))
    else:
        data = {"schema_version": 2, "keyless": True, "devices": []}

    devices: list[dict[str, Any]] = data.setdefault("devices", [])
    next_seq = len(devices) + 1
    batch_tag = entry.get("batch_id") or "DIRECT"
    serial_number = entry.get("serial_number") or f"SW-{batch_tag}-{next_seq:04d}"
    full_entry = {
        "serial_number": serial_number,
        **entry,
    }
    devices.append(full_entry)

    tmp = ledger_path.with_suffix(f".tmp.{secrets.token_hex(4)}")
    tmp.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    shutil.move(str(tmp), str(ledger_path))
    return full_entry


def append_label_csv(csv_path: Path, entry: dict[str, Any]) -> None:
    csv_path.parent.mkdir(parents=True, exist_ok=True)
    write_header = not csv_path.exists()
    with open(csv_path, "a", newline="", encoding="utf-8") as fh:
        writer = csv.writer(fh)
        if write_header:
            writer.writerow(
                ["serial_number", "chip_mac", "batch_id", "sku", "activation_url", "provisioned_at"]
            )
        sn = entry["serial_number"]
        writer.writerow(
            [
                sn,
                entry["chip_mac"],
                entry.get("batch_id") or "",
                entry["sku"],
                f"https://builderclub.io/activate?sn={sn}",
                entry["provisioned_at"],
            ]
        )


def cmd_derive_batch(args: argparse.Namespace) -> int:
    k_master, _ = load_key_material(args.k_master, args.k_master_file, "SWAV_K_MASTER", "k_master_hex")
    batch_id = normalize_batch_id(args.batch_id)
    if args.quota <= 0:
        raise ValueError("--quota must be > 0")
    k_batch = derive_batch_key(k_master, batch_id)
    now_iso = dt.datetime.now(dt.timezone.utc).isoformat()
    entitlements = [s.strip() for s in args.entitlements.split(",") if s.strip()]

    handoff_payload = {
        "batch_id": batch_id,
        "k_batch_hex": k_batch.hex(),
        "sku": args.sku,
        "quota_limit": args.quota,
        "factory_name": args.factory_name,
        "derived_at": now_iso,
    }
    handoff_path: Path = args.out_handoff or (TOOLS_DIR / f"k_batch_{batch_id}.secret.json")
    handoff_path.parent.mkdir(parents=True, exist_ok=True)
    handoff_path.write_text(json.dumps(handoff_payload, indent=2) + "\n", encoding="utf-8")
    os.chmod(handoff_path, 0o600)

    backend_payload = {
        "batch_id": batch_id,
        "factory_name": args.factory_name,
        "sku": args.sku,
        "quota_limit": args.quota,
        "default_entitlements": entitlements,
        "notes": f"Derived offline on {now_iso}",
    }
    backend_path: Path = args.out_backend_json or (TOOLS_DIR / f"batch_register_{batch_id}.json")
    backend_path.write_text(json.dumps(backend_payload, indent=2) + "\n", encoding="utf-8")

    print(f"[DERIVE-BATCH] Derived factory subkey for batch_id={batch_id}")
    print(f"  Factory Handoff (0600, DO NOT COMMIT): {handoff_path}")
    print(f"  Backend Registration JSON (Keyless)  : {backend_path}")
    print(f"  Quota Ceiling                        : {args.quota}")
    return 0


def cmd_provision(
    args: argparse.Namespace,
    run_cmd: Callable[..., Any] = default_run_cmd,
    hid_opener: Callable[[float], HidTransport] = open_stadiawave_hid,
) -> int:
    # Resolve provisioning mode: Factory two-tier (K_batch + batch_id) vs Founder direct (K_master)
    has_batch_key = bool(args.k_batch or args.k_batch_file or os.environ.get("SWAV_K_BATCH"))
    has_master_key = bool(args.k_master or args.k_master_file or os.environ.get("SWAV_K_MASTER"))

    if has_batch_key and has_master_key:
        raise ValueError("Specify either K_batch (factory mode) or K_master (founder mode), not both")
    if not has_batch_key and not has_master_key:
        raise ValueError(
            "Missing provisioning key: pass --k-batch-file/--k-batch + --batch-id (factory) "
            "or --k-master-file/--k-master (founder direct)"
        )

    batch_id: Optional[str] = normalize_batch_id(args.batch_id) if args.batch_id else None

    if has_batch_key:
        k_batch, embedded_bid = load_key_material(
            args.k_batch, args.k_batch_file, "SWAV_K_BATCH", "k_batch_hex"
        )
        if embedded_bid and batch_id and embedded_bid != batch_id:
            raise ValueError(
                f"--batch-id {batch_id} disagrees with handoff file batch_id {embedded_bid}"
            )
        batch_id = batch_id or embedded_bid
        if not batch_id:
            raise ValueError("Factory mode (--k-batch) requires --batch-id")
        prov_mode = "factory_two_tier"
        derive_fn = lambda mac: derive_device_key_from_batch(k_batch, mac)
    else:
        k_master, _ = load_key_material(
            args.k_master, args.k_master_file, "SWAV_K_MASTER", "k_master_hex"
        )
        prov_mode = "founder_two_tier" if batch_id else "founder_direct"
        derive_fn = lambda mac: derive_device_key(k_master, batch_id, mac)

    block_name = f"BLOCK_KEY{args.slot}"
    default_ledger_name = f"batch_ledger_{batch_id or 'direct'}.json"
    ledger_path: Path = args.ledger or (TOOLS_DIR / default_ledger_name)

    if args.release and args.merged_bin is not None:
        raise ValueError("Specify either --release or --merged-bin, not both")
    want_flash = bool(args.flash_firmware or args.release)

    if not args.burn:
        mac = read_chip_mac(args.port, run_cmd=run_cmd) if args.port else "aa:bb:cc:dd:ee:ff"
        _k_device = derive_fn(mac)
        entry = append_keyless_ledger(
            ledger_path,
            {
                "chip_mac": mac,
                "batch_id": batch_id,
                "key_slot": args.slot,
                "sku": args.sku,
                "provisioning_mode": prov_mode,
                "status": "dry_run",
                "self_test_passed": False,
                "provisioned_at": dt.datetime.now(dt.timezone.utc).isoformat(),
            },
        )
        sn = entry["serial_number"]
        print("[DRY-RUN] Zero hardware writes performed.")
        print(f"  Mode         : {prov_mode}")
        print(f"  Chip MAC     : {mac}")
        print(f"  Batch ID     : {batch_id or '<none / direct>'}")
        print(f"  Key Slot     : {block_name} (HMAC_UP)")
        print(f"  Serial Label : {sn}  (https://builderclub.io/activate?sn={sn})")
        print(f"  Keyless DB   : {ledger_path} (ZERO secrets stored)")
        if args.release:
            print(f"  Release Spec : {normalize_release_target(args.release)} (cache: {args.cache_dir})")
        elif want_flash:
            fw_cmd = build_flash_command(
                args.port or "<PORT>",
                args.baud,
                firmware_dir=args.firmware_dir,
                merged_bin=args.merged_bin,
            )
            print("  Flash Cmd    :", " ".join(fw_cmd))
        return 0

    if not args.port:
        raise ValueError("--burn requires --port")
    if not args.confirm_irreversible:
        raise ValueError("--burn is IRREVERSIBLE; pass --confirm-irreversible to proceed")

    mac = read_chip_mac(args.port, run_cmd=run_cmd)
    k_device = derive_fn(mac)

    if want_flash:
        fw_dir = args.firmware_dir
        fw_label = "official Stage-1 firmware"
        if args.release:
            tag, fw_dir = download_firmware_release(
                args.release, cache_dir=args.cache_dir
            )
            fw_label = f"GitHub Release {tag} (SHA-256 verified)"
        fw_cmd = build_flash_command(
            args.port,
            args.baud,
            firmware_dir=fw_dir,
            merged_bin=args.merged_bin,
        )
        print(f"[1/4] Flashing {fw_label} to {args.port} (MAC={mac})...")
        run_cmd(fw_cmd, capture=False)

    if not args.skip_efuse:
        summary = read_efuse_summary_json(args.port, run_cmd=run_cmd)
        check_efuse_ready_for_burn(summary, args.slot, batch_id)

        print(f"[2/4] Burning {block_name} (HMAC_UP, read-protected) for MAC={mac}...")
        key_tmp = write_secure_temp_file(k_device, prefix="swav_kdev_", suffix=".bin")
        try:
            run_cmd(
                [
                    sys.executable,
                    "-m",
                    "espefuse",
                    "--chip",
                    "esp32s3",
                    "--port",
                    args.port,
                    "--do-not-confirm",
                    "burn_key",
                    block_name,
                    str(key_tmp),
                    "HMAC_UP",
                ],
                capture=False,
            )
        finally:
            wipe_and_remove(key_tmp)

        if batch_id is not None:
            print(f"[3/4] Burning BLOCK_USR_DATA batch_id={batch_id!r} (32B RS block)...")
            usr_block = encode_batch_id_efuse_block(batch_id)
            usr_tmp = write_secure_temp_file(usr_block, prefix="swav_usr_", suffix=".bin")
            try:
                run_cmd(
                    [
                        sys.executable,
                        "-m",
                        "espefuse",
                        "--chip",
                        "esp32s3",
                        "--port",
                        args.port,
                        "--do-not-confirm",
                        "burn_block_data",
                        "BLOCK_USR_DATA",
                        str(usr_tmp),
                    ],
                    capture=False,
                )
            finally:
                wipe_and_remove(usr_tmp)

    self_test_passed = False
    if not args.skip_self_test:
        print(f"[4/4] Running USB HID 0xF0 Challenge-Response loopback self-test...")
        transport = hid_opener(args.usb_wait_secs)
        try:
            verify_attest_loopback(
                transport=transport,
                expected_mac=mac,
                expected_batch_id=batch_id,
                expected_slot=args.slot,
                k_device=k_device,
            )
            self_test_passed = True
        finally:
            transport.close()

    entry = append_keyless_ledger(
        ledger_path,
        {
            "chip_mac": mac,
            "batch_id": batch_id,
            "key_slot": args.slot,
            "sku": args.sku,
            "provisioning_mode": prov_mode,
            "status": "burned_verified" if self_test_passed else "burned_untested",
            "self_test_passed": self_test_passed,
            "provisioned_at": dt.datetime.now(dt.timezone.utc).isoformat(),
        },
    )
    if args.label_csv:
        append_label_csv(args.label_csv, entry)

    sn = entry["serial_number"]
    print("\n[SUCCESS] StadiaWave adapter provisioned and recorded.")
    print(f"  Serial Label : {sn}")
    print(f"  Activate URL : https://builderclub.io/activate?sn={sn}")
    print(f"  Chip MAC     : {mac}")
    print(f"  Batch ID     : {batch_id or '<none / direct>'}")
    print(f"  Self-Test 0xF0: {'PASS' if self_test_passed else 'SKIPPED'}")
    print(f"  Keyless DB   : {ledger_path}")
    return 0


def cmd_self_test(
    args: argparse.Namespace,
    hid_opener: Callable[[float], HidTransport] = open_stadiawave_hid,
) -> int:
    has_batch_key = bool(args.k_batch or args.k_batch_file or os.environ.get("SWAV_K_BATCH"))
    has_master_key = bool(args.k_master or args.k_master_file or os.environ.get("SWAV_K_MASTER"))
    if has_batch_key:
        k_batch, embedded_bid = load_key_material(
            args.k_batch, args.k_batch_file, "SWAV_K_BATCH", "k_batch_hex"
        )
        expected_bid = normalize_batch_id(args.batch_id) if args.batch_id else embedded_bid
        if not expected_bid:
            raise ValueError("--batch-id is required when testing with K_batch")
        resolver = lambda mac, _bid: derive_device_key_from_batch(k_batch, mac)
    elif has_master_key:
        k_master, _ = load_key_material(
            args.k_master, args.k_master_file, "SWAV_K_MASTER", "k_master_hex"
        )
        expected_bid = normalize_batch_id(args.batch_id) if args.batch_id else None
        resolver = lambda mac, bid: derive_device_key(k_master, bid, mac)
    else:
        raise ValueError("Provide --k-batch-file/--k-batch or --k-master-file/--k-master")

    transport = hid_opener(args.usb_wait_secs)
    try:
        parsed = verify_attest_loopback(
            transport=transport,
            expected_mac=args.mac,
            expected_batch_id=expected_bid,
            expected_slot=args.slot,
            k_device=None,
            resolve_device_key=resolver,
        )
    finally:
        transport.close()

    print("[PASS] USB HID 0xF0 hardware attestation verified!")
    print(f"  Chip MAC : {parsed['chip_mac']}")
    print(f"  Batch ID : {parsed['batch_id'] or '<none / direct>'}")
    print(f"  Key Slot : {parsed['key_slot']}")
    return 0


def _add_provision_flags(p: argparse.ArgumentParser) -> None:
    p.add_argument("--port", help="Serial port of ESP32-S3 (e.g. /dev/cu.usbserial-10)")
    p.add_argument("--baud", type=int, default=921600, help="esptool flash baudrate")
    p.add_argument("--slot", type=int, default=0, choices=range(0, 6), help="eFuse key slot 0..5")
    p.add_argument("--batch-id", help="Factory batch ID (1..8 ASCII chars, e.g. FA2604)")
    p.add_argument("--k-batch", help="32-byte K_batch hex/base64 (factory mode)")
    p.add_argument("--k-batch-file", type=Path, help="Path to k_batch secret or handoff JSON")
    p.add_argument("--k-master", help="32-byte K_master hex/base64 (founder mode)")
    p.add_argument("--k-master-file", type=Path, help="Path to hw-master.secret")
    p.add_argument("--sku", default="SW-ADAPTER-V2", help="Product SKU recorded in keyless ledger")
    p.add_argument("--ledger", type=Path, help="Output keyless batch ledger JSON path")
    p.add_argument("--label-csv", type=Path, help="Optional CSV output for box serial labels")
    p.add_argument("--flash-firmware", action="store_true", help="Flash official firmware before burning eFuse")
    p.add_argument("--release", help="Download & SHA-256 verify GitHub firmware release ('latest' or 'firmware-vX.Y.Z')")
    p.add_argument("--cache-dir", type=Path, default=DEFAULT_FIRMWARE_CACHE_DIR, help="Local cache dir for downloaded release firmware")
    p.add_argument("--firmware-dir", type=Path, default=DEFAULT_FIRMWARE_DIR, help="ESP-IDF build dir containing flash_args")
    p.add_argument("--merged-bin", type=Path, help="Optional merged firmware binary flashed at 0x0")
    p.add_argument("--skip-efuse", action="store_true", help="Skip burning eFuse (firmware re-flash only)")
    p.add_argument("--skip-self-test", action="store_true", help="Skip post-burn USB HID 0xF0 self-test")
    p.add_argument("--usb-wait-secs", type=float, default=15.0, help="Seconds to wait for USB HID 0xFF00 enumeration")
    p.add_argument("--burn", action="store_true", help="Actually burn eFuse on hardware (IRREVERSIBLE)")
    p.add_argument("--confirm-irreversible", action="store_true", help="Required safety confirmation for --burn")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="StadiaWave Official Production Provisioning & eFuse HMAC_UP CLI"
    )
    sub = parser.add_subparsers(dest="command")

    p_derive = sub.add_parser("derive-batch", help="Derive factory K_batch from K_master (founder offline)")
    p_derive.add_argument("--batch-id", required=True, help="Batch ID (1..8 ASCII chars, e.g. FA2604)")
    p_derive.add_argument("--quota", type=int, required=True, help="Ordered unit quota ceiling")
    p_derive.add_argument("--factory-name", default="Factory-Alpha", help="Contract manufacturer identifier")
    p_derive.add_argument("--sku", default="SW-ADAPTER-V2", help="SKU for this production batch")
    p_derive.add_argument("--entitlements", default="obs-deck-pro", help="Comma-separated default plugin entitlements")
    p_derive.add_argument("--k-master", help="32-byte K_master hex/base64")
    p_derive.add_argument("--k-master-file", type=Path, help="Path to ~/.config/stadiawave/hw-master.secret")
    p_derive.add_argument("--out-handoff", type=Path, help="Output k_batch handoff JSON (chmod 600)")
    p_derive.add_argument("--out-backend-json", type=Path, help="Output keyless JSON for backend batch registration")

    p_prov = sub.add_parser("provision", help="Provision ESP32-S3 firmware + eFuse + 0xF0 self-test")
    _add_provision_flags(p_prov)

    p_test = sub.add_parser("self-test", help="Verify connected adapter via USB HID 0xF0 Challenge-Response")
    p_test.add_argument("--slot", type=int, default=0, choices=range(0, 6))
    p_test.add_argument("--mac", help="Optional expected MAC address")
    p_test.add_argument("--batch-id", help="Expected batch ID (required with --k-batch)")
    p_test.add_argument("--k-batch", help="32-byte K_batch hex/base64")
    p_test.add_argument("--k-batch-file", type=Path, help="Path to k_batch secret or handoff JSON")
    p_test.add_argument("--k-master", help="32-byte K_master hex/base64")
    p_test.add_argument("--k-master-file", type=Path, help="Path to hw-master.secret")
    p_test.add_argument("--usb-wait-secs", type=float, default=10.0)

    return parser


def main(argv: Optional[list[str]] = None) -> int:
    args_list = list(sys.argv[1:] if argv is None else argv)
    # Backward compatibility: default to `provision` when invoked without an explicit subcommand
    if not args_list or (
        args_list[0] not in ("derive-batch", "provision", "self-test", "-h", "--help")
    ):
        args_list = ["provision", *args_list]

    parser = build_parser()
    args = parser.parse_args(args_list)
    if args.command == "derive-batch":
        return cmd_derive_batch(args)
    if args.command == "self-test":
        return cmd_self_test(args)
    return cmd_provision(args)


if __name__ == "__main__":
    raise SystemExit(main())
