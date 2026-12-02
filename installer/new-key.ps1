# Makes the key that updates are signed with. Done once: installed copies only
# accept updates signed with the key whose public half they were built with.
# The private half stays out of the repository and off GitHub. Keep a backup.
#Requires -Version 7
param([string]$Key = $(if ($env:MISTILTEINN_KEY) { $env:MISTILTEINN_KEY } else { "$env:USERPROFILE\.mistilteinn\update-key.pem" }))
$ErrorActionPreference = 'Stop'
if (Test-Path $Key) { throw "There is a key already: $Key" }

New-Item -ItemType Directory -Force (Split-Path $Key) | Out-Null
New-Item -ItemType File $Key | Out-Null
# Closed to others before anything is in it.
icacls $Key /inheritance:r /grant:r "${env:USERNAME}:F" | Out-Null
if ($LASTEXITCODE) { throw 'icacls failed.' }

$ecdsa = [Security.Cryptography.ECDsa]::Create([Security.Cryptography.ECCurve+NamedCurves]::nistP256)
[IO.File]::WriteAllText($Key, $ecdsa.ExportPkcs8PrivateKeyPem())
$public = $ecdsa.ExportParameters($false).Q
[IO.File]::WriteAllText("$PSScriptRoot\update-key.pub", [Convert]::ToHexString($public.X + $public.Y).ToLower())
"Private key: $Key"
"Public key:  $PSScriptRoot\update-key.pub"
