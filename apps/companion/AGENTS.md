# Wave Companion Guidelines (`apps/companion/AGENTS.md`)

> 桌面端主应用（`wave-companion`），负责手柄接入、行为编排 UI、ASR 语音转写、草稿确认与系统级模拟输入（Vibe Coding 工作流）。

## 1. UI 框架与多平台原则：NSH (`nsh.dev`, v0.7.2)

- **框架锁定**：使用纯 Rust 跨平台 GUI 框架 **NSH (`nsh-core = "0.7.2"`, `nsh-base = "0.7.2"`)**，不使用 SwiftUI / Electron / Tauri。
- **Window model v2（0.7.x）**：应用根组件渲染的是不可见 host，主机不会显示窗口；主界面必须在根组件里用 `nsh_core::element::desktop::window().id("main").content(...)` 显式声明。窗口相关的 `current_window()`、`on_close_press`、`state()` 只能在 `content` 闭包内使用，否则 App 会出现「有进程、零窗口」的闪退假象。
- **跨平台隔离规范**：
  - 业务状态、页面逻辑、编排配置、ASR 客户端与网络客户端必须保持纯 Rust 跨平台（macOS / Windows / Linux 可编译）。
  - macOS 专属 API（`nsh-platform-macos`、`objc2-*`、`CGEvent`、Keychain `apple-native`、`NSWorkspace`）**必须收敛在 `#[cfg(target_os = "macos")]` 边界内**（如 `desktop.rs`），严禁把 macOS 原生类型直接泄漏到跨平台页面或 `crates/` 中，为后续 Windows / Linux 多平台编译留出干净接口。

## 2. 模块清单（`src/`）

- `main.rs` / `lib.rs`：应用入口、NSH 生命周期、主窗口、退出自动回退手柄模式与状态调度
- `pages.rs` / `mapping_page.rs`：NSH 视图页面（概览含 USB 模式切换与 Gamepad Tester 入口、按键映射、设置含 ASR 配置与测试、关于；已移除独立「诊断」页）
- `mapping.rs` / `behaviors.rs`：手柄事件映射与行为触发调度
- `asr.rs` / `dictation.rs` / `voxtmini.rs`：语音识别后端（macOS 优先集成 VoxtMini `voxtmini-ctl` 外部触发；跨平台支持 OpenAI 兼容远程/本机上传）与 Man-in-the-Loop 草稿确认流
- `desktop.rs`：macOS 前台 App 检测、剪贴板与辅助功能模拟按键/粘贴（`#[cfg(target_os = "macos")]`）
- `network.rs`：USB 硬件适配器后台工作线程（封装 `wave-adapter` 100Hz HID 轮询、模式切换与 `StadiaWave Mic` PTT 本地录音）
- `statistics.rs`：使用统计

## 3. macOS 运行与权限要点

- 开发启动优先使用 `./scripts/run-companion.sh`（需设置 `APPLE_SIGNING_IDENTITY`），避免 ad-hoc 签名导致 macOS 反复索要 **本地网络** 与 **设备控制和数据访问（辅助功能）** 权限。
- 两个 macOS 构建脚本（`run-companion.sh` / `package-macos.sh`）在编译前都会调用 [scripts/macos-preflight.sh](../../scripts/macos-preflight.sh)：校验 macOS 平台、Rust 版本（pin `1.97`）、Xcode/CLT 的 macOS SDK、`libclang.dylib` 以及 `CoreAudio` 头文件可用性，再校验签名身份。缺前置时直接给出可执行的修复命令，而不是抛出 `coreaudio-sys` 的 bindgen panic（exit 101）。新增构建前置检查请统一改这个文件，不要在脚本里重复实现。
- 涉及权限、ASR 接口或按键编排改动时，同步更新 [docs/macos-permissions.md](../../docs/macos-permissions.md)、[docs/asr-providers.md](../../docs/asr-providers.md) 或 [docs/button-mapping.md](../../docs/button-mapping.md)。
