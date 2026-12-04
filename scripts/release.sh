#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage:
  ./scripts/release.sh [--dry-run] app v<X.Y.Z> [changelog | -F notes.md]
  ./scripts/release.sh [--dry-run] firmware v<X.Y.Z> [changelog | -F notes.md]

Options:
  --dry-run   Bump version files and build/package locally without git commit, tag, push, or GitHub Release.

Examples:
  ./scripts/release.sh app v0.1.5 "- feat: auto update"
  ./scripts/release.sh app v0.1.5 -F release-notes.md
  ./scripts/release.sh --dry-run app v0.1.5
  ./scripts/release.sh firmware v0.1.2 "- fix: USB PHY release on bootloader"
EOF
  exit 1
}

DRY_RUN=0
POSITIONAL=()
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    -h|--help)
      usage
      ;;
    *)
      POSITIONAL+=("$1")
      shift
      ;;
  esac
done

[ "${#POSITIONAL[@]}" -ge 2 ] || usage
set -- "${POSITIONAL[@]}"

KIND="$1"
VERSION="${2#v}"
shift 2

if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "Error: invalid semver '$VERSION' (expected X.Y.Z)" >&2
  exit 1
fi

case "$KIND" in
  app)
    TAG="app-v${VERSION}"
    ;;
  firmware)
    TAG="firmware-v${VERSION}"
    ;;
  *)
    echo "Error: target must be 'app' or 'firmware'" >&2
    usage
    ;;
esac

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

if [ "$DRY_RUN" -eq 0 ]; then
  if [ -n "$(git status --porcelain)" ]; then
    echo "Error: git working tree is not clean. Please commit or stash changes first." >&2
    exit 1
  fi

  if git rev-parse -q --verify "refs/tags/${TAG}" >/dev/null; then
    echo "Error: tag '${TAG}' already exists." >&2
    exit 1
  fi

  if ! command -v gh >/dev/null 2>&1 || ! gh auth status >/dev/null 2>&1; then
    echo "Error: 'gh' CLI must be installed and authenticated (run 'gh auth login')." >&2
    exit 1
  fi
fi

NOTES_FILE="$(mktemp)"
trap 'rm -f "$NOTES_FILE"' EXIT

TAG_ARGS=()
if [ $# -ge 2 ] && [ "$1" = "-F" ]; then
  [ -r "$2" ] || { echo "Error: cannot read notes file '$2'" >&2; exit 1; }
  cp "$2" "$NOTES_FILE"
  TAG_ARGS=(-a "$TAG" -F "$NOTES_FILE")
elif [ $# -ge 1 ]; then
  NOTES="$*"
  printf '%s\n' "$NOTES" > "$NOTES_FILE"
  TAG_ARGS=(-a "$TAG" -m "${KIND} v${VERSION}" -m "$NOTES")
else
  printf '%s v%s\n' "$KIND" "$VERSION" > "$NOTES_FILE"
  TAG_ARGS=(-a "$TAG" -m "${KIND} v${VERSION}")
fi

if [ "$KIND" = "app" ]; then
  python3 - "$VERSION" <<'PY'
import json, pathlib, re, sys

ver = sys.argv[1]

# 1. Root Cargo.toml [workspace.package] version
cargo_path = pathlib.Path("Cargo.toml")
cargo_text = cargo_path.read_text(encoding="utf-8")
new_cargo, n = re.subn(
    r'(\[workspace\.package\]\s*\nversion\s*=\s*")([^"]+)(")',
    rf'\g<1>{ver}\g<3>',
    cargo_text,
    count=1,
)
if n != 1:
    raise SystemExit("Failed to update [workspace.package] version in Cargo.toml")
cargo_path.write_text(new_cargo, encoding="utf-8")

# 2. apps/companion/nsh.json version + build++
nsh_path = pathlib.Path("apps/companion/nsh.json")
nsh_data = json.loads(nsh_path.read_text(encoding="utf-8"))
nsh_data["version"] = ver
new_build = int(nsh_data.get("build", 0)) + 1
nsh_data["build"] = new_build
nsh_path.write_text(json.dumps(nsh_data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

# 3. scripts/companion-Info.plist CFBundleShortVersionString + CFBundleVersion
plist_path = pathlib.Path("scripts/companion-Info.plist")
plist_text = plist_path.read_text(encoding="utf-8")
plist_text = re.sub(
    r'(<key>CFBundleShortVersionString</key><string>)([^<]+)(</string>)',
    rf'\g<1>{ver}\g<3>',
    plist_text,
    count=1,
)
plist_text = re.sub(
    r'(<key>CFBundleVersion</key><string>)([^<]+)(</string>)',
    rf'\g<1>{new_build}\g<3>',
    plist_text,
    count=1,
)
plist_path.write_text(plist_text, encoding="utf-8")
print(f"Updated app version to {ver} (build {new_build})")
PY

  cargo check -p wave-companion

  case "$(uname -s)" in
    Darwin) NSH_TARGET="macos" ;;
    Linux)  NSH_TARGET="linux" ;;
    MINGW*|MSYS*|CYGWIN*) NSH_TARGET="windows" ;;
    *) echo "Error: unsupported OS '$(uname -s)' for nsh package" >&2; exit 1 ;;
  esac

  if ! command -v nsh >/dev/null 2>&1; then
    echo "Error: 'nsh' CLI is required to package Wave Companion." >&2
    exit 1
  fi

  SIGN_ARGS=()
  if [ "$NSH_TARGET" = "macos" ] && [ -n "${APPLE_SIGNING_IDENTITY:-}" ]; then
    SIGN_ARGS=(--sign "$APPLE_SIGNING_IDENTITY")
  fi

  APP_NAME=$(python3 -c 'import json; print(json.load(open("apps/companion/nsh.json", encoding="utf-8"))["name"])')
  APP_SLUG="${APP_NAME// /-}"

  (
    cd apps/companion
    rm -rf .nsh/out/*.app
    if [ "$NSH_TARGET" = "macos" ]; then
      CARGO_PROFILE_RELEASE_STRIP=none nsh package --target "$NSH_TARGET" --app-version "$VERSION" "${SIGN_ARGS[@]}"
    else
      nsh package --target "$NSH_TARGET" --app-version "$VERSION" "${SIGN_ARGS[@]}"
    fi
  )

  MAC_ARCHIVE=""
  DMG_PATH=""
  if [ "$NSH_TARGET" = "macos" ]; then
    APP_BUNDLE="apps/companion/.nsh/out/${APP_NAME}.app"
    MAC_ARCHIVE=$(find apps/companion/.nsh/out -maxdepth 1 -name "*-${VERSION}-macos-*.tar.gz" | head -n 1)
    if [ -z "$MAC_ARCHIVE" ] || [ ! -d "$APP_BUNDLE" ]; then
      echo "Error: expected ${APP_BUNDLE} and *-${VERSION}-macos-*.tar.gz in apps/companion/.nsh/out/" >&2
      exit 1
    fi

    if [ -n "${APPLE_SIGNING_IDENTITY:-}" ]; then
      echo "Verifying signed macOS bundle: $APP_BUNDLE"
      codesign --verify --deep --strict --verbose=2 "$APP_BUNDLE"

      NOTARY_ARGS=()
      if [ -n "${APPLE_NOTARY_PROFILE:-}" ]; then
        NOTARY_ARGS=(--keychain-profile "$APPLE_NOTARY_PROFILE")
      elif [ -n "${APPLE_API_KEY:-}" ] && [ -n "${APPLE_API_KEY_PATH:-}" ] && [ -n "${APPLE_API_ISSUER:-}" ]; then
        NOTARY_ARGS=(--key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER")
      elif [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_PASSWORD:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ]; then
        NOTARY_ARGS=(--apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID")
      fi

      notarize_and_check() {
        local target_path="$1"
        local out_json
        out_json="$(mktemp /tmp/notary-XXXXXX.json)"
        xcrun notarytool submit "$target_path" "${NOTARY_ARGS[@]}" --wait --output-format json > "$out_json"
        local status sub_id
        status=$(plutil -extract status raw -o - "$out_json" 2>/dev/null || echo "Unknown")
        sub_id=$(plutil -extract id raw -o - "$out_json" 2>/dev/null || echo "")
        rm -f "$out_json"
        if [ "$status" != "Accepted" ]; then
          echo "Error: Notarization failed (status=$status, id=$sub_id)" >&2
          if [ -n "$sub_id" ]; then
            xcrun notarytool log "$sub_id" "${NOTARY_ARGS[@]}" || true
          fi
          exit 1
        fi
      }

      if [ "${#NOTARY_ARGS[@]}" -gt 0 ]; then
        echo "Notarizing & stapling ${APP_NAME}.app..."
        APP_ZIP="$(mktemp -u /tmp/stadiawave-app-XXXXXX).zip"
        ditto -c -k --keepParent "$APP_BUNDLE" "$APP_ZIP"
        notarize_and_check "$APP_ZIP"
        rm -f "$APP_ZIP"
        xcrun stapler staple "$APP_BUNDLE"
        xcrun stapler validate "$APP_BUNDLE"

        # Repack .tar.gz with the stapled .app so in-app auto-update also receives a notarized bundle
        rm -f "$MAC_ARCHIVE"
        tar -czf "$MAC_ARCHIVE" -C "apps/companion/.nsh/out" "${APP_NAME}.app"
      else
        echo "Note: notarization env vars not set; skipping notarization."
      fi

      case "$(uname -m)" in
        arm64) DMG_ARCH="arm64" ;;
        x86_64) DMG_ARCH="x86_64" ;;
        *) DMG_ARCH="$(uname -m)" ;;
      esac
      DMG_PATH="apps/companion/.nsh/out/${APP_SLUG}-${VERSION}-macos-${DMG_ARCH}.dmg"
      rm -f "$DMG_PATH"

      if command -v create-dmg >/dev/null 2>&1; then
        create-dmg \
          --volname "${APP_NAME} Installer" \
          --volicon "apps/companion/assets/StadiaWave.icns" \
          --window-pos 200 120 \
          --window-size 800 400 \
          --icon-size 100 \
          --icon "${APP_NAME}.app" 200 190 \
          --hide-extension "${APP_NAME}.app" \
          --app-drop-link 600 185 \
          --overwrite \
          "$DMG_PATH" \
          "$APP_BUNDLE"
      else
        hdiutil create -volname "${APP_NAME}" -srcfolder "$APP_BUNDLE" -ov -format UDZO "$DMG_PATH"
      fi

      echo "Signing DMG: $DMG_PATH"
      codesign --force --verify --verbose --options runtime --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$DMG_PATH"

      if [ "${#NOTARY_ARGS[@]}" -gt 0 ]; then
        echo "Notarizing & stapling DMG: $DMG_PATH"
        notarize_and_check "$DMG_PATH"
        xcrun stapler staple "$DMG_PATH"
        xcrun stapler validate "$DMG_PATH"
      fi
    fi
  fi

  if [ "$DRY_RUN" -eq 1 ]; then
    echo "[dry-run] Local package generated under apps/companion/.nsh/out/"
    [ -n "$DMG_PATH" ] && echo "[dry-run] DMG: $DMG_PATH"
    echo "[dry-run] Skipped git commit, git tag ($TAG), and git push."
    exit 0
  fi

  if [ -z "$MAC_ARCHIVE" ]; then
    MAC_ARCHIVE=$(find apps/companion/.nsh/out -maxdepth 1 -name "*-${VERSION}-macos-*.tar.gz" | head -n 1)
  fi
  if [ -z "$MAC_ARCHIVE" ]; then
    echo "Error: expected macOS archive *-${VERSION}-macos-*.tar.gz in apps/companion/.nsh/out/" >&2
    exit 1
  fi

  RELEASE_FILES=("$MAC_ARCHIVE")
  if [ -n "$DMG_PATH" ] && [ -f "$DMG_PATH" ]; then
    RELEASE_FILES+=("$DMG_PATH")
  fi

  git add Cargo.toml Cargo.lock apps/companion/nsh.json scripts/companion-Info.plist
  git commit -m "chore(release): wave companion v${VERSION}"
  git tag "${TAG_ARGS[@]}"
  git push origin HEAD

  echo "Creating draft release ${TAG} and uploading ${RELEASE_FILES[*]}..."
  gh release create "$TAG" "${RELEASE_FILES[@]}" \
    --draft \
    --target "$(git rev-parse HEAD)" \
    --title "Wave Companion ${TAG}" \
    --notes-file "$NOTES_FILE"

  git push origin "$TAG"
  echo "Done! Draft release created with macOS artifacts and ${TAG} pushed; GitHub Actions will build Windows, sign latest.json, and publish."
else
  python3 - "$VERSION" <<'PY'
import pathlib, re, sys

ver = sys.argv[1]
cmake_path = pathlib.Path("esp32s3/stage-1_firmware/CMakeLists.txt")
cmake_text = cmake_path.read_text(encoding="utf-8")
new_cmake, n = re.subn(
    r'(set\(PROJECT_VER\s+")([^"]+)("\)\s*\nendif\(\))',
    rf'\g<1>{ver}\g<3>',
    cmake_text,
    count=1,
)
if n != 1:
    raise SystemExit("Failed to update default PROJECT_VER in CMakeLists.txt")
cmake_path.write_text(new_cmake, encoding="utf-8")
print(f"Updated firmware default PROJECT_VER to {ver}")
PY

  (
    cd esp32s3/stage-1_firmware
    if [ -f ../prepare_runtime.sh ]; then
      # shellcheck disable=SC1091
      source ../prepare_runtime.sh >/dev/null
    fi
    WAVE_FIRMWARE_VERSION="$VERSION" idf.py build
  )

  STAGE_DIR="$(mktemp -d)"
  trap 'rm -rf "$NOTES_FILE" "$STAGE_DIR"' EXIT
  cp esp32s3/stage-1_firmware/build/bootloader/bootloader.bin "$STAGE_DIR/bootloader.bin"
  cp esp32s3/stage-1_firmware/build/partition_table/partition-table.bin "$STAGE_DIR/partition-table.bin"
  cp esp32s3/stage-1_firmware/build/stadia_wireless_adapter.bin "$STAGE_DIR/stadia_wireless_adapter.bin"

  python3 - "$VERSION" "$TAG" "$STAGE_DIR" <<'PY'
import hashlib, json, pathlib, sys

ver, tag, stage = sys.argv[1], sys.argv[2], pathlib.Path(sys.argv[3])
parts_spec = [
    ("bootloader.bin", "0x0"),
    ("partition-table.bin", "0x8000"),
    ("stadia_wireless_adapter.bin", "0x10000"),
]
parts = []
for name, offset in parts_spec:
    data = (stage / name).read_bytes()
    parts.append({
        "path": name,
        "offset": offset,
        "size": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
    })

manifest = {
    "version": ver,
    "tag": tag,
    "chip": "esp32s3",
    "preserve_nvs": True,
    "flash": {"mode": "dio", "size": "16MB", "freq": "80m"},
    "parts": parts,
}
(stage / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
PY

  if [ "$DRY_RUN" -eq 1 ]; then
    echo "[dry-run] Firmware built under esp32s3/stage-1_firmware/build/ and manifest verified."
    echo "[dry-run] Skipped git commit, git tag ($TAG), and git push."
    exit 0
  fi

  if [ -n "$(git status --porcelain esp32s3/stage-1_firmware/CMakeLists.txt)" ]; then
    git add esp32s3/stage-1_firmware/CMakeLists.txt
    git commit -m "chore(release): firmware v${VERSION}"
  fi

  git tag "${TAG_ARGS[@]}"
  git push origin HEAD

  echo "Publishing firmware release ${TAG}..."
  gh release create "$TAG" \
    "$STAGE_DIR/bootloader.bin" \
    "$STAGE_DIR/partition-table.bin" \
    "$STAGE_DIR/stadia_wireless_adapter.bin" \
    "$STAGE_DIR/manifest.json" \
    --target "$(git rev-parse HEAD)" \
    --title "Firmware v${VERSION}" \
    --notes-file "$NOTES_FILE"

  git push origin "$TAG"
  echo "Done! Firmware ${TAG} published; GitHub Actions is deploying the Web Flasher page."
fi
