# Builds the program and its installer: target\installer\Mistilteinn-setup.exe
# Needs NSIS 3: on the PATH, in its usual place, or the copy Tauri keeps.
param([string[]]$Define = @())
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }

$makensis = @(
    (Get-Command makensis -ErrorAction Ignore).Source
    "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
    "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe"
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $makensis) { throw 'makensis.exe (NSIS 3) was not found.' }

# Keep this computer's folder names out of the program.
$config = New-TemporaryFile
@"
[target.x86_64-pc-windows-msvc]
rustflags = ['--remap-path-prefix=$env:USERPROFILE=home', '--remap-path-prefix=$root=src']
"@ | Set-Content $config -Encoding utf8
$toml = Move-Item $config "$config.toml" -PassThru
Push-Location $root
try {
    cargo build --release --config $toml.FullName
    if ($LASTEXITCODE) { throw 'cargo build failed.' }
    $version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages[0].version
} finally {
    Pop-Location
    Remove-Item $toml
}

$out = "$target\installer\Mistilteinn-setup.exe"
New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null
$defines = @("VERSION=$version", "EXE=$target\release\mistilteinn.exe", "OUT=$out") + $Define
& $makensis /V2 /WX /INPUTCHARSET UTF8 @($defines | ForEach-Object { "/D$_" }) "$PSScriptRoot\setup.nsi"
if ($LASTEXITCODE) { throw 'makensis failed.' }
Get-Item $out | Select-Object FullName, Length
