#!/usr/bin/env bash
set -euo pipefail

check_only=false
case "$#:${1:-}" in
  0:) ;;
  1:--check) check_only=true ;;
  *) echo "Usage: $0 [--check]" >&2; exit 1 ;;
esac

if [ "$(uname -s)" != Darwin ] || ! command -v prlctl >/dev/null; then
  echo 'Parallels Windows packaging requires prlctl on macOS.' >&2
  exit 1
fi

repo=$(cd "$(dirname "$0")/.." && pwd)
vm=${STADIA_WINDOWS_VM:-Windows 11}
guest_repo=${STADIA_WINDOWS_REPO:-'Y:\stadia_wave'}
arch=${STADIA_WINDOWS_ARCH:-x86_64}
case "$arch" in
  x86_64|aarch64) ;;
  *) echo "Unsupported Windows architecture: $arch" >&2; exit 1 ;;
esac

output="$repo/apps/companion/.nsh/out/windows-native"
mkdir -p "$output"
run_dir=$(mktemp -d "$output/parallels-XXXXXXXX")
cleanup() {
  rm -f "$run_dir/request.json"
  rmdir "$run_dir" 2>/dev/null || true
}
trap cleanup EXIT

guest_command=$(python3 - "$repo" "$run_dir" "$guest_repo" "$arch" "$check_only" <<'PY'
import base64, json, os, pathlib, sys

repo, run_dir, guest_repo, arch, check_only = sys.argv[1:]
config = json.loads((pathlib.Path(repo) / 'apps/companion/nsh.json').read_text())
run = pathlib.Path(run_dir)
(run / 'request.json').write_text(json.dumps({
    'version': config['version'], 'arch': arch, 'checkOnly': check_only == 'true',
    'nshBin': os.environ.get('STADIA_WINDOWS_NSH_BIN', ''),
}), encoding='utf-8')
script = (guest_repo.rstrip('\\/') + r'\scripts\package-windows.ps1').replace("'", "''")
# Encode the invocation so Parallels preserves spaces and apostrophes in the guest path.
command = ("$ProgressPreference='SilentlyContinue'; $ErrorActionPreference='Stop'; try { "
           f"& '{script}' -ParallelsRun '{run.name}'; exit $LASTEXITCODE"
           " } catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }")
print(base64.b64encode(command.encode('utf-16-le')).decode('ascii'))
PY
)

status=$(prlctl status "$vm")
if [[ "$status" != *' running' ]]; then
  prlctl start "$vm" >&2
fi

if ! prlctl exec "$vm" --current-user powershell.exe -NoProfile -NonInteractive \
  -ExecutionPolicy Bypass -EncodedCommand "$guest_command" >&2; then
  echo "Windows packaging failed. Check the error above, the Windows sign-in session in '$vm', and the shared repository '$guest_repo'." >&2
  exit 1
fi

if [ "$check_only" = false ]; then
  stem=$(python3 - "$run_dir/request.json" "$repo/apps/companion/nsh.json" <<'PY'
import json, pathlib, sys
request, app = (json.loads(pathlib.Path(path).read_text()) for path in sys.argv[1:])
print(f"{app['name'].replace(' ', '-')}-{request['version']}-windows-{request['arch']}")
PY
  )
  if [ ! -s "$run_dir/$stem.zip" ] || [ ! -s "$run_dir/$stem-setup.exe" ]; then
    echo "Windows did not return both artifacts in $run_dir." >&2
    exit 1
  fi
  printf '%s\n' "$run_dir"
fi
