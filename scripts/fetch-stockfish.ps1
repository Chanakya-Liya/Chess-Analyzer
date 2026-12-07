# Downloads Stockfish 19 (universal x86-64 build) into src-tauri\binaries\ for Tauri's sidecar.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")
$triple = (rustc --print host-tuple).Trim()
if ($triple -ne "x86_64-pc-windows-msvc") { throw "Unsupported platform $triple" }
$url = "https://github.com/official-stockfish/Stockfish/releases/download/sf_19/stockfish-windows-x86-64-universal.zip"
$tmp = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
try {
  Invoke-WebRequest $url -OutFile "$tmp\sf.zip"
  Expand-Archive "$tmp\sf.zip" -DestinationPath $tmp
  New-Item -ItemType Directory -Force src-tauri\binaries | Out-Null
  Copy-Item "$tmp\stockfish\stockfish-windows-x86-64-universal.exe" "src-tauri\binaries\stockfish-$triple.exe"
  Copy-Item "$tmp\stockfish\Copying.txt" src-tauri\binaries\Copying.txt
  Write-Host "Installed src-tauri\binaries\stockfish-$triple.exe"
} finally { Remove-Item -Recurse -Force $tmp }
