param(
    [string]$Version = "2.0.0",
    [string]$OutDir = "packaging/windows/out"
)

$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Set-Location $RepoRoot

Write-Host "==> Building Svelte 5 Studio UI..." -ForegroundColor Cyan
pnpm --dir apps/desktop/ui install --frozen-lockfile
pnpm --dir apps/desktop/ui build

Write-Host "==> Building smartpatch (CLI) and smartpatch-gui (Desktop) in release mode..." -ForegroundColor Cyan
cargo build --release -p smartpatch-cli -p smartpatch-gui

$StageName = "smartpatch-studio-$Version-windows-x64-portable"
$StageDir = Join-Path $OutDir $StageName
$ZipPath = Join-Path $OutDir "$StageName.zip"

if (Test-Path $StageDir) {
    Remove-Item -Recurse -Force $StageDir
}
if (Test-Path $ZipPath) {
    Remove-Item -Force $ZipPath
}

New-Item -ItemType Directory -Force -Path $StageDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $StageDir "data") | Out-Null

Copy-Item "target\release\smartpatch.exe" (Join-Path $StageDir "smartpatch.exe")
Copy-Item "target\release\smartpatch-gui.exe" (Join-Path $StageDir "smartpatch-gui.exe")
Copy-Item "README.md" (Join-Path $StageDir "README.md")

if (Test-Path "LICENSE") {
    Copy-Item "LICENSE" (Join-Path $StageDir "LICENSE")
}

# Create portable.flag so config.json and WebView2 data stay inside <exe_dir>/data/
New-Item -ItemType File -Force -Path (Join-Path $StageDir "portable.flag") | Out-Null

Write-Host "==> Compressing portable archive to $ZipPath..." -ForegroundColor Cyan
Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $ZipPath -CompressionLevel Optimal

Write-Host "==> Portable package ready: $ZipPath" -ForegroundColor Green
