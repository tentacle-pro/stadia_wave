param([ValidatePattern('^parallels-[a-zA-Z0-9.\-]+$')][string] $ParallelsRun)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Copy-Tree($Source, $Destination) {
    & robocopy.exe $Source $Destination /E /XD .nsh target /XF .DS_Store .env '.env.*' /NFL /NDL /NJH /NJS /NP /R:2 /W:1
    if ($LASTEXITCODE -ge 8) {
        throw "Could not copy $Source (robocopy exit code $LASTEXITCODE)."
    }
}

function Invoke-BuildTool($Tool, [string[]] $Arguments) {
    & $Tool @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Tool failed (exit code $LASTEXITCODE)."
    }
}

function Get-PeArchitecture($Path) {
    $reader = [System.IO.BinaryReader]::new([System.IO.File]::OpenRead($Path))
    try {
        if ($reader.ReadUInt16() -ne 0x5A4D) {
            throw "Invalid executable header: $Path"
        }
        $reader.BaseStream.Position = 0x3C
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x00004550) {
            throw "Invalid PE signature: $Path"
        }
        switch ($reader.ReadUInt16()) {
            0x8664 { return 'x86_64' }
            0xAA64 { return 'aarch64' }
            default { throw "Unsupported Windows executable architecture: $Path" }
        }
    } finally {
        $reader.Dispose()
    }
}

$repo = Split-Path -Parent $PSScriptRoot
$destinationRoot = Join-Path $repo 'apps\companion\.nsh\out\windows-native'
$request = $null
if ($ParallelsRun) {
    $destination = Join-Path $destinationRoot $ParallelsRun
    $request = Get-Content -LiteralPath (Join-Path $destination 'request.json') -Raw -Encoding UTF8 | ConvertFrom-Json
}
Push-Location -LiteralPath $repo
try {
    $rustTarget = $env:CARGO_BUILD_TARGET
    if (-not $rustTarget) {
        $rustInfo = & rustc.exe -vV
        if ($LASTEXITCODE -ne 0) { throw 'Could not query the Rust toolchain.' }
        $rustTarget = (($rustInfo -match '^host: ') -replace '^host: ', '') -join ''
    }
} finally {
    Pop-Location
}
if ($rustTarget -notmatch '^(x86_64|aarch64)-pc-windows-.+$') {
    throw "Unsupported Rust target '$rustTarget'. Use a Windows x64 or ARM64 Rust toolchain."
}
$rustArch = $Matches[1]

$nshBin = if ($request -and $request.nshBin) { $request.nshBin } else { $env:STADIA_WINDOWS_NSH_BIN }
if ($nshBin) {
    $nsh = Join-Path $nshBin 'nsh.exe'
    if (-not (Test-Path -LiteralPath $nsh -PathType Leaf)) {
        throw "nsh.exe not found in STADIA_WINDOWS_NSH_BIN: $nshBin"
    }
} else {
    $nsh = $null
    foreach ($command in Get-Command nsh.exe -CommandType Application -All -ErrorAction SilentlyContinue) {
        try {
            if ((Get-PeArchitecture $command.Source) -eq $rustArch) {
                $nsh = $command.Source
                break
            }
        } catch {
            Write-Verbose "Skipping $($command.Source): $($_.Exception.Message)"
        }
    }
    if (-not $nsh) {
        $dependency = Select-String -LiteralPath (Join-Path $repo 'apps\companion\Cargo.toml') -Pattern '^\s*nsh-core\s*=\s*"([^"]+)"' | Select-Object -First 1
        if ($dependency) {
            $version = $dependency.Matches[0].Groups[1].Value
            $cachedNsh = Join-Path $repo "apps\companion\.nsh\tools\nsh-$version-windows-$rustArch\bin\nsh.exe"
            if (Test-Path -LiteralPath $cachedNsh -PathType Leaf) {
                $nsh = $cachedNsh
            }
        }
    }
    if (-not $nsh) {
        throw "No $rustArch nsh.exe found for Rust target '$rustTarget'. Add its bin directory to Windows PATH or set STADIA_WINDOWS_NSH_BIN."
    }
}
$nshArch = Get-PeArchitecture $nsh
if ($nshArch -ne $rustArch) {
    throw "NSH CLI is $nshArch but Rust targets '$rustTarget'. Use the NSH CLI and Rust toolchain for the same architecture."
}

$nsisCommand = Get-Command makensis.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
$nsis = if ($nsisCommand) { $nsisCommand.Source } else { "${env:ProgramFiles(x86)}\NSIS\makensis.exe" }
if (-not (Test-Path -LiteralPath $nsis -PathType Leaf)) {
    throw 'Install NSIS or add makensis.exe to PATH.'
}
Write-Host "Using NSH ($nshArch): $nsh"

if ($request) {
    if ($request.arch -ne $nshArch) {
        throw "The Mac requested $($request.arch), but Windows is configured for $nshArch. Check STADIA_WINDOWS_NSH_BIN and the Rust toolchain."
    }
    $sharedConfig = Get-Content -LiteralPath (Join-Path $repo 'apps\companion\nsh.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($sharedConfig.version -ne $request.version) { throw 'The shared app version differs from the Mac request.' }
    if ($request.checkOnly) {
        Write-Host "Verified shared repository, $nshArch toolchain and NSIS."
        exit 0
    }
}

# Build on the VM disk so Cargo and NSH do not use macOS-generated files or the shared filesystem for build output.
$buildRoot = Join-Path $env:LOCALAPPDATA 'StadiaWave\WindowsBuild'
$stage = Join-Path $buildRoot ('build-' + [guid]::NewGuid().ToString('N'))
$previousTargetDir = $env:CARGO_TARGET_DIR
$env:CARGO_TARGET_DIR = Join-Path $buildRoot 'target'
try {
    New-Item -ItemType Directory -Path $stage -Force | Out-Null
    foreach ($file in @('Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml', 'LICENSE')) {
        Copy-Item -LiteralPath (Join-Path $repo $file) -Destination $stage
    }
    $app = Join-Path $stage 'apps\companion'
    Copy-Tree (Join-Path $repo 'apps\companion') $app
    Copy-Tree (Join-Path $repo 'crates') (Join-Path $stage 'crates')
    # Cargo loads every workspace member's manifest, even when building only Companion.
    $serverSource = Join-Path $repo 'services\attest-server'
    $serverStage = Join-Path $stage 'services\attest-server'
    Copy-Tree (Join-Path $serverSource 'src') (Join-Path $serverStage 'src')
    Copy-Item -LiteralPath (Join-Path $serverSource 'Cargo.toml') -Destination $serverStage

    $config = Get-Content -LiteralPath (Join-Path $app 'nsh.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    $version = [string] $config.version
    if ($request -and $version -ne $request.version) { throw 'The staged app version differs from the Mac request.' }
    $appName = [string] $config.name
    $exeName = "$appName.exe"
    $out = Join-Path $stage 'out'
    Push-Location -LiteralPath $app
    try {
        Invoke-BuildTool $nsh @('package', '--target', 'windows', '--app-version', $version, '--out', $out)
    } finally {
        Pop-Location
    }
    $appDir = Join-Path $out $appName
    $exe = Join-Path $appDir $exeName
    $slug = $appName -replace ' ', '-'
    $archives = @(Get-ChildItem -LiteralPath $out -File -Filter "$slug-$version-windows-*.zip")
    if ($archives.Count -ne 1 -or -not (Test-Path -LiteralPath $exe -PathType Leaf)) {
        throw 'NSH did not produce the expected Windows executable and versioned ZIP.'
    }
    $archive = $archives[0]
    $exeArch = Get-PeArchitecture $exe
    if ($exeArch -ne $nshArch) {
        throw "The application EXE architecture ($exeArch) differs from NSH ($nshArch). Check the Rust target configuration."
    }
    if ($archive.Name -ne "$slug-$version-windows-$exeArch.zip") {
        throw "Update ZIP $($archive.Name) does not match the application EXE architecture ($exeArch)."
    }
    $dxCompiler = Join-Path $appDir 'dxcompiler.dll'
    if ((Test-Path -LiteralPath $dxCompiler -PathType Leaf) -and (Get-PeArchitecture $dxCompiler) -ne $exeArch) {
        throw "The packaged dxcompiler.dll does not match the application EXE architecture ($exeArch). Check the NSH runtime."
    }

    # Bundle flasher & BLE pairing guide videos into <appDir>\assets\ and update the auto-update ZIP.
    $appAssetsDir = Join-Path $appDir 'assets'
    $videoFiles = @(Get-ChildItem -LiteralPath (Join-Path $app 'assets') -File -Filter '*.mp4')
    if ($videoFiles.Count -eq 0) {
        throw 'Missing apps\companion\assets\*.mp4 guide videos.'
    }
    New-Item -ItemType Directory -Path $appAssetsDir -Force | Out-Null
    foreach ($vf in $videoFiles) {
        Copy-Item -LiteralPath $vf.FullName -Destination (Join-Path $appAssetsDir $vf.Name) -Force
    }

    # A count of zero means Explorer would have to use a fallback icon.
    Add-Type -Name 'ExecutableIcon' -Namespace 'StadiaWave' -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("shell32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode, ExactSpelling = true)]
public static extern uint ExtractIconExW(string path, int index, System.IntPtr large, System.IntPtr small, uint count);
'@
    $icons = [StadiaWave.ExecutableIcon]::ExtractIconExW($exe, -1, [IntPtr]::Zero, [IntPtr]::Zero, 0)
    if ($icons -eq 0 -or $icons -eq [uint32]::MaxValue) {
        throw "The application EXE has no readable embedded icon: $exe"
    }
    Write-Host "Verified embedded application icon ($icons icon groups)."

    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [System.IO.Compression.ZipFile]::Open($archive.FullName, [System.IO.Compression.ZipArchiveMode]::Update)
    try {
        foreach ($vf in $videoFiles) {
            $entryName = "$appName/assets/$($vf.Name)"
            $existing = $zip.GetEntry($entryName)
            if ($existing) {
                $existing.Delete()
            }
            [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $appAssetsDir $vf.Name), $entryName) | Out-Null
        }
        $entry = $zip.GetEntry("$appName/$exeName")
        if (-not $entry) {
            throw 'The Windows ZIP does not contain the application executable.'
        }
        $stream = $entry.Open()
        try {
            if ((Get-FileHash -InputStream $stream).Hash -ne (Get-FileHash -LiteralPath $exe).Hash) {
                throw 'The Windows ZIP contains a different executable.'
            }
        } finally {
            $stream.Dispose()
        }
        foreach ($requiredVideo in @('unlock-step1-plug.mp4', 'unlock-step2-combo.mp4', 'ble-pair.mp4')) {
            if (-not $zip.GetEntry("$appName/assets/$requiredVideo")) {
                throw "The Windows ZIP is missing assets/$requiredVideo."
            }
        }
        Write-Host "Bundled and verified flasher guide videos in ZIP ($($videoFiles.Count) files)."
    } finally {
        $zip.Dispose()
    }

    if (-not $request) {
        $destination = Join-Path $destinationRoot ($archive.BaseName + '-' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
    }
    New-Item -ItemType Directory -Path $destination -Force | Out-Null
    Copy-Tree $appDir (Join-Path $destination $appName)
    Copy-Item -LiteralPath $archive.FullName -Destination $destination
    Write-Host "Application: $(Join-Path (Join-Path $destination $appName) $exeName)"
    Write-Host "Update ZIP:  $(Join-Path $destination $archive.Name)"

    $installer = Join-Path $out ($archive.BaseName + '-setup.exe')
    $icon = Join-Path $app 'assets\icon.ico'
    $installerScript = Join-Path $stage 'windows-installer.nsi'
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'windows-installer.nsi') -Destination $installerScript
    Invoke-BuildTool $nsis @(
        "/DVERSION=$version", "/DEXE_NAME=$exeName", "/DICON_FILE=$icon",
        "/DSOURCE_DIR=$appDir", "/DOUT_FILE=$installer", $installerScript
    )
    if (-not (Test-Path -LiteralPath $installer -PathType Leaf)) {
        throw 'NSIS did not produce the expected installer.'
    }

    Copy-Item -LiteralPath $installer -Destination $destination
    Write-Host "Installer:   $(Join-Path $destination (Split-Path -Leaf $installer))"
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
} finally {
    $env:CARGO_TARGET_DIR = $previousTargetDir
    if (Test-Path -LiteralPath $stage) {
        Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
    }
}
