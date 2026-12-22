import json
import os
import stat
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parent))

import provision_efuse as pe  # noqa: E402


GOLDEN_K_MASTER_HEX = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"
GOLDEN_K_BATCH_HEX = "65f67798d53a9c7780132c12266647c06f76ce0354509b9237652f40352faaa2"
GOLDEN_K_DEV_FACTORY_HEX = "022acf0a9a0bea8fa6ec8bfa64202fa8b987f52ad99305e9203941f3e32bc27a"
GOLDEN_K_DEV_DIRECT_HEX = "332778c51f2646a6cf1b666ff6767946b925be208e6326cadaf188ee2fc9f089"
GOLDEN_HMAC_FACTORY_HEX = "a35ee2a66f5a433f0d9836ba8270b6fb95ecaeaa78c917a99e6bd4a86f1a94e7"
GOLDEN_HMAC_DIRECT_HEX = "a73a9bc7d5a784cb074ba77cb1cc0fdd84ec18e92a5ba02504d21a5e265bb3b4"


class FakeHidTransport:
    def __init__(
        self,
        chip_mac: str,
        k_device: bytes,
        batch_id: str | None = None,
        mode: int = 1,
        status: int = 0,
        tamper_hmac: bool = False,
    ) -> None:
        self.chip_mac = chip_mac
        self.k_device = k_device
        self.batch_id = batch_id
        self.mode = mode
        self.status = status
        self.tamper_hmac = tamper_hmac
        self.last_nonce: bytes | None = None
        self.last_slot: int = 0
        self.closed = False

    def send_feature_report(self, data: bytes) -> None:
        assert len(data) == 64
        assert data[0] == 0xF0
        assert data[1:5] == b"SWAV"
        assert data[5] == 0x0D
        self.last_slot = data[6]
        self.last_nonce = bytes(data[7:39])

    def get_feature_report(self, report_id: int, size: int) -> bytes:
        assert report_id == 0xF0
        assert size == 64
        assert self.last_nonce is not None
        out = bytearray(64)
        out[0] = 0xF0
        out[1:5] = b"SWAV"
        out[5] = 0x0D
        out[6] = self.status
        out[7] = self.mode
        out[8] = self.last_slot
        out[9:15] = bytes.fromhex(self.chip_mac.replace(":", ""))
        mac_sig = bytearray(pe.compute_device_hmac(self.k_device, self.last_nonce))
        if self.tamper_hmac:
            mac_sig[0] ^= 0xFF
        out[15:47] = mac_sig
        if self.batch_id:
            bid_bytes = self.batch_id.encode("ascii")
            out[47 : 47 + len(bid_bytes)] = bid_bytes
        return bytes(out)

    def close(self) -> None:
        self.closed = True


class ProvisionEfuseTests(unittest.TestCase):
    def test_cross_language_kdf_golden_vectors(self) -> None:
        k_master = bytes.fromhex(GOLDEN_K_MASTER_HEX)
        nonce = bytes([0xAB] * 32)
        k_batch = pe.derive_batch_key(k_master, "fa2604")
        self.assertEqual(k_batch.hex(), GOLDEN_K_BATCH_HEX)

        k_dev_factory = pe.derive_device_key(k_master, "FA2604", "84-C7-BB-57-C1-74")
        self.assertEqual(k_dev_factory.hex(), GOLDEN_K_DEV_FACTORY_HEX)
        self.assertEqual(pe.compute_device_hmac(k_dev_factory, nonce).hex(), GOLDEN_HMAC_FACTORY_HEX)

        k_dev_direct = pe.derive_device_key(k_master, None, "84c7bb57c174")
        self.assertEqual(k_dev_direct.hex(), GOLDEN_K_DEV_DIRECT_HEX)
        self.assertEqual(pe.compute_device_hmac(k_dev_direct, nonce).hex(), GOLDEN_HMAC_DIRECT_HEX)

    def test_encode_efuse_block_and_parse_flash_args(self) -> None:
        blk = pe.encode_batch_id_efuse_block("fa2604")
        self.assertEqual(len(blk), 32)
        self.assertEqual(blk[:8], b"FA2604\x00\x00")
        self.assertEqual(blk[8:], b"\x00" * 24)

        if (pe.DEFAULT_FIRMWARE_DIR / "flash_args").exists():
            opts, images = pe.parse_flash_args(pe.DEFAULT_FIRMWARE_DIR)
            self.assertIn("--flash-size", opts)
            offsets = [off for off, _ in images]
            self.assertEqual(offsets, ["0x0", "0x8000", "0x10000"])

    def test_derive_batch_and_factory_burn_with_loopback(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            tmp = Path(tmpdir)
            master_file = tmp / "hw-master.secret"
            master_file.write_text(GOLDEN_K_MASTER_HEX + "\n", encoding="utf-8")
            handoff_file = tmp / "k_batch_FA2604.secret.json"
            backend_file = tmp / "batch_register_FA2604.json"
            ledger_file = tmp / "batch_ledger_FA2604.json"
            csv_file = tmp / "labels.csv"

            rc = pe.main(
                [
                    "derive-batch",
                    "--batch-id",
                    "FA2604",
                    "--quota",
                    "1000",
                    "--factory-name",
                    "SZ-Line-A",
                    "--entitlements",
                    "obs-deck-pro,roadshow-pro",
                    "--k-master-file",
                    str(master_file),
                    "--out-handoff",
                    str(handoff_file),
                    "--out-backend-json",
                    str(backend_file),
                ]
            )
            self.assertEqual(rc, 0)
            self.assertEqual(stat.S_IMODE(handoff_file.stat().st_mode), 0o600)
            handoff = json.loads(handoff_file.read_text(encoding="utf-8"))
            self.assertEqual(handoff["k_batch_hex"], GOLDEN_K_BATCH_HEX)
            backend = json.loads(backend_file.read_text(encoding="utf-8"))
            self.assertNotIn("k_batch_hex", backend)
            self.assertEqual(backend["quota_limit"], 1000)

            # Prepare mock firmware directory
            fw_dir = tmp / "fw"
            (fw_dir / "bootloader").mkdir(parents=True)
            (fw_dir / "partition_table").mkdir(parents=True)
            (fw_dir / "bootloader" / "bootloader.bin").write_bytes(b"boot")
            (fw_dir / "partition_table" / "partition-table.bin").write_bytes(b"part")
            (fw_dir / "stadia_wireless_adapter.bin").write_bytes(b"app")
            (fw_dir / "flash_args").write_text(
                "--flash-mode dio --flash-freq 80m --flash-size 16MB\n"
                "0x0 bootloader/bootloader.bin\n"
                "0x8000 partition_table/partition-table.bin\n"
                "0x10000 stadia_wireless_adapter.bin\n",
                encoding="utf-8",
            )

            recorded_cmds: list[list[str]] = []
            seen_temp_files: list[bytes] = []

            def fake_run(cmd: list[str], capture: bool = True, cwd=None):
                recorded_cmds.append(cmd)
                if "read_mac" in cmd:
                    return SimpleNamespace(stdout="MAC: 84:c7:bb:57:c1:74\n")
                if "summary" in cmd:
                    return SimpleNamespace(
                        stdout=json.dumps(
                            {
                                "KEY_PURPOSE_0": {"value": "USER"},
                                "BLOCK_KEY0": {"value": "00" * 32},
                                "BLOCK_USR_DATA": {"value": "00" * 32},
                            }
                        )
                    )
                if "burn_key" in cmd or "burn_block_data" in cmd:
                    bin_path = Path(cmd[-2] if "burn_key" in cmd else cmd[-1])
                    seen_temp_files.append(bin_path.read_bytes())
                return SimpleNamespace(stdout="")

            k_dev_expected = bytes.fromhex(GOLDEN_K_DEV_FACTORY_HEX)
            fake_hid = FakeHidTransport(
                chip_mac="84:c7:bb:57:c1:74",
                k_device=k_dev_expected,
                batch_id="FA2604",
            )

            parser = pe.build_parser()
            args = parser.parse_args(
                [
                    "provision",
                    "--port",
                    "/dev/cu.mock0",
                    "--k-batch-file",
                    str(handoff_file),
                    "--batch-id",
                    "FA2604",
                    "--flash-firmware",
                    "--firmware-dir",
                    str(fw_dir),
                    "--ledger",
                    str(ledger_file),
                    "--label-csv",
                    str(csv_file),
                    "--burn",
                    "--confirm-irreversible",
                ]
            )
            rc = pe.cmd_provision(args, run_cmd=fake_run, hid_opener=lambda _t: fake_hid)
            self.assertEqual(rc, 0)
            self.assertTrue(fake_hid.closed)

            # Verify sequence: read_mac -> write-flash -> espefuse summary -> burn_key -> burn_block_data
            joined = [" ".join(c) for c in recorded_cmds]
            self.assertTrue(any("write-flash" in s for s in joined))
            self.assertTrue(any("burn_key BLOCK_KEY0" in s and "HMAC_UP" in s for s in joined))
            self.assertTrue(any("burn_block_data BLOCK_USR_DATA" in s for s in joined))
            self.assertEqual(seen_temp_files[0], k_dev_expected)
            self.assertEqual(seen_temp_files[1], b"FA2604" + b"\x00" * 26)

            # Verify ledger is 100% keyless
            ledger_text = ledger_file.read_text(encoding="utf-8")
            self.assertNotIn(GOLDEN_K_MASTER_HEX, ledger_text)
            self.assertNotIn(GOLDEN_K_BATCH_HEX, ledger_text)
            self.assertNotIn(GOLDEN_K_DEV_FACTORY_HEX, ledger_text)
            self.assertNotIn("key_hex", ledger_text)
            ledger_doc = json.loads(ledger_text)
            self.assertEqual(ledger_doc["devices"][0]["serial_number"], "SW-FA2604-0001")
            self.assertTrue(ledger_doc["devices"][0]["self_test_passed"])
            self.assertIn("SW-FA2604-0001,84:c7:bb:57:c1:74,FA2604", csv_file.read_text(encoding="utf-8"))

    def test_founder_direct_burn_skips_usr_data_and_loopback_negatives(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            tmp = Path(tmpdir)
            master_file = tmp / "hw-master.secret"
            master_file.write_text(GOLDEN_K_MASTER_HEX, encoding="utf-8")
            ledger_file = tmp / "batch_ledger_direct.json"

            recorded_cmds: list[list[str]] = []

            def fake_run(cmd: list[str], capture: bool = True, cwd=None):
                recorded_cmds.append(cmd)
                if "read_mac" in cmd:
                    return SimpleNamespace(stdout="MAC: 84:c7:bb:57:c1:74\n")
                return SimpleNamespace(stdout="")

            k_dev_direct = bytes.fromhex(GOLDEN_K_DEV_DIRECT_HEX)
            fake_hid = FakeHidTransport(
                chip_mac="84:c7:bb:57:c1:74",
                k_device=k_dev_direct,
                batch_id=None,
            )
            parser = pe.build_parser()
            args = parser.parse_args(
                [
                    "provision",
                    "--port",
                    "/dev/cu.mock0",
                    "--k-master-file",
                    str(master_file),
                    "--ledger",
                    str(ledger_file),
                    "--burn",
                    "--confirm-irreversible",
                ]
            )
            rc = pe.cmd_provision(args, run_cmd=fake_run, hid_opener=lambda _t: fake_hid)
            self.assertEqual(rc, 0)
            self.assertFalse(any("burn_block_data" in " ".join(c) for c in recorded_cmds))

            # Negative loopback tests
            bad_hmac = FakeHidTransport("84:c7:bb:57:c1:74", k_dev_direct, tamper_hmac=True)
            with self.assertRaises(RuntimeError):
                pe.verify_attest_loopback(bad_hmac, "84:c7:bb:57:c1:74", None, 0, k_dev_direct)

            bad_mode = FakeHidTransport("84:c7:bb:57:c1:74", k_dev_direct, mode=2)
            with self.assertRaises(RuntimeError):
                pe.verify_attest_loopback(bad_mode, "84:c7:bb:57:c1:74", None, 0, k_dev_direct)

            wrong_batch = FakeHidTransport("84:c7:bb:57:c1:74", k_dev_direct, batch_id="OTHER99")
            with self.assertRaises(RuntimeError):
                pe.verify_attest_loopback(wrong_batch, "84:c7:bb:57:c1:74", "FA2604", 0, k_dev_direct)

    def test_preburn_guard_blocks_already_provisioned_slot(self) -> None:
        summary = {
            "KEY_PURPOSE_0": {"value": "HMAC_UP"},
            "BLOCK_KEY0": {"value": "ab" * 32},
        }
        with self.assertRaises(RuntimeError):
            pe.check_efuse_ready_for_burn(summary, slot=0, expected_batch_id="FA2604")

    def test_release_download_verify_and_tamper_rejection(self) -> None:
        import hashlib

        boot = b"BOOT-IMG"
        part = b"PART-TBL"
        app = b"APP-FIRMWARE-V120"

        def mk_manifest(tag: str, ver: str, app_bytes: bytes) -> bytes:
            doc = {
                "version": ver,
                "tag": tag,
                "chip": "esp32s3",
                "flash": {"mode": "dio", "size": "16MB", "freq": "80m"},
                "parts": [
                    {"path": "bootloader.bin", "offset": "0x0", "size": len(boot), "sha256": hashlib.sha256(boot).hexdigest()},
                    {"path": "partition-table.bin", "offset": "0x8000", "size": len(part), "sha256": hashlib.sha256(part).hexdigest()},
                    {"path": "stadia_wireless_adapter.bin", "offset": "0x10000", "size": len(app_bytes), "sha256": hashlib.sha256(app_bytes).hexdigest()},
                ],
            }
            return json.dumps(doc).encode("utf-8")

        m_100 = mk_manifest("firmware-v0.1.0", "0.1.0", app)
        m_120 = mk_manifest("firmware-v0.1.2", "0.1.2", app)

        def rel_entry(tag: str, manifest_bytes: bytes, prerelease: bool = False) -> dict:
            base = f"https://example.test/{tag}"
            return {
                "tag_name": tag,
                "draft": False,
                "prerelease": prerelease,
                "assets": [
                    {"name": "manifest.json", "browser_download_url": f"{base}/manifest.json", "digest": f"sha256:{hashlib.sha256(manifest_bytes).hexdigest()}"},
                    {"name": "bootloader.bin", "browser_download_url": f"{base}/bootloader.bin"},
                    {"name": "partition-table.bin", "browser_download_url": f"{base}/partition-table.bin"},
                    {"name": "stadia_wireless_adapter.bin", "browser_download_url": f"{base}/stadia_wireless_adapter.bin"},
                ],
            }

        releases = [
            {"tag_name": "app-v9.9.9", "draft": False, "prerelease": False, "assets": []},
            rel_entry("firmware-v0.1.0", m_100),
            rel_entry("firmware-v0.1.2", m_120),
            rel_entry("firmware-v0.2.0", m_120, prerelease=True),
        ]
        blobs = {
            "https://example.test/api": json.dumps(releases).encode("utf-8"),
            "https://example.test/firmware-v0.1.0/manifest.json": m_100,
            "https://example.test/firmware-v0.1.2/manifest.json": m_120,
            "https://example.test/firmware-v0.1.2/bootloader.bin": boot,
            "https://example.test/firmware-v0.1.2/partition-table.bin": part,
            "https://example.test/firmware-v0.1.2/stadia_wireless_adapter.bin": app,
            "https://example.test/firmware-v0.1.0/bootloader.bin": boot,
            "https://example.test/firmware-v0.1.0/partition-table.bin": part,
            "https://example.test/firmware-v0.1.0/stadia_wireless_adapter.bin": app,
        }

        with tempfile.TemporaryDirectory() as tmpdir:
            cache = Path(tmpdir) / "fw_cache"
            # latest picks firmware-v0.1.2 (ignores app-v9.9.9 and prerelease firmware-v0.2.0)
            tag, out_dir = pe.download_firmware_release(
                "latest",
                cache_dir=cache,
                http_get=lambda url, accept=None: blobs[url],
                releases_api_url="https://example.test/api",
            )
            self.assertEqual(tag, "firmware-v0.1.2")
            opts, images = pe.parse_flash_args(out_dir)
            self.assertIn("16MB", opts)
            self.assertEqual([off for off, _ in images], ["0x0", "0x8000", "0x10000"])

            # Pinned version picks firmware-v0.1.0
            tag_pin, _ = pe.download_firmware_release(
                "v0.1.0",
                cache_dir=cache,
                http_get=lambda url, accept=None: blobs[url],
                releases_api_url="https://example.test/api",
            )
            self.assertEqual(tag_pin, "firmware-v0.1.0")

            # Tampered asset rejected by SHA-256 verification
            bad_blobs = dict(blobs)
            bad_blobs["https://example.test/firmware-v0.1.2/stadia_wireless_adapter.bin"] = b"EVIL-APP"
            with self.assertRaises(RuntimeError):
                pe.download_firmware_release(
                    "latest",
                    cache_dir=Path(tmpdir) / "fw_cache_bad",
                    http_get=lambda url, accept=None: bad_blobs[url],
                    releases_api_url="https://example.test/api",
                )


if __name__ == "__main__":
    unittest.main()
