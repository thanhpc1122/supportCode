param(
    [string]$PluginDest = (Join-Path $env:USERPROFILE ".gemini\config\plugins\smartpatch"),
    [switch]$SkipTests
)

$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Set-Location $RepoRoot

if (-not $SkipTests) {
    Write-Host "==> Running smartpatch-mcp contract tests..." -ForegroundColor Cyan
    cargo test -p smartpatch-mcp
    if ($LASTEXITCODE -ne 0) { throw "cargo test -p smartpatch-mcp failed with exit code $LASTEXITCODE" }
}

Write-Host "==> Building & installing smartpatch-mcp binary..." -ForegroundColor Cyan
cargo install --path crates/smartpatch-mcp --force
if ($LASTEXITCODE -ne 0) { throw "cargo install smartpatch-mcp failed (exit $LASTEXITCODE). Close Antigravity or disable the smartpatch plugin if smartpatch-mcp.exe is locked." }

$SourcePluginDir = Join-Path $PSScriptRoot "smartpatch"
$BridgeDest = Join-Path $PluginDest "bridge"
New-Item -ItemType Directory -Force -Path $PluginDest | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $PluginDest "skills\smartpatch") | Out-Null
New-Item -ItemType Directory -Force -Path $BridgeDest | Out-Null

Copy-Item -Force (Join-Path $SourcePluginDir "plugin.json") (Join-Path $PluginDest "plugin.json")
Copy-Item -Force (Join-Path $SourcePluginDir "mcp_config.json") (Join-Path $PluginDest "mcp_config.json")
Copy-Item -Force (Join-Path $SourcePluginDir "skills\smartpatch\SKILL.md") (Join-Path $PluginDest "skills\smartpatch\SKILL.md")
Copy-Item -Force (Join-Path $SourcePluginDir "bridge\package.json") (Join-Path $BridgeDest "package.json")
Copy-Item -Force (Join-Path $SourcePluginDir "bridge\web_bridge.mjs") (Join-Path $BridgeDest "web_bridge.mjs")

Write-Host "==> Installing Playwright bridge production dependencies in $BridgeDest..." -ForegroundColor Cyan
Push-Location $BridgeDest
try {
    if (Get-Command pnpm -ErrorAction SilentlyContinue) {
        pnpm install --prod
    } else {
        npm install --omit=dev
    }
} finally {
    Pop-Location
}

Write-Host "==> Installed SmartPatch plugin to: $PluginDest" -ForegroundColor Green
Write-Host "==> Verify binary on PATH:" -ForegroundColor Cyan
Get-Command smartpatch-mcp | Select-Object Name, Source
