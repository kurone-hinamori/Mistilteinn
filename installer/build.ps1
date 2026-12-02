# Builds the program and its installer, and signs that for the automatic
# updates: target\installer\Mistilteinn-setup.exe and .sig, both to be released.
# The key is made once by new-key.ps1.
# Needs NSIS 3: on the PATH, in its usual place, or the copy Tauri keeps.
#Requires -Version 7
param(
    [string[]]$Define = @(),
    [string]$Key = $(if ($env:MISTILTEINN_KEY) { $env:MISTILTEINN_KEY } else { "$env:USERPROFILE\.mistilteinn\update-key.pem" })
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }

# An installer signed with another key would be refused by every copy.
$ecdsa = [Security.Cryptography.ECDsa]::Create()
$ecdsa.ImportFromPem([IO.File]::ReadAllText($Key))
$public = $ecdsa.ExportParameters($false).Q
$expected = [IO.File]::ReadAllText("$PSScriptRoot\update-key.pub").Trim()
if ([Convert]::ToHexString($public.X + $public.Y).ToLower() -ne $expected) {
    throw "$Key does not belong to update-key.pub."
}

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

$hash = (Get-FileHash $out -Algorithm SHA256).Hash.ToLower()
$statement = [Text.Encoding]::UTF8.GetBytes("Mistilteinn $version $hash")
$signature = $ecdsa.SignData($statement, [Security.Cryptography.HashAlgorithmName]::SHA256)
[IO.File]::WriteAllText("$out.sig", [Convert]::ToHexString($signature).ToLower())
Get-Item $out, "$out.sig" | Select-Object FullName, Length
