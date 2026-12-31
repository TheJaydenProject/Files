# The performance budgets on the reference PC (DESIGN 3.3: NFR-1 to NFR-7, NFR-16) in one
# run: the benchmarks against benches/baselines/reference-pc.json, Files' copy against
# robocopy, and the timings in the built app with FILES_PERF=1. Run it by hand on a quiet
# PC (benches/baselines/README.md); the nightly workflow's reference-pc job runs it too.
#
#   ./scripts/measure-reference-pc.ps1 -Work <folder> [-EdgeDriver <msedgedriver.exe>]
#
# Everything goes in a new folder inside -Work, the builds included (their own target
# folder, never a CARGO_TARGET_DIR you share), and that folder is deleted at the end:
# about 30 GB at its peak, and about 70 GB written in a run (a 10 GiB file, copied six
# times). Budgets v1.0 missed are held to their v1 numbers plus 10 % and shown beside
# DESIGN's targets. Needs cargo, bun, uv and tauri-driver on the PATH.
param(
  [Parameter(Mandatory = $true)][string]$Work,
  [string]$EdgeDriver = (Join-Path $env:LOCALAPPDATA 'files-perf\msedgedriver.exe')
)

$ErrorActionPreference = 'Stop'
if (-not (Test-Path $Work -PathType Container)) { throw "-Work names no folder: $Work" }
$root = Join-Path (Resolve-Path $Work).Path ('files-perf-' + $PID)
$targetDir = Join-Path $root 'target'
$env:CARGO_TARGET_DIR = $targetDir
$exe = Join-Path $targetDir 'release\files.exe'
$env:FILES_PERF = '1'
$script:failed = @()

function Invoke-Step([string]$Name, [scriptblock]$Step) {
  Write-Host "== $Name"
  $global:LASTEXITCODE = 0
  & $Step
  if ($LASTEXITCODE -ne 0) { $script:failed += $Name }
}

New-Item -ItemType Directory -Force $root | Out-Null
try {
  Invoke-Step 'benchmarks against the stored numbers' {
    cargo bench -p files-vfs --bench listing
    if ($LASTEXITCODE -ne 0) { return }
    cargo bench -p files-index --bench hashing
    if ($LASTEXITCODE -ne 0) { return }
    uv run scripts/check-bench.py stored (Join-Path $targetDir 'criterion') benches/baselines/reference-pc.json
  }
  Invoke-Step 'copy speed against robocopy (NFR-7)' {
    cargo run --release -p files-jobs --example copy-throughput -- $root
  }
  Invoke-Step 'folders of 1,000, 100,000 and 1,000,000 entries' {
    foreach ($n in 1000, 100000, 1000000) {
      cargo run --release -p files-vfs --example make-big-folder -- (Join-Path $root "files-$n") $n
      if ($LASTEXITCODE -ne 0) { return }
    }
  }
  Invoke-Step 'Files built with the test hooks' {
    $env:VITE_E2E = '1'
    Push-Location apps/desktop
    try { bunx tauri build --no-bundle } finally { Pop-Location; Remove-Item Env:VITE_E2E }
  }
  Invoke-Step 'the exe size (NFR-6)' {
    $mb = (Get-Item $exe).Length / 1MB
    'files.exe: {0:N1} MB (45 at most)' -f $mb
    if ($mb -gt 45) { $global:LASTEXITCODE = 1 }
  }
  Invoke-Step 'timings in the app (NFR-1 to NFR-5, NFR-16)' {
    New-Item -ItemType Directory -Force apps/desktop/e2e/.bin | Out-Null
    Copy-Item $EdgeDriver apps/desktop/e2e/.bin/msedgedriver.exe -Force
    $env:FILES_APP = (Resolve-Path $exe).Path
    if (-not $env:FILES_HOME) { $env:FILES_HOME = Join-Path $root 'home' }
    $env:FILES_FOLDER_1K = Join-Path $root 'files-1000'
    $env:FILES_BIG_FOLDER = Join-Path $root 'files-100000'
    $env:FILES_FOLDER_1M = Join-Path $root 'files-1000000'
    Push-Location apps/desktop
    try { bun run e2e } finally { Pop-Location }
  }
} finally {
  # Only what this run made: its own folder, builds included.
  Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue
}
if ($script:failed.Count -gt 0) {
  Write-Host ('Over budget or failed: ' + ($script:failed -join '; '))
  exit 1
}
'Every budget held.'
