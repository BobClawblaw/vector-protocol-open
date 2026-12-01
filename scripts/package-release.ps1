# Package a standalone Vector Protocol release archive for Windows (.zip).
#
# Usage:
#   pwsh scripts/package-release.ps1 -Version v1.0.0 -Target windows-x86_64
param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [string]$Target = "windows-x86_64"
)

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root "dist"
$gen = Join-Path $root "assets\generated"
$name = "Vector-Protocol-$Version-$Target"

New-Item -ItemType Directory -Force -Path $dist | Out-Null

Write-Host "==> Forging clean-room procedural assets..."
cargo run --release --manifest-path (Join-Path $root "Cargo.toml") -p vp-forge -- --out $gen
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> Building release binaries..."
cargo build --release --manifest-path (Join-Path $root "Cargo.toml") -p vp-viewer -p vp-arena -p vp-bots -p vp-forge
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$workTmp = Join-Path ([System.IO.Path]::GetTempPath()) ("vp-pkg-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $workTmp | Out-Null

try {
    $stage = Join-Path $workTmp $name
    New-Item -ItemType Directory -Force -Path (Join-Path $stage "assets") | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $stage "config") | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $stage "replays") | Out-Null

    foreach ($b in @("vp-play.exe", "vp-viewer.exe", "vp-arena.exe", "vp-botd.exe", "vp-forge.exe")) {
        Copy-Item (Join-Path $root "target\release\$b") (Join-Path $stage $b)
    }

    Copy-Item -Recurse -Force $gen (Join-Path $stage "assets\generated")
    Copy-Item (Join-Path $root "config\cluster.toml") (Join-Path $stage "config\cluster.toml")
    Copy-Item (Join-Path $root "LICENSE-MIT") (Join-Path $stage "LICENSE-MIT")
    Copy-Item (Join-Path $root "LICENSE-APACHE") (Join-Path $stage "LICENSE-APACHE")

    # Record a short deterministic Rules v13 demo replay.
    Write-Host "==> Recording sample Rules v13 replay..."
    $clusterTmp = Join-Path $workTmp "cluster.toml"
    @"
[defaults]
temperature = 0.6
max_tokens = 16384
retries = 1

[agents.bot-easy]
base_url = "http://127.0.0.1:18898/v1"
model = "bot-easy"

[agents.bot-hard]
base_url = "http://127.0.0.1:18898/v1"
model = "bot-hard"
"@ | Set-Content -Path $clusterTmp -Encoding UTF8

    $sampleReplay = Join-Path $stage "replays\demo-bot-easy-vs-bot-hard-seed201.vpr"
    $botdProc = Start-Process -FilePath (Join-Path $stage "vp-botd.exe") `
        -ArgumentList "127.0.0.1:18898" `
        -WorkingDirectory $stage `
        -PassThru -WindowStyle Hidden
    try {
        for ($i = 0; $i -lt 30; $i++) {
            try {
                $client = New-Object System.Net.Sockets.TcpClient("127.0.0.1", 18898)
                $client.Close()
                break
            } catch {
                Start-Sleep -Milliseconds 100
            }
        }
        $env:VP_CLUSTER_CONFIG = $clusterTmp
        Push-Location $stage
        try {
            & (Join-Path $stage "vp-arena.exe") 201 --agent0 bot-easy --agent1 bot-hard --max-windows 30 --record $sampleReplay | Out-Null
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        } finally {
            Pop-Location
            Remove-Item Env:\VP_CLUSTER_CONFIG -ErrorAction SilentlyContinue
        }
    } finally {
        if ($botdProc -and -not $botdProc.HasExited) {
            Stop-Process -Id $botdProc.Id -Force -ErrorAction SilentlyContinue
        }
    }

    @"
Vector Protocol $Version (Windows x86_64)
=========================================

QUICK START
1. Extract this zip folder anywhere (do not run directly from inside the zip).
2. Double-click vp-play.exe to launch the 3D menu.
   - Click "Play" to play Human vs Bot or Bot vs Bot right out of the box.
   - Click "Watch Replay" to watch the bundled demo match immediately.

Note: If Windows SmartScreen warns on first launch (unsigned open-source build),
click "More info" -> "Run anyway".

CLI USAGE (PowerShell)
  Start-Process .\vp-botd.exe
  .\vp-arena.exe 201 --agent0 bot-easy --agent1 bot-hard --verify --record replays\seed201.vpr
  .\vp-viewer.exe replays\seed201.vpr --director --planet earth

CONNECT YOUR OWN LLMS
Copy config\cluster.toml to config\cluster.local.toml and point agents at any
OpenAI-compatible /v1 endpoint:

  [agents.my_llm]
  base_url = "http://127.0.0.1:8000/v1"
  model = "my-model-name"
  api_key = "optional-key"

Source & docs: https://github.com/BobClawblaw/vector-protocol-open
License: Dual-licensed under MIT OR Apache-2.0.
"@ | Set-Content -Path (Join-Path $stage "QUICKSTART.txt") -Encoding UTF8

    $zipPath = Join-Path $dist "$name.zip"
    if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
    Write-Host "==> Creating $zipPath..."
    Compress-Archive -Path $stage -DestinationPath $zipPath -CompressionLevel Optimal
    $sizeMb = [math]::Round((Get-Item $zipPath).Length / 1MB, 1)
    Write-Host "==> Created $zipPath (${sizeMb} MB)"
} finally {
    Remove-Item -Recurse -Force $workTmp -ErrorAction SilentlyContinue
}
