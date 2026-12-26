# Build the GPUI Windows installer with NSIS (see installer.nsi).
#
# Usage: pwsh -File crates/gpui-app/windows/installer.ps1 [-SkipBuild]
#   Requires the MSVC Rust toolchain and NSIS 3 (`winget install NSIS.NSIS`).
#
# Output: crates/gpui-app/target/release/bundle/Origami_<version>_x64-setup.exe
# The version comes from crates/gpui-app/Cargo.toml, shared with the macOS bundle.
[CmdletBinding()]
param([switch] $SkipBuild)

$ErrorActionPreference = "Stop"
$crate = Split-Path -Parent $PSScriptRoot

$makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
if (-not $makensis) { $makensis = Join-Path ${env:ProgramFiles(x86)} "NSIS\makensis.exe" }
if (-not (Test-Path $makensis)) { throw "makensis not found. Install NSIS 3: winget install NSIS.NSIS" }

if (-not $SkipBuild) {
  Push-Location $crate   # .cargo/config.toml (static CRT) is looked up from the working directory
  try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
  } finally { Pop-Location }
}

$exe = Join-Path $crate "target\release\origami-gpui.exe"
if (-not (Test-Path $exe)) { throw "$exe not found; run without -SkipBuild" }

# The [package] version is the first `version = ` line in the manifest.
$version = (Select-String -Path (Join-Path $crate "Cargo.toml") -Pattern '^version = "([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$bundle = Join-Path $crate "target\release\bundle"
New-Item -ItemType Directory -Force $bundle | Out-Null
$out = Join-Path $bundle "Origami_${version}_x64-setup.exe"

& $makensis /V3 /INPUTCHARSET UTF8 "/DVERSION=$version" "/DEXE=$exe" "/DOUT=$out" (Join-Path $PSScriptRoot "installer.nsi")
if ($LASTEXITCODE -ne 0) { throw "makensis failed ($LASTEXITCODE)" }
Write-Host "==> $out"
