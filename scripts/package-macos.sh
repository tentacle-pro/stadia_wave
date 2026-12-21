#!/bin/sh
set +x
set -eu

die() { printf '%s\n' "$*" >&2; exit 1; }

project_dir=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$project_dir"
. "$project_dir/scripts/macos-preflight.sh"
wave_preflight_build_env

identity=${WAVE_SIGN_IDENTITY:-${APPLE_SIGNING_IDENTITY:-}}
notarize=${WAVE_NOTARIZE:-0}
destination=${WAVE_PACKAGE_OUTPUT:-"$project_dir/target/macos"}

[ "$(uname -s)" = Darwin ] || die 'This script requires macOS.'
case "$notarize" in 0|1) ;; *) die 'WAVE_NOTARIZE must be 0 or 1.' ;; esac

[ -n "$identity" ] || die 'Set APPLE_SIGNING_IDENTITY (or WAVE_SIGN_IDENTITY) to a code-signing identity first.
Ad-hoc signatures change on every build, so macOS asks for permissions again each time.
Example: APPLE_SIGNING_IDENTITY="Apple Development: Your Name (TEAMID)" ./scripts/package-macos.sh'

security find-identity -v -p codesigning | awk -v identity="$identity" '
    /^[[:space:]]*[0-9]+\)/ {
        hash = $2
        name = $0
        sub(/^[^"]*"/, "", name)
        sub(/"$/, "", name)
        if (hash == identity || name == identity) found = 1
    }
    END { exit !found }
' || die "Signing identity not found in the Keychain: $identity"

if [ "$notarize" = 1 ]; then
    security find-identity -v -p codesigning | awk -v identity="$identity" '
        /"Developer ID Application: / {
            name = $0
            sub(/^[^"]*"/, "", name)
            sub(/"$/, "", name)
            if ($2 == identity || name == identity) found = 1
        }
        END { exit !found }
    ' || die 'The specified Developer ID Application identity was not found in the Keychain.'

    if [ -n "${APPLE_NOTARY_PROFILE:-}" ]; then
        set -- --keychain-profile "$APPLE_NOTARY_PROFILE"
    elif [ -n "${APPLE_API_KEY:-}${APPLE_API_KEY_PATH:-}${APPLE_API_ISSUER:-}" ]; then
        : "${APPLE_API_KEY:?Set the App Store Connect API key ID}"
        : "${APPLE_API_KEY_PATH:?Set the App Store Connect API private key path}"
        : "${APPLE_API_ISSUER:?Set the App Store Connect API issuer ID}"
        [ -r "$APPLE_API_KEY_PATH" ] || die 'The App Store Connect API private key is unreadable.'
        set -- --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER"
    else
        : "${APPLE_ID:?Set the Apple account or supply APPLE_NOTARY_PROFILE}"
        : "${APPLE_PASSWORD:?Set the app-specific password}"
        : "${APPLE_TEAM_ID:?Set the Apple Developer team ID}"
        set -- --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID"
    fi
fi

rust_target=$(rustc -vV | awk '/^host:/ { print $2 }')
case "$rust_target" in
    aarch64-apple-darwin|x86_64-apple-darwin) ;;
    *) die "Unsupported macOS build target: $rust_target" ;;
esac

sign() {
    if [ "$notarize" = 1 ]; then
        codesign --force --options runtime --timestamp --sign "$identity" "$@"
    else
        codesign --force --timestamp=none --sign "$identity" "$@"
    fi
}

target_dir="$project_dir/target"
env -u CARGO_BUILD_TARGET cargo build --release --locked --target-dir "$target_dir" -p wave-companion

mkdir -p "$destination"
stage=$(mktemp -d "$destination/.package.XXXXXXXX")
published_app="$destination/StadiaWave Companion.app"
cleanup() {
    if [ -e "$stage/previous.app" ] && [ ! -e "$published_app" ]; then
        mv "$stage/previous.app" "$published_app" || {
            printf 'Previous app retained at %s\n' "$stage/previous.app" >&2
            return
        }
    fi
    rm -rf "$stage"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
bundle="$stage/StadiaWave Companion.app"
contents="$bundle/Contents"
licenses="$contents/Resources/Licenses"
mkdir -p "$contents/MacOS" "$licenses"
install -m 755 "$target_dir/release/wave-companion" "$contents/MacOS/wave-companion"
cp apps/companion/assets/StadiaWave.icns "$contents/Resources/"
mkdir -p "$contents/Resources/assets"
for vid in apps/companion/assets/*.mp4; do
    if [ -f "$vid" ]; then
        cp "$vid" "$contents/Resources/assets/"
    fi
done
for req in unlock-step1-plug.mp4 unlock-step2-combo.mp4 ble-pair.mp4; do
    [ -f "$contents/Resources/assets/$req" ] || die "Missing apps/companion/assets/$req guide video."
done
cp scripts/companion-Info.plist "$contents/Info.plist"
cp LICENSE "$licenses/Stadia-Wave-LICENSE.txt"
rust_docs="$(rustc --print sysroot)/share/doc/rust"
[ -f "$rust_docs/COPYRIGHT-library.html" ] ||
    die 'Install the rust-docs component to include the Rust standard library notices.'
mkdir "$licenses/Rust-toolchain"
cp "$rust_docs/COPYRIGHT-library.html" "$licenses/Rust-toolchain/"
ditto "$rust_docs/licenses" "$licenses/Rust-toolchain/licenses"
cargo metadata --locked --format-version 1 --filter-platform "$rust_target" > "$stage/cargo-metadata.json"
version=$(python3 scripts/collect-macos-licenses.py "$licenses" < "$stage/cargo-metadata.json")
plutil -replace CFBundleShortVersionString -string "$version" "$contents/Info.plist"

sign "$bundle"
codesign --verify --deep --strict "$bundle"

archive="$stage/Wave-Companion-$version-$rust_target.zip"
ditto -c -k --keepParent "$bundle" "$archive"
if [ "$notarize" = 1 ]; then
    xcrun notarytool submit "$archive" "$@" --wait --output-format json > "$stage/notarization.json"
    result=$(plutil -extract status raw -o - "$stage/notarization.json")
    if [ "$result" != Accepted ]; then
        submission=$(plutil -extract id raw -o - "$stage/notarization.json")
        die "Notarization status: $result (submission $submission). Use notarytool log to inspect it."
    fi
    xcrun stapler staple "$bundle"
    xcrun stapler validate "$bundle"
    rm "$archive"
    ditto -c -k --keepParent "$bundle" "$archive"
fi

if [ -e "$published_app" ]; then
    mv "$published_app" "$stage/previous.app"
fi
mv "$bundle" "$published_app"
mv -f "$archive" "$destination/"
printf '%s\n' "$destination"
