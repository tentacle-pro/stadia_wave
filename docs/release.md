# Stadia Wave 发版操作速查手册

> 固件与桌面客户端通过 **Git Tag 前缀** 彻底隔离，互不干扰。推荐使用 [scripts/release.sh](file:///Users/dio/workspace/stadia_wave/scripts/release.sh) 一键同步源码/配置文件中的版本号、提交并推送 Tag，这样客户端三处显示的版本号（侧边栏、关于页、macOS 原生关于弹窗）都会保持严格一致。

---

## 0. 一键发版命令（推荐）

> 发布桌面正式版 App 前，请准备 macOS 签名、公证环境和 `~/.config/stadiawave/update.secret`。Windows 可按 **3.1 节**交叉构建，或按 **3.2 节**在 Parallels 中原生构建带图标的 EXE。

```sh
# 发布桌面客户端（自动更新 Cargo.toml / Cargo.lock / nsh.json / Info.plist，提交后打 app-v* Tag 并推送）
./scripts/release.sh app v0.1.1 "- 新增应用自动升级与签名校验"

# 发布 ESP32-S3 固件（同步默认版本号，提交后打 firmware-v* Tag 并推送）
cd esp32/stage-1_firmware
source ../prepare_runtime.sh
idf.py set-target esp32s3
../../scripts/release.sh firmware v0.1.2 "- 修复 USB PHY 释放，支持软件进下载模式"

# 也支持从 Markdown 文件读取更新说明
./scripts/release.sh app v0.1.1 -F release-notes.md

# 仅本地生产打包验证（不提交、不打 Tag、不推送）
./scripts/release.sh --dry-run app v0.1.1
./scripts/release.sh --dry-run firmware v0.1.2
```

---

## 1. Tag 命名与构建分工一览

| 目标 | Tag 格式 | 本地构建与上传 | GitHub Actions 职责 |
| :--- | :--- | :--- | :--- |
| **ESP32-S3 接收器固件** | `firmware-vX.Y.Z` | 本地 `idf.py build`（~12 秒）+ `gh release create` 上传 `.bin` 与 `manifest.json` | [firmware-release.yml](file:///Users/dio/workspace/stadia_wave/.github/workflows/firmware-release.yml)：从 Release 拉取 `.bin` 部署 [Web 刷机页](https://tentacle-pro.github.io/stadia_wave/)（~10 秒） |
| **Wave Companion 桌面端** | `app-vX.Y.Z` | **macOS**（签名、公证、`.dmg`、`.tar.gz`）和 **Windows**（`.zip`、`*-setup.exe`）均可本地生成。Windows 支持 macOS 交叉构建或 Parallels 原生构建，最终使用两端归档生成签名的 `latest.json` | [app-release.yml](../.github/workflows/app-release.yml) 保留手动兜底 |

---

## 2. 发布 ESP32-S3 固件（`firmware-v*`）

### 2.1 方式一：命令行直接写更新说明（推荐）

```sh
git tag -a firmware-v0.1.2 -m "Firmware v0.1.2" -m "- 修复 xxx\n- 优化 yyy"
git push origin firmware-v0.1.2
```

### 2.2 方式二：从 Markdown 文件读取更新说明

```sh
git tag -a firmware-v0.1.2 -F release-notes.md
git push origin firmware-v0.1.2
```

### 2.3 仅更新 Web 刷机页（不发新版本号）

1. 先把修改推送到 `main`：
   ```sh
   git push origin main
   ```
2. 打开 GitHub 仓库 **Actions → Firmware Release → Run workflow**，保持默认版本号直接点击运行即可（不会覆盖已有的 Release）。

### 2.4 本地编译指定版本号固件

```sh
cd esp32s3/stage-1_firmware
source ../prepare_runtime.sh
WAVE_FIRMWARE_VERSION=0.1.2 idf.py build
```

---

## 3. 发布 Companion 桌面端（`app-v*`）

### 3.1 方法一：本地一键全量发版（日常首选）

#### 前置环境（只需配置一次）

1. **自动更新签名私钥**：确保 `~/.config/stadiawave/update.secret` 存在（可通过 `NSH_UPDATE_KEY_PATH` 覆盖路径；对应公钥在 [apps/companion/nsh.json](file:///Users/dio/workspace/stadia_wave/apps/companion/nsh.json)）。
   - 若使用云端兜底工作流，GitHub 仓库 Secrets 中也需同步保存同名私钥 `NSH_UPDATE_SECRET`。
2. **Parallels Windows 原生打包环境**。Mac 需要 `prlctl`，默认使用 `Windows 11` 虚拟机和映射到同一仓库的 `Y:\stadia_wave`。Windows 需要 Parallels Tools、已登录的用户会话、Rust、Visual Studio Build Tools（C++ 和 Windows SDK）、NSH 0.9.0 和 NSIS。[Parallels 命令行参考](https://download.parallels.com/desktop/v20/docs/en_US/Parallels%20Desktop%20Command-Line%20Reference.pdf#page=20)
   - 默认构建 x64，需配备 x64 Rust 和 x64 NSH（含同一发行包的运行库）。脚本会在 Windows `PATH` 中寻找与 Rust 架构匹配的 NSH，再检查共享仓库中的本地工具目录。也可以在 Mac 上用 `STADIA_WINDOWS_NSH_BIN` 指定 Windows 中 x64 NSH 的 `bin` 路径。
   - 如需覆盖默认值，在 Mac 设置 `STADIA_WINDOWS_VM`（名称或 UUID）、`STADIA_WINDOWS_REPO`（Windows 仓库路径）或 `STADIA_WINDOWS_ARCH`（`x86_64` / `aarch64`）。发布给现有 x64 客户端时保留默认架构。
   - 运行 `./scripts/package-windows-parallels.sh --check` 检查共享目录、登录会话和工具链。脚本会尝试启动未运行的虚拟机。若 Windows 停在登录界面，登录后再试。
3. **macOS 签名与公证环境变量**：
   - 正式发布需要 Developer ID Application 证书。可设置 `APPLE_SIGNING_IDENTITY`，或让脚本从钥匙串查找。
   - 正式发布可按以下任一方式配置公证凭据。`--dry-run` 始终跳过 `.app` 和 DMG 的公证与 stapling。

```sh
# 可选：显式指定证书名
# export APPLE_SIGNING_IDENTITY="Developer ID Application: Your Name (TEAMID)"

# 公证凭据三选一：
# 1) Keychain profile（推荐）：
export APPLE_NOTARY_PROFILE="your-notary-profile"
# 2) Apple ID + App 专用密码：
# export APPLE_ID="you@example.com"
# export APPLE_PASSWORD="xxxx-xxxx-xxxx-xxxx"
# export APPLE_TEAM_ID="TEAMID"
# 3) App Store Connect API Key：
# export APPLE_API_KEY="..."
# export APPLE_API_ISSUER="..."
# export APPLE_API_KEY_PATH="/path/to/AuthKey.p8"
```

#### 执行发版

如果要指定某套 NSH，可在 Mac 当前终端设置以下变量，路径替换成 Windows 中实际的解压位置。

```sh
export STADIA_WINDOWS_NSH_BIN='C:\Tools\nsh-x64\bin'
./scripts/package-windows-parallels.sh --check
```

```sh
./scripts/release.sh app v0.2.4 "- 分离Windows快捷键"
# 或从文件读取更新日志
./scripts/release.sh app v0.2.4 -F release-notes.md
```

从干净的 Git 工作区运行，确保 `gh` 已登录且 `app-v0.2.4` 尚未创建。脚本先检查 Windows 环境，然后统一更新版本，构建 macOS `.app`、`.dmg` 和更新包，再通过 `prlctl` 原生生成同版本的 Windows 更新 ZIP 与 NSIS 安装包。它用本次运行的两个归档签署 `latest.json`，之后提交版本、创建并推送 Tag，再上传 GitHub Release。Windows 打包失败会中止发布。

加 `--dry-run` 可在本地试跑双平台打包。试跑会写入本地版本文件和构建产物，执行已配置的本地签名，并跳过 Apple 公证、Git 提交、Tag、推送和 GitHub Release。正式发布前须恢复试跑改动的版本文件，或在独立的共享检出中试跑。若只想从 Mac 构建当前版本的 Windows 安装包，可单独运行 `./scripts/package-windows-parallels.sh`，产物目录会打印到标准输出。

---

### 3.2 方法二：手动分开打包

macOS 只生成签名的 Mac 发布产物。Windows 在虚拟机里原生构建，将品牌图标写入应用 EXE，然后生成 NSIS 安装包。

Windows 使用带透明圆角的 `apps/companion/assets/icon-windows.png`。NSH 从它生成应用 EXE 的图标资源和快捷方式所用的 `nsh/icon.ico`。NSIS 安装器使用同一图案的 `apps/companion/assets/icon.ico`。修改 Windows 图标时同步更新这两个源文件。

1. **在 macOS 准备版本和安装包。** 尚未构建时，从仓库根目录运行：

   ```sh
   ./scripts/release.sh --dry-run --macos-only app vX.Y.Z -F release-notes.md
   ```

   将 `X.Y.Z` 换成实际版本号。产物在 `apps/companion/.nsh/out/`，包括应用更新用的 `.tar.gz`，以及配置了 Apple 签名时的 `.dmg`。这一步会同步源码版本号，供 Windows 构建读取。脚本会关闭 NSH 0.9 的 macOS `runner` 配置中的符号剥离，保留 Rust 过程宏所需的元数据。

2. **在 Parallels 里打包 Windows 版。** 配好 Rust、Visual Studio Build Tools（C++ 和 Windows SDK）、与项目匹配的 NSH CLI 0.9.0，以及 NSIS。在 Windows 资源管理器中打开同一份共享仓库并双击 `scripts\package-windows.cmd`，或在仓库根目录的终端运行：

   ```bat
   scripts\package-windows.cmd
   ```

   脚本读取共享目录的当前源码和 `nsh.json` 版本，在 Windows 本地磁盘构建并复用 Cargo 缓存。打包会复制 `services/attest-server` 的 Cargo 清单和源码，供 Cargo 解析工作区，构建目标为 Companion。脚本检查应用 EXE 的嵌入图标，核对更新 ZIP 中的 EXE，然后将两者写回共享目录并打印路径，再生成 NSIS 安装包。若安装包生成失败，已验证的 EXE 和更新 ZIP 仍保存在打印的目录。Windows 手动构建使用带版本和时间戳的目录，Mac 发起的构建使用独立的 `windows-native/parallels-*` 目录，避免拿到旧产物。

   Windows ARM 虚拟机也可以构建 `windows-x86_64` 包。脚本按 Rust 目标架构选用 Windows `PATH` 中第一个匹配的 `nsh.exe`。若找不到，它会读取项目要求的 NSH 版本，并尝试 `apps/companion/.nsh/tools/nsh-<版本>-windows-<架构>/bin/nsh.exe`，例如 `nsh-0.9.0-windows-x86_64/bin/nsh.exe`。也可以在 Windows 当前终端设置 `STADIA_WINDOWS_NSH_BIN` 来明确指定 `bin` 目录。构建 ARM64 应用时使用 ARM64 NSH 和 ARM64 Rust 工具链，产物后缀为 `windows-aarch64`。脚本在写回共享目录前检查应用 EXE、随包提供的 DirectX 编译器和更新 ZIP 的架构是否一致。

3. **在 macOS 汇总并上传。** 使用同版本的 macOS `.tar.gz` 和 Windows `.zip` 生成一份新的签名更新清单，然后把 macOS `.dmg` / `.tar.gz`、Windows `-setup.exe` / `.zip`、`latest.json` 和 `latest.json.sig` 一起上传到对应的 `app-vX.Y.Z` Release。若此前单独生成过 macOS 清单，在汇总时以新的双平台清单为准。示例：

   ```sh
   nsh update-manifest "$MAC_ARCHIVE" "$WIN_ARCHIVE" --entry apps/companion \
     --key "${NSH_UPDATE_KEY_PATH:-$HOME/.config/stadiawave/update.secret}" \
     --notes release-notes.md \
     --base-url "https://github.com/tentacle-pro/stadia_wave/releases/download/app-vX.Y.Z/" \
     -o apps/companion/.nsh/out
   ```

   `MAC_ARCHIVE` 和 `WIN_ARCHIVE` 分别指向本次打包生成的 `.tar.gz` 和 `.zip`。更新清单以实际要上传的归档为输入。

---

### 3.3 方法三：云端 Windows 手动兜底（按需使用）

当本地 Windows 环境不可用时，使用 [app-release.yml](../.github/workflows/app-release.yml)（**Companion Windows Fallback Build**）。

1. 确保目标版本代码与 Tag（如 `app-v0.1.6`）已推送到 GitHub；
2. 打开 GitHub 仓库 **Actions → Companion Windows Fallback Build → Run workflow**；
3. 填写参数：
   - **`tag`**（必填）：输入目标 Tag，例如 `app-v0.1.6`（工作流会 checkout 该 Tag 并提取版本号 `0.1.6`）；
   - **`upload_to_release`**（默认 `false`）：
     - `false`：仅在当前 Run 页面生成 Windows Artifact（`.zip` 与 `-setup.exe`）供下载验证；
     - `true`：自动从该 Release 拉取已有的 macOS `.tar.gz`，用云端原生编出的 Windows `.zip` 与 `-setup.exe` 覆盖上传，并重新签名刷新 `latest.json` / `latest.json.sig`。

---

## 4. 常见应急命令

- **查看本地最近的 Tag**：
  ```sh
  git tag -l --sort=-creatordate | head -n 10
  ```
- **Tag 打错了还没推，删掉重来**：
  ```sh
  git tag -d firmware-v0.1.2
  ```
- **Tag 已经推到 GitHub，想删掉重发**：
  ```sh
  git tag -d firmware-v0.1.2
  git push --delete origin firmware-v0.1.2
  ```
- **重推同一个 Tag 到最新 commit（慎用，仅未正式扩散前）**：
  ```sh
  git tag -f firmware-v0.1.2
  git push -f origin firmware-v0.1.2
  ```
