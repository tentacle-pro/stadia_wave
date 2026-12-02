#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage:
  ./scripts/release.sh app v<X.Y.Z> [changelog | -F notes.md]
  ./scripts/release.sh firmware v<X.Y.Z> [changelog | -F notes.md]

Examples:
  ./scripts/release.sh app v0.1.1 "- feat: auto update"
  ./scripts/release.sh app v0.1.1 -F release-notes.md
  ./scripts/release.sh firmware v0.1.2 "- fix: USB PHY release on bootloader"
EOF
  exit 1
}

[ $# -ge 2 ] || usage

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

if [ -n "$(git status --porcelain)" ]; then
  echo "Error: git working tree is not clean. Please commit or stash changes first." >&2
  exit 1
fi

if git rev-parse -q --verify "refs/tags/${TAG}" >/dev/null; then
  echo "Error: tag '${TAG}' already exists." >&2
  exit 1
fi

TAG_ARGS=()
if [ $# -ge 2 ] && [ "$1" = "-F" ]; then
  [ -r "$2" ] || { echo "Error: cannot read notes file '$2'" >&2; exit 1; }
  TAG_ARGS=(-a "$TAG" -F "$2")
elif [ $# -ge 1 ]; then
  NOTES="$*"
  TAG_ARGS=(-a "$TAG" -m "${KIND} v${VERSION}" -m "$NOTES")
else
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
  git add Cargo.toml Cargo.lock apps/companion/nsh.json scripts/companion-Info.plist
  git commit -m "chore(release): wave companion v${VERSION}"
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

  if [ -n "$(git status --porcelain esp32s3/stage-1_firmware/CMakeLists.txt)" ]; then
    git add esp32s3/stage-1_firmware/CMakeLists.txt
    git commit -m "chore(release): firmware v${VERSION}"
  fi
fi

git tag "${TAG_ARGS[@]}"
git push origin HEAD "$TAG"

echo "Done! Released ${TAG} and pushed to origin."
