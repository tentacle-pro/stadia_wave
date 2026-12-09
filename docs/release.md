# StadiaWave 发版操作速查手册

> 固件与桌面客户端通过 **Git Tag 前缀** 彻底隔离，互不干扰。推荐使用 [scripts/release.sh](file:///Users/dio/workspace/stadia_wave/scripts/release.sh) 一键同步源码/配置文件中的版本号、提交并推送 Tag，这样客户端三处显示的版本号（侧边栏、关于页、macOS 原生关于弹窗）都会保持严格一致。

---

## 0. 一键发版命令（推荐）

> 发布桌面正式版 App 前，请确保已按 **3.1 节** 配置好公证环境变量、`~/.config/stadiawave/update.secret` 与本机 Windows 交叉编译工具链（未设置公证环境变量时仅做本地签名，跳过 Apple 公证）。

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
| **Wave Companion 桌面端** | `app-vX.Y.Z` | 本地全量完成：**macOS**（签名 + 公证 + `.dmg` + `.tar.gz`）+ **Windows 交叉编译**（`cargo-xwin` + `makensis` 产出 `.zip` 与 `*-setup.exe`）+ 签名 `latest.json` + `gh release create` 直接正式发布 | [app-release.yml](file:///Users/dio/workspace/stadia_wave/.github/workflows/app-release.yml)：**已取消 Tag 自动触发**，仅保留 `workflow_dispatch` 手动兜底（例如需要 `windows-latest` 原生环境把图标嵌入 `.exe` PE 资源段时使用） |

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
2. **macOS Windows 交叉编译工具链**（已在当前 Mac 配齐）：
   - `rustup target add x86_64-pc-windows-msvc`
   - `cargo install --locked cargo-xwin`（缓存 Windows SDK `10.0.22621`：`XWIN_SDK_VERSION=10.0.22621`）
   - Homebrew 安装：`brew install llvm lld@22 makensis`（脚本会自动把 `/opt/homebrew/opt/llvm/bin` 与 `/opt/homebrew/opt/lld@22/bin` 注入 `PATH`）
   - 注：macOS 交叉打包的 `StadiaWave Companion.exe` 在 Windows 资源管理器里显示默认图标（应用窗口、托盘与 NSIS `-setup.exe` 安装包图标均正常）。
3. **macOS 签名与公证环境变量**：
   - `APPLE_SIGNING_IDENTITY` 可不手动设，脚本会自动从钥匙串查找 `Developer ID Application: ...`；
   - 公证凭据按以下任一方式配置（未设置时跳过公证）：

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

```sh
# 1. 可选：先本地试跑打包（不 commit / 不打 tag / 不推远程 / 不发 Release）
./scripts/release.sh --dry-run app v0.1.6

# 2. 一键全量发布（macOS .dmg/.tar.gz + Windows .zip/-setup.exe + latest.json/.sig -> 直接发布 Release）
./scripts/release.sh app v0.1.6 "- feat: xxx"
# 或从文件读取更新日志：
./scripts/release.sh app v0.1.6 -F release-notes.md
```

---

### 3.2 方法二：云端 Windows 手动兜底（按需使用）

当需要 **原生 Windows 环境构建产物**（例如希望把 `.ico` 正式嵌入 `StadiaWave Companion.exe` 的 PE 资源段，或手头没有 Mac Windows 交叉环境）时，使用 [app-release.yml](file:///Users/dio/workspace/stadia_wave/.github/workflows/app-release.yml)（**Companion Windows Fallback Build**）：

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
