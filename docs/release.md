# StadiaWave 发版操作速查手册

> 固件与桌面客户端通过 **Git Tag 前缀** 彻底隔离，互不干扰。推荐使用 [scripts/release.sh](file:///Users/dio/workspace/stadia_wave/scripts/release.sh) 一键同步源码/配置文件中的版本号、提交并推送 Tag，这样客户端三处显示的版本号（侧边栏、关于页、macOS 原生关于弹窗）都会保持严格一致。

---

## 0. 一键发版命令（推荐）

> 发布 macOS 正式版 App 前，请先按 **3.2 节** 设置 `APPLE_SIGNING_IDENTITY` 与公证环境变量（未设置时仅做本地 ad-hoc 打包，不生成公证 DMG）。

```sh
# 发布桌面客户端（自动更新 Cargo.toml / Cargo.lock / nsh.json / Info.plist，提交后打 app-v* Tag 并推送）
./scripts/release.sh app v0.1.1 "- 新增应用自动升级与签名校验"

# 发布 ESP32-S3 固件（同步默认版本号，提交后打 firmware-v* Tag 并推送）
./scripts/release.sh firmware v0.1.2 "- 修复 USB PHY 释放，支持软件进下载模式"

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
| **Wave Companion 桌面端** | `app-vX.Y.Z` | 本地 `nsh package --target macos`（几秒）+ 先建 Draft Release 上传 macOS `.tar.gz` | [app-release.yml](file:///Users/dio/workspace/stadia_wave/.github/workflows/app-release.yml)：仅在 `windows-latest` 构建 `.zip` 与 NSIS `*-setup.exe`，合并 macOS 包签名 `latest.json` 后正式发布 |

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

### 3.1 一次性前置准备（只需做一次）

确保 GitHub 仓库 **Settings → Secrets and variables → Actions** 已配置：
- **Name**：`NSH_UPDATE_SECRET`
- **Value**：本机 `~/.config/stadiawave/update.secret` 的完整内容（私钥绝不提交到 Git）。

*(若本机还未生成过密钥对，可用 `nsh keygen ~/.config/stadiawave/update` 生成，对应公钥保存在 [apps/companion/nsh.json](file:///Users/dio/workspace/stadia_wave/apps/companion/nsh.json)。)*

### 3.2 macOS 签名与公证环境变量（可选，推荐正式发版设置）

若本地设置了签名与公证环境变量，`./scripts/release.sh app` 会自动对 `.app` 与生成的 `.dmg` 完成签名、Apple 公证与 `stapler staple` 装订，并将 `.dmg` 与 `.tar.gz` 一起上传：

```sh
export APPLE_SIGNING_IDENTITY="Developer ID Application: Your Name (TEAMID)"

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

### 3.3 命令行打 Tag 发版

```sh
git tag -a app-v0.1.1 -m "Wave Companion v0.1.1" -m "- 新增 xxx\n- 修复 yyy"
git push origin app-v0.1.1
```

若习惯用 Markdown 文件写说明：

```sh
git tag -a app-v0.1.1 -F release-notes.md
git push origin app-v0.1.1
```

> **提示**：`app-release.yml` 会自动读取 Tag 的 `-m` / `-F` 内容写入 GitHub Release 说明以及 `latest.json` 的更新日志中，用户端弹窗可直接看到。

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
