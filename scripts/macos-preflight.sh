# Shared build-environment preflight for the macOS StadiaWave scripts.
#
# Sourced by run-companion.sh and package-macos.sh *after* `die` is defined and
# *after* cd-ing into the repository root (the toolchain pin in
# rust-toolchain.toml is directory based). It turns the most common
# fresh-machine failures into actionable messages: without the Xcode SDK or
# libclang, `coreaudio-sys`'s bindgen build script panics with the opaque
# "failed to run custom build command for `coreaudio-sys`" / exit status 101.
#
# Callers: `wave_preflight_build_env`.

wave_required_rust=1.97

wave_preflight_build_env() {
    [ "$(uname -s)" = Darwin ] ||
        die 'This script requires macOS: it uses codesign/open and bundles a .app.
On other platforms run `cargo run -p wave-companion --release` instead.'

    command -v cargo >/dev/null 2>&1 ||
        die 'cargo not found. Install Rust via rustup (https://rustup.rs), reopen the terminal, then re-run.'

    rustc_version=$(rustc --version 2>/dev/null | awk '{ print $2 }') || rustc_version=
    [ -n "$rustc_version" ] ||
        die 'rustc not found. Install Rust via rustup (https://rustup.rs), reopen the terminal, then re-run.'

    if ! awk -v have="$rustc_version" -v need="$wave_required_rust" 'BEGIN {
        split(have, h, "."); split(need, n, ".");
        exit !(h[1] + 0 > n[1] + 0 ||
               (h[1] + 0 == n[1] + 0 && h[2] + 0 >= n[2] + 0))
    }'; then
        die "Rust $rustc_version is too old: this workspace pins Rust $wave_required_rust (rust-toolchain.toml).
Run 'rustup update' and re-run."
    fi

    command -v xcrun >/dev/null 2>&1 ||
        die 'xcrun not found. Install the Xcode Command Line Tools with `xcode-select --install`, then re-run.'

    sdk=$(xcrun --sdk macosx --show-sdk-path 2>/dev/null) || sdk=
    [ -n "$sdk" ] && [ -d "$sdk" ] ||
        die 'No macOS SDK found. Install Xcode from the App Store (or run `xcode-select --install`),
accept the licence with `sudo xcodebuild -license accept`, then re-run.'

    clang_bin=$(xcrun --find clang 2>/dev/null) || clang_bin=
    [ -n "$clang_bin" ] ||
        die "clang is missing for the macOS SDK at $sdk. Repair the toolchain with `xcode-select --install`."

    libclang="$(dirname -- "$clang_bin")/../lib/libclang.dylib"
    [ -f "$libclang" ] ||
        die "libclang.dylib not found next to $clang_bin.
bindgen (used by coreaudio-sys through cpal) needs it: install full Xcode or the Command Line Tools."

    printf '#include <CoreAudio/CoreAudio.h>\n' |
        xcrun --sdk macosx clang -isysroot "$sdk" -fsyntax-only -x c - >/dev/null 2>&1 ||
        die "The macOS SDK at $sdk cannot compile CoreAudio headers, which cpal/coreaudio-sys require.
Reinstall the Command Line Tools (`xcode-select --install`) or Xcode, then re-run."
}
