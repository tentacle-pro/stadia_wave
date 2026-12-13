#!/usr/bin/env python3
"""
StadiaWave Official Hardware eFuse Provisioning Tool (PoC-2)

Default mode is --dry-run (zero hardware modification).
Physical burning requires --burn --port <PORT> --confirm-irreversible.
"""

import argparse
import datetime as dt
import json
import os
import re
import secrets
import subprocess
import sys
import tempfile
from pathlib import Path

DEFAULT_DB = Path(__file__).resolve().parent / "devices_db.json"


def run_cmd(cmd: list[str], capture: bool = True) -> subprocess.CompletedProcess:
    return subprocess.run(cmd, check=True, text=True, capture_output=capture)


def read_chip_mac(port: str) -> str:
    res = run_cmd([sys.executable, "-m", "esptool", "--chip", "esp32s3", "--port", port, "read_mac"])
    m = re.search(r"MAC:\s*([0-9a-fA-F:]{17})", res.stdout)
    if not m:
        raise RuntimeError(f"Failed to parse MAC from esptool output:\n{res.stdout}")
    return m.group(1).lower()


def load_db(db_path: Path) -> dict:
    if db_path.exists():
        return json.loads(db_path.read_text(encoding="utf-8"))
    return {"devices": []}


def save_db(db_path: Path, data: dict) -> None:
    db_path.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser(description="StadiaWave ESP32-S3 eFuse HMAC_UP provisioning tool")
    parser.add_argument("--port", help="Serial port of ESP32-S3 (e.g. /dev/cu.usbserial-10)")
    parser.add_argument("--slot", type=int, default=0, choices=range(0, 6), help="eFuse key slot 0..5 (default: 0 -> BLOCK_KEY0)")
    parser.add_argument("--db", type=Path, default=DEFAULT_DB, help="Path to local devices_db.json")
    parser.add_argument("--burn", action="store_true", help="Actually burn eFuse on hardware (IRREVERSIBLE)")
    parser.add_argument("--confirm-irreversible", action="store_true", help="Required safety confirmation for --burn")
    args = parser.parse_args()

    key_bytes = secrets.token_bytes(32)
    key_hex = key_bytes.hex()
    block_name = f"BLOCK_KEY{args.slot}"

    if not args.burn:
        mac = read_chip_mac(args.port) if args.port else "aa:bb:cc:dd:ee:ff"
        db = load_db(args.db)
        entry = {
            "mac": mac,
            "slot": args.slot,
            "key_hex": key_hex,
            "mode": "dry_run",
            "provisioned_at": dt.datetime.now(dt.timezone.utc).isoformat(),
        }
        db["devices"].append(entry)
        save_db(args.db, db)
        print("[DRY-RUN] No physical eFuse touched.")
        print(f"  Chip MAC : {mac}")
        print(f"  Key Slot : {block_name} (HMAC_UP)")
        print(f"  K_device : {key_hex}")
        print(f"  Saved DB : {args.db}")
        print("\nEquivalent factory command:")
        print(f"  python -m espefuse --chip esp32s3 -p <PORT> burn_key {block_name} <key.bin> HMAC_UP")
        return 0

    if not args.port:
        parser.error("--burn requires --port")
    if not args.confirm_irreversible:
        parser.error("--burn is IRREVERSIBLE; pass --confirm-irreversible to proceed")

    mac = read_chip_mac(args.port)
    print(f"Target ESP32-S3 MAC: {mac}, burning {block_name} as HMAC_UP (read-protected)...")

    tmp_fd, tmp_path = tempfile.mkstemp(prefix="swav_efuse_", suffix=".bin")
    try:
        os.write(tmp_fd, key_bytes)
        os.close(tmp_fd)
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
                tmp_path,
                "HMAC_UP",
            ],
            capture=False,
        )
    finally:
        if os.path.exists(tmp_path):
            os.remove(tmp_path)

    db = load_db(args.db)
    db["devices"].append(
        {
            "mac": mac,
            "slot": args.slot,
            "key_hex": key_hex,
            "mode": "burned_hw",
            "provisioned_at": dt.datetime.now(dt.timezone.utc).isoformat(),
        }
    )
    save_db(args.db, db)

    print("\n[SUCCESS] eFuse HMAC_UP provisioned and read-protected.")
    print(f"  Chip MAC : {mac}")
    print(f"  Key Slot : {block_name}")
    print(f"  K_device : {key_hex}")
    print(f"  Saved DB : {args.db}")
    print("\nVerify read-protection with:")
    print(f"  python -m espefuse --chip esp32s3 -p {args.port} summary")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
