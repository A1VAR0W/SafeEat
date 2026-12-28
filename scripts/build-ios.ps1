#requires -Version 7
# Builds an unsigned iPhone IPA on Windows with Docker and xtool (no Mac); SideStore signs it.
#   .\scripts\build-ios.ps1 -ApiUrl https://... -Name preproduction
# The first time, say where Xcode is (downloaded from Apple with your account):
#   .\scripts\build-ios.ps1 -Xcode "$env:USERPROFILE\Downloads\Xcode_27.1.xip" ...
param(
  [Parameter(Mandatory)][string]$ApiUrl,
  [Parameter(Mandatory)][string]$Name,
  [string]$Version,
  [int]$Build = 1,
  [string]$Xcode
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$root = Split-Path $PSScriptRoot
if (-not $Version) { $Version = (Get-Content "$root/apps/app/src-tauri/tauri.conf.json" | ConvertFrom-Json).version }
docker build -q -t safeeat-xtool "$root/apps/app/xtool" | Out-Null
if ($Xcode) { docker run --rm -v "$((Resolve-Path $Xcode).Path):/x/Xcode.xip:ro" -v safeeat-xtool-home:/root safeeat-xtool xtool sdk install --slim /x/Xcode.xip }
Push-Location "$root/apps/app/ui"
try { trunk build --release } finally { Pop-Location }
New-Item -ItemType Directory -Force "$root/artifacts" | Out-Null
docker run --rm -v "${root}:/src:ro" -v "$root/artifacts:/out" -v safeeat-xtool-home:/root -v safeeat-xtool-build:/build `
  -e "SAFEEAT_API_URL=$($ApiUrl.TrimEnd('/'))" -e "VERSION=$Version" -e "BUILD=$Build" -e "NAME=$Name" `
  safeeat-xtool bash /src/apps/app/xtool/build.sh
Get-Item "$root/artifacts/SafeEat-$Version-$Name.ipa"
