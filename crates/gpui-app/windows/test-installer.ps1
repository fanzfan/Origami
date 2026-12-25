# Smoke-test the installer: silent install, run the installed app, reinstall over it, uninstall.
# Changes the current user's install and registry; meant for CI.
$ErrorActionPreference = "Stop"
$bundle = Join-Path (Split-Path -Parent $PSScriptRoot) "target\release\bundle"
$setup = (Get-ChildItem $bundle -Filter "*-setup.exe" | Select-Object -First 1).FullName
if (-not $setup) { throw "no installer in $bundle" }

$dir = Join-Path $env:LOCALAPPDATA "Programs\Origami"
$exe = Join-Path $dir "Origami.exe"
$key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Origami"
$classes = "HKCU:\Software\Classes"

function Run($file, $argv) {
  $p = Start-Process -FilePath $file -ArgumentList $argv -PassThru
  $null = $p.Handle   # keep the handle so ExitCode is available
  if (-not $p.WaitForExit(120000)) { $p.Kill(); throw "timeout: $file $argv" }
  if ($p.ExitCode -ne 0) { throw "exit code $($p.ExitCode): $file $argv" }
}
function Check($ok, $what) { if (-not $ok) { throw "FAILED: $what" }; Write-Host "ok: $what" }
function Value($path, $name) { (Get-ItemProperty -LiteralPath $path -ErrorAction SilentlyContinue).$name }

if (Test-Path $dir) { throw "$dir already exists; refusing to test over a real install" }

Run $setup @("/S")
Check (Test-Path $exe) "Origami.exe installed"
Check (Test-Path "$dir\icons\filetypes\zip.ico") "file type icons installed"
Check ((Value $key "InstallLocation") -eq "`"$dir`"") "uninstall entry"
Check ((Value "$classes\Origami.zip\shell\open\command" "(default)") -eq "`"$exe`" `"%1`"") "open command"
Check ($null -ne (Get-Item -LiteralPath "$classes\.zip\OpenWithProgids").GetValue("Origami.zip")) "open-with entry"
Check ((Value "$classes\.zip" "(default)") -ne "Origami.zip") "default app untouched"

$work = Join-Path ([IO.Path]::GetTempPath()) "origami-installer-test"
New-Item -ItemType Directory -Force "$work\src" | Out-Null
Set-Content -Encoding utf8 "$work\src\a.txt" "hello"
Run $exe @("--compress=zip", "`"$work\src`"")
Check (Test-Path "$work\src.zip") "installed app compresses"

# An association made in the app must survive an upgrade.
Set-ItemProperty -LiteralPath "$classes\.zip" -Name "(default)" -Value "Origami.zip"
Run $setup @("/S")
Check (Test-Path $exe) "reinstall over existing version"
Check ((Value "$classes\.zip" "(default)") -eq "Origami.zip") "association kept on upgrade"

# `_?=` keeps the uninstaller in place so it can be waited for; it then cannot delete itself.
Run "$dir\uninstall.exe" @("/S", "_?=$dir")
Check (-not (Test-Path $exe)) "Origami.exe removed"
Check (-not (Test-Path "$dir\icons")) "icons removed"
Check (-not (Test-Path $key)) "uninstall entry removed"
Check (-not (Test-Path "$classes\Origami.zip")) "ProgID removed"
Check ((Value "$classes\.zip" "(default)") -ne "Origami.zip") "association cleared"
Remove-Item -Recurse -Force $work
Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
Write-Host "installer test passed"
