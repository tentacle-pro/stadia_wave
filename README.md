<div align="center">

# StadiaWave

**Revive your Google Stadia Controller with a $5 ESP32-S3 — zero controller modding, driverless wireless gamepad + stereo audio + PTT mic on macOS & Windows, plus a cross-platform Desktop Remote & Voice Vibe-Coding Companion.**

[English](README.md) | [简体中文](README_zh.md)

[![License](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)
[![Firmware](https://img.shields.io/badge/ESP32--S3-ESP--IDF%20v6.1.1-E7352C.svg)](esp32s3/stage-1_firmware/README.md)
[![Desktop](https://img.shields.io/badge/Companion-Rust%201.97%20%7C%20NSH%200.6-orange.svg)](docs/stage-2/plan.md)
[![Platforms](https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%2010%2F11%20%7C%20Linux-lightgrey.svg)](#three-mode-architecture)

</div>

<!-- ![StadiaWave Hero Banner](docs/assets/hero-banner.png) -->
> 📷 **Image Placeholder — `docs/assets/hero-banner.png`** *(Concept / Hero Visual, 16:9, ~1600×900)*  
> **What to show**: A clean desk scene or polished graphic featuring a Google Stadia Controller with 3.5mm headphones plugged in, a compact ESP32-S3 USB dongle plugged into a laptop/desktop, and subtle visual callouts for **"Driverless Wireless Gamepad"**, **"48kHz Stereo + PTT Mic"**, and **"Voice Vibe Coding"**.

---

StadiaWave is a **two-stage hardware + desktop project** hosted in a single monorepo containing both the **ESP32-S3 wireless adapter firmware** (`esp32s3/stage-1_firmware`) and the **cross-platform desktop app (`StadiaWave Companion`)** for macOS, Windows, and Linux.

- **Stage 1 (v1.0 Stable)** turns an off-the-shelf `ESP32-S3-N16R8` board into a **plug-and-play physical wireless receiver** for stock Wi-Fi Stadia Controllers — no custom controller firmware, no router DNS hacks, and no virtual drivers required.
- **Stage 2 & 2.5 (Complete)** introduces **StadiaWave Companion**, a pure-Rust desktop app that connects directly to the ESP32-S3 over USB, switches the adapter on the fly into **Remote Mode** for full 17-button desktop orchestration & **Voice Vibe Coding**, and even includes a **built-in official Stadia firmware flasher** (Wi-Fi ↔ Bluetooth).

---

## Why StadiaWave?

Google's official Bluetooth mode saved Stadia Controllers from becoming e-waste, but it permanently drops the **3.5mm headset jack** and **built-in Assistant microphone** over wireless. Meanwhile, early software-only Wi-Fi bridges required router DHCP/DNS tricks and third-party virtual drivers.

StadiaWave moves the entire wireless cloud emulation onto a tiny ESP32-S3 USB dongle so the controller works **as intended, out of the box**:

| Feature | Google Official Bluetooth Mode | Early Software Wi-Fi Bridges | **StadiaWave (ESP32-S3 + Companion)** |
| :--- | :---: | :---: | :---: |
| Stock controller firmware (zero mod) | Official BT flash | Stock Wi-Fi | **Stock Wi-Fi** *(built-in Wi-Fi ↔ BT flasher included)* |
| Router DNS / DHCP configuration | None | Required | **None (self-contained SoftAP + 1-click BLE pairing)** |
| Third-party virtual drivers (`ViGEmBus` / `BlackHole`) | None | Required | **None (native USB DS4 / XInput + UAC 2.0)** |
| Buttons, sticks, triggers & dual rumble | Yes | Yes | **Yes (macOS DS4 & Windows native XInput)** |
| Wireless 3.5mm stereo headphones | ❌ Not supported | Complex setup | **✅ 48kHz true stereo UAC 2.0** |
| Wireless built-in PTT microphone | ❌ Not supported | Complex setup | **✅ `Assistant` key PTT UAC 2.0 mic** |
| Desktop remote & Voice Vibe Coding | ❌ | Partial | **✅ Dedicated Remote Mode (zero game interference)** |

> Curious why we didn't write custom firmware for the Stadia Controller itself? See [Why Not Custom Controller Firmware?](docs/why-not-custom-controller-firmware.md).

---

## Three-Mode Architecture

Depending on whether it is plugged into a computer, switched via Companion, or powered standalone, the ESP32-S3 adapter operates in one of three clean modes:

```mermaid
flowchart LR
    Controller["Google Stadia Controller<br/>(Stock Wi-Fi Firmware 282115)"]
    ESP32["ESP32-S3-N16R8 Adapter<br/>SoftAP + DNS/HTTPS + WebRTC/SRTP + Dual-Core Opus"]

    Controller <-->|"Wi-Fi Direct (SoftAP)<br/>Controls · Rumble · 48kHz Audio"| ESP32

    ESP32 -->|"Mode 1: Gamepad (Default)"| M1["macOS/Linux: DS4 HID (054C:09CC)<br/>Windows: Auto XInput (1209:57A1)<br/>+ Dual UAC 2.0 Audio"]
    ESP32 -->|"Mode 2: Remote (1-Click in Companion)"| M2["Vendor HID 0xFF00 (1209:57A2)<br/>+ Dual UAC 2.0 Audio<br/>(Desktop Mapping · Rhai · Voice ASR)"]
    ESP32 -.->|"Mode 3: Standalone (Planned)"| M3["Smart Home Voice Hub<br/>(USB Charger · Independent Wi-Fi STA)"]
```

<!-- ![Three-Mode Concept Diagram](docs/assets/three-modes-diagram.png) -->
> 📷 **Image Placeholder — `docs/assets/three-modes-diagram.png`** *(Concept Infographic, 16:9, ~1600×900)*  
> **What to show**: A clean illustrated diagram showing the 3 modes side by side: (1) **Gamepad Mode** plugged into Mac/PC for gaming with headset; (2) **Remote Mode** with `StadiaWave Companion` controlling an IDE/terminal via voice + shortcuts; (3) **Smart Home Hub (Planned)** plugged into a USB wall charger.

| Mode | How to Enter | USB Identity | Persisted in NVS? | Primary Use |
| :--- | :--- | :--- | :---: | :--- |
| **Mode 1 · Gamepad** *(Default)* | Plug into any Mac / PC | macOS & Linux: `DS4 HID (054C:09CC)` + Dual UAC 2.0<br>Windows 10/11: `XInput (1209:57A1)` + Dual UAC 2.0 | Manual DS4↔XInput combo only | Plug-and-play gaming, headset & mic without running Companion |
| **Mode 2 · Remote** | 1-click toggle in `Wave Companion` | `StadiaWave Remote (1209:57A2)`: Vendor HID (`0xFF00`) + Dual UAC 2.0 | **No (RAM only)** | Dedicated Companion control & Voice Vibe Coding; OS ignores it as a gamepad so background games never misfire |
| **Mode 3 · Smart Home Hub** *(Planned)* | USB charger (no host) or explicit switch | Standalone Wi-Fi STA | Yes | Offline/cloud smart-home voice remote |

> **Safe fallback by design**: Remote Mode is never written to NVS. When you quit `Wave Companion`, the adapter automatically re-enumerates back into Gamepad Mode in ~250ms. If the app crashes or loses power, simply replug USB or reopen Companion.

---

## Stage 1: ESP32-S3 Wireless Adapter (`v1.0 Stable`)

The Stage 1 firmware turns a single `ESP32-S3-N16R8` board into a self-contained wireless bridge for your stock Stadia Controller:

- **Zero-Mod Offline Cloud Emulation & 1-Click BLE Pairing**:
  - Hosts a unique SoftAP per adapter (`StadiaWave-XXXX` with hardware-RNG 8-char password persisted in NVS), wildcard DNS (`:53`), SNTP (`:123`), GTS 3-tier HTTPS signaling, and instant Clearcut SNI rejection.
  - Put your Stadia Controller into setup mode (`Y + Stadia`), press the board's `BOOT` (`GPIO0`) button once, and the ESP32-S3 automatically pairs it over BLE with RSA PKCS#1 v1.5 encryption.
- **Driverless Cross-Platform USB Composite (`StadiaWave Adapter`)**:
  - **macOS / Linux / Browsers**: Enumerates as DualShock 4 v2 HID (`054C:09CC`) + two independent UAC 2.0 audio devices (`StadiaWave Headphone` & `StadiaWave Mic`).
  - **Windows 10/11**: Automatically detects the Windows `0xEE` MS OS String Descriptor and soft-re-enumerates into composite Xbox 360 XInput (`1209:57A1`, `MSFT100` / `XUSB10`), loading native `xusb22.sys` (controller + dual rumble) and `usbaudio2.sys` (headphone + mic) with zero driver installation.
  - **Manual DS4 ↔ XInput Switch**: Hold **`L1 + R1 + Options (...) + Menu (=)` for 3 seconds** until the controller rumbles briefly to toggle and save the preferred gamepad mode.
- **Dual-Core Zero-Pop Full-Duplex Audio**:
  - **Headphones (`StadiaWave Headphone`)**: 48kHz 2-channel true stereo, lock-free SPSC ring buffer, damped async USB feedback PLL, Core 1 Opus encoding (`64kbps`), WMM `AC_VO` voice queue, and OS volume (`-50dB..0dB`) / mute support.
  - **Microphone (`StadiaWave Mic`)**: Core 0 Opus decoding with `+12dB` default gain (`-12dB..+24dB` OS slider); **standard PTT behavior** — muted by default with solid white LED, hold **`Assistant`** to unmute (auto-muting the first 3 frames to suppress hardware click), release to stop.
  - **Real-world benchmark**: Dual-core full-duplex Opus encoding + decoding uses only **39.0% of Core 1** (`7.79ms / 20ms`) at **50fps with zero dropped frames**.

<!-- ![ESP32-S3 Hardware Setup Photo](docs/assets/hardware-setup.jpg) -->
> 📷 **Image Placeholder — `docs/assets/hardware-setup.jpg`** *(Real Hardware Photo, 4:3 or 16:9, ~1400×900)*  
> **What to show**: Close-up photo of the `ESP32-S3-N16R8` dual-USB board beside the Stadia Controller, with clear callout arrows labeling: ① **USB-OTG Port** (connect to Mac/PC for gamepad & audio), ② **UART Port** (flashing & serial logs only), and ③ **`BOOT` (`GPIO0`) Button** (1-click BLE pairing).

---

## Stage 2 & 2.5: StadiaWave Companion

`StadiaWave Companion` is a lightweight native desktop application built in **Rust (`1.97`, edition `2024`) + NSH `0.7.2`**. It talks directly to your ESP32-S3 adapter over USB (no `wave-bridge` or `stadiacast` relay needed) and unlocks three flagship workflows:

<!-- ![StadiaWave Companion Overview](docs/assets/companion-overview.png) -->
> 📷 **Image Placeholder — `docs/assets/companion-overview.png`** *(Desktop App Screenshot, ~1020×520)*  
> **What to show**: Main Overview screen of `Wave Companion` showing the **"Computer — ESP32-S3 Adapter — Stadia Controller"** visual topology, live battery & 3.5mm headset telemetry, and the central **Gamepad ↔ Remote** one-click mode toggle card.

### 1. Voice Vibe Coding (Man-in-the-Loop Dictation)
Code from the couch or step back from your keyboard without blind auto-typing mistakes:
1. Hold **`Assistant`** on the Stadia Controller and speak naturally; release when done.
2. Companion captures the 16kHz audio directly from `StadiaWave Mic` (or hands off to **VoxtMini** on macOS) and transcribes it into a floating confirmation overlay.
3. Press **`A`** to paste into the focused editor/terminal, or **`B`** to discard (or cancel mid-recording).

- **macOS Local-First Integration**: First-class integration with open-source **VoxtMini** (local ASR models, personal dictionary, and LLM cleanup via `voxtmini-ctl --deliver clipboard`).
- **7 Built-in Cloud / Remote ASR Providers (All Platforms)**:
  - **Streaming WebSocket**: ByteDance Doubao (SAUC), Alibaba Cloud Bailian (DashScope), Google Gemini Live
  - **File Upload**: OpenAI Whisper/Transcribe, StepFun, Zhipu GLM-ASR, Xiaomi MiMo (plus any OpenAI-compatible endpoint)

<!-- ![Voice Vibe Coding Overlay](docs/assets/voice-vibe-coding.png) -->
> 📷 **Image Placeholder — `docs/assets/voice-vibe-coding.png`** *(Real Usage Screenshot, 16:9, ~1600×900)*  
> **What to show**: A coding IDE (e.g. Cursor / VS Code / Terminal) in the background with the StadiaWave floating voice draft overlay visible in front, displaying a transcribed coding prompt and the **`A Paste · B Discard`** action hints.

### 2. Desktop Button Mapping & Rhai Behavior Runtime
Turn all 17 controller inputs into a programmable desktop remote when in Remote Mode:
- **Built-in Desktop Controls**: Left stick pointer movement, right stick scrolling, `L2`/`R2` speed boost & precision slow-down, `X`/`Y` mouse clicks & drag, `L1` app switcher, `D-Pad` workspace switching, and interactive shortcut recording.
- **Sandboxed Rhai Behavior Engine**: Write or load hot-reloadable JSON + Rhai behavior rules with scoped key-lease management (automatically releasing held keys on disconnect, voice takeover, or error).

<!-- ![Companion Mapping & ASR Settings](docs/assets/companion-mapping-asr.png) -->
> 📷 **Image Placeholder — `docs/assets/companion-mapping-asr.png`** *(Desktop App Screenshot / Side-by-Side Collage, 16:9)*  
> **What to show**: Left: Button Mapping screen with visual Stadia controller hotspots and shortcut recorder. Right: Settings screen showing the macOS VoxtMini card and the 2-column remote ASR provider cards (`Streaming` / `Upload` badges).

### 3. Built-in Official Firmware Flasher (`Stage 2.5`)
Already flashed your Stadia Controller to Google's official Bluetooth mode and want to switch back to Wi-Fi for StadiaWave — or switch back to Bluetooth anytime?
- `Wave Companion` includes a **5-step guided USB flasher** (`crates/flasher`) supporting free **Wi-Fi (`282115`) ↔ Bluetooth (`337784`)** official firmware switching across macOS, Windows, and Linux — no Chrome WebUSB required.
- **Zero proprietary binaries bundled**: Fetches from verified community mirrors on demand (or imports local `.bin` files) with mandatory **SHA-256 verification**, **hardware serial/DVT guardrails**, and **low-battery (<10%) brick protection**.

<!-- ![StadiaWave Built-in Firmware Flasher](docs/assets/companion-flasher.png) -->
> 📷 **Image Placeholder — `docs/assets/companion-flasher.png`** *(Desktop App Screenshot, ~1020×520)*  
> **What to show**: The 5-step Stadia Controller Firmware Flasher wizard inside `Wave Companion` (Verify → Unlock NXP SDP → Flash Progress → Complete), highlighting the Wi-Fi `282115` ↔ Bluetooth `337784` selector and safety checks.

---

## Quick Start

> Both the **ESP32-S3 firmware** (`esp32s3/stage-1_firmware`) and the **macOS / Windows / Linux desktop app** (`apps/companion` + `crates/*`) live in this repository.

### Path A: Hardware Wireless Adapter Only (Stage 1 — Plug & Play)

1. **Hardware needed**:
   - A Google Stadia Controller running **stock Wi-Fi firmware (`282115`)**. *(If yours is on Bluetooth mode, use Path B's built-in flasher first!)*
   - An **`ESP32-S3-N16R8`** dual-USB development board (16MB Flash, 8MB Octal PSRAM).
2. **Flash the firmware**:
   - **Option 1 — Web Flasher (Recommended, zero setup)**: Open the [**StadiaWave Web Flasher**](https://tentacle-pro.github.io/stadia_wave/) in **Chrome / Edge**, hold the **`BOOT` (`GPIO0`)** button while plugging in the board via USB, and click **Connect & Flash** (preserves existing NVS pairing settings).
   - **Option 2 — Build & flash from source** (requires ESP-IDF v6.1.1):
     ```bash
     cd esp32s3/stage-1_firmware
     source ../prepare_runtime.sh
     idf.py build
     idf.py -p /dev/cu.usbmodemXXXX flash monitor
     ```
3. **Connect & pair**:
   - Plug the board's **USB-OTG port** into your Mac or Windows PC (the UART port is only for flashing/logs).
   - Hold **`Y + Stadia`** on the controller until the orange LED blinks (BLE setup mode).
   - Short-press the **`BOOT` (`GPIO0`)** button on the ESP32-S3 board. Within seconds, the controller pairs, connects to the adapter's SoftAP, and turns solid white — ready for gaming, 3.5mm stereo audio, and `Assistant` PTT mic!

### Path B: Desktop Companion, Voice Vibe Coding & Firmware Flasher (Stage 2 + 2.5)

Requires **Rust 1.97** (automatically picked up via `rust-toolchain.toml`), plus the **Xcode / Command Line Tools macOS SDK with `libclang`** (`xcode-select --install`) because `cpal` → `coreaudio-sys` generates CoreAudio bindings with bindgen. Both macOS scripts below self-check the toolchain, the SDK and the signing identity first, and stop with an actionable message instead of a `coreaudio-sys` build-script panic.

- **Run on macOS (signed `.app` bundle for persistent Accessibility permissions)**:
  ```bash
  export APPLE_SIGNING_IDENTITY="Apple Development: Your Name (TEAMID)"
  ./scripts/run-companion.sh
  ```
- **Build & package macOS release `.app`**:
  ```bash
  APPLE_SIGNING_IDENTITY="Apple Development: Your Name (TEAMID)" ./scripts/package-macos.sh
  ```
- **Run from source (macOS / Windows / Linux)**:
  ```bash
  cargo run -p wave-companion --release
  ```
  > On macOS, running via `cargo run` inherits permissions from your terminal instead of `Wave Companion.app`. See [macOS Permissions Guide](docs/macos-permissions.md) for details.

---

## Roadmap & Status

| Milestone | Scope | Status |
| :--- | :--- | :---: |
| **Stage 1 (`v1.0`)** | ESP32-S3-N16R8 driverless wireless adapter (DS4 / auto XInput, 48kHz stereo headphones, PTT mic, dual rumble, 1-click BLE pairing) | ✅ Complete |
| **Stage 2** | Remote Mode (`Vendor HID 0xFF00`), `Wave Companion` USB direct connect, VoxtMini + 7 cloud ASR providers, desktop mapping & Rhai runtime | ✅ Complete |
| **Stage 2.5** | Cross-platform built-in Stadia Controller official firmware flasher (`Wi-Fi 282115` ↔ `Bluetooth 337784`) with brick-protection guardrails | ✅ Complete |
| **Stage 2.6** | **AI-Assisted Keybinding Plugins** — describe shortcuts/macros in natural language to generate & hot-mount Rhai plugins with conflict detection ([Design Doc](docs/stage-2/stage-2.6-plan.md)) | 🚧 In Progress |
| **Mode 3** | **Smart Home Voice Hub** — standalone USB-powered ESP32-S3 Wi-Fi STA mode for offline/cloud home control | 🔮 Planned |

---

## Documentation

> Note: Many in-depth engineering design docs under `docs/` are currently written in Chinese.

- **Stage 1 Firmware**: [Stage 1 Firmware README](esp32s3/stage-1_firmware/README.md) · [Stage 1 Plan](docs/stage-1/plan.md) · [Stage 1 Progress](docs/stage-1/progress.md)
- **Stage 2 & 2.5 Companion**: [Stage 2 Architecture & Plan](docs/stage-2/plan.md) · [Stage 2 Progress](docs/stage-2/progress.md) · [Stage 2.5 Flasher Plan](docs/stage-2/flasher-plan.md) · [Stage 2.6 AI Plugins Plan](docs/stage-2/stage-2.6-plan.md)
- **Deep Dives**: [Why Not Custom Controller Firmware?](docs/why-not-custom-controller-firmware.md) · [ESP32 Modes & Protocol](docs/esp32-modes-and-protocol.md) · [Button Mapping](docs/button-mapping.md) · [Behavior Runtime](docs/behavior-runtime.md) · [ASR Providers](docs/asr-providers.md) · [macOS Permissions](docs/macos-permissions.md)

---

## FAQ

<details>
<summary><strong>1. My Stadia Controller was already flashed to Google's Bluetooth mode. Can I still use StadiaWave?</strong></summary>

Yes! Open **StadiaWave Companion**, connect your Stadia Controller directly to your computer via a USB data cable, and use the built-in **Firmware Flasher Wizard (Stage 2.5)** to safely switch it back to official Wi-Fi firmware (`282115`). You can switch back to Bluetooth (`337784`) anytime you like.
</details>

<details>
<summary><strong>2. Do I need to install ViGEmBus, OpenJoystickDriver, BlackHole, or VB-CABLE?</strong></summary>

No. The ESP32-S3 enumerates as standard class-compliant USB devices: DualShock 4 HID + UAC 2.0 on macOS/Linux, and native Microsoft `xusb22.sys` (Xbox 360 XInput) + `usbaudio2.sys` on Windows 10/11.
</details>

<details>
<summary><strong>3. What happens if Wave Companion crashes while in Remote Mode? Will my adapter be stuck?</strong></summary>

No. Remote Mode is held only in ESP32-S3 RAM and never persisted to NVS. Unplugging and replugging the USB adapter — or simply reopening Companion — immediately restores normal Gamepad Mode.
</details>

<details>
<summary><strong>4. Why not flash custom firmware onto the Stadia Controller directly?</strong></summary>

The Stadia Controller's BLE setup cannot inject proxy/DNS settings, its Wi-Fi stack relies on hardcoded UDP WebRTC/SRTP protocols, and its locked bootloader makes custom firmware impractical for everyday users. Offloading protocol emulation to a \$5 ESP32-S3 keeps the controller 100% stock while delivering zero-config plug-and-play usability. See [docs/why-not-custom-controller-firmware.md](docs/why-not-custom-controller-firmware.md).
</details>

---

## Acknowledgements & License

StadiaWave stands on the shoulders of awesome open-source work:
- [Stadiacast](https://github.com/StadiaMemories) & community protocol research on the Stadia Wi-Fi protocol stack
- [luigimannoni/stadia-controller-flasher](https://github.com/luigimannoni/stadia-controller-flasher) & [StadiaMemories/firmware](https://github.com/StadiaMemories/firmware) for the NXP SDP/mboot flashing protocol and community archives
- [ESP-IDF](https://github.com/espressif/esp-idf), [TinyUSB](https://github.com/hathach/tinyusb), [Opus](https://opus-codec.org/), [NSH](https://github.com/nsh-rs), and **VoxtMini**

Licensed under the **Apache License 2.0** — see [LICENSE](LICENSE) for details.  
*Compliance notice: This repository does **not** include or redistribute any proprietary Google Stadia firmware binaries or NXP flashloaders.*
