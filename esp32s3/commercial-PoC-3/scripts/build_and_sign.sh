#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
KEYS_DIR="$ROOT_DIR/keys"
DIST_DIR="$ROOT_DIR/dist"
PLUGIN_DIR="$ROOT_DIR/plugin"

mkdir -p "$KEYS_DIR" "$DIST_DIR"

if [[ ! -f "$KEYS_DIR/builderclub-root.secret" ]]; then
  echo "[1/4] Generating BuilderClub offline root keypair..."
  nsh keygen "$KEYS_DIR/builderclub-root"
fi

if [[ ! -f "$KEYS_DIR/obs-release.secret" ]]; then
  echo "[2/4] Generating OBS Deck release keypair..."
  nsh keygen "$KEYS_DIR/obs-release"
fi

if [[ ! -f "$KEYS_DIR/obs-release.cert" ]]; then
  echo "[3/4] Certifying release key for io.builderclub.stadiawave.* ..."
  nsh certify \
    --root "$KEYS_DIR/builderclub-root.secret" \
    --key "$KEYS_DIR/obs-release.pub" \
    --apps "io.builderclub.stadiawave.*" \
    --days 365 \
    --out "$KEYS_DIR/obs-release.cert"
fi

echo "[4/4] Building & signing obs-deck-1.nshpkg ..."
nsh publish \
  --key "$KEYS_DIR/obs-release.secret" \
  --cert "$KEYS_DIR/obs-release.cert" \
  --id io.builderclub.stadiawave.obs-deck \
  --app-version 1.0.0 \
  --build 1 \
  -o "$DIST_DIR/obs-deck-1.nshpkg" \
  "$PLUGIN_DIR"

echo "[VERIFY] Checking signature against root public key..."
nsh verify --root "$KEYS_DIR/builderclub-root.pub" "$DIST_DIR/obs-deck-1.nshpkg"
