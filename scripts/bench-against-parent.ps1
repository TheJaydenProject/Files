# Benchmarks this commit against a base commit (DESIGN 16), as CI does: the base first,
# saved as criterion's "parent" baseline, then this commit compared with it, one after the
# other on the same machine, so a slower machine slows both. Fails when
# scripts/check-bench.py finds a benchmark surely more than 10 % slower twice running:
# before failing it measures both again, since a neighbour on a shared runner can slow
# one run. CI passes the base `check-bench.py base` chooses: the commit before a push.
#
#   ./scripts/bench-against-parent.ps1 [-Base <commit>]
#
# The enumerate benchmark reads a real folder of 100,000 files: FILES_BIG_FOLDER, or one
# this script makes in the temp folder and deletes at the end. It checks the base out and
# comes back to the branch it started on, so it needs a clean working tree.
param([string]$Base = 'HEAD^1')

$ErrorActionPreference = 'Stop'
$benches = @(
  @{ Crate = 'files-vfs'; Bench = 'listing' },
  @{ Crate = 'files-vfs'; Bench = 'enumerate' },
  @{ Crate = 'files-index'; Bench = 'hashing' }
)
if (git status --porcelain) {
  throw 'Commit or stash your changes first: this checks the base commit out.'
}
# A force push leaves GitHub's `before` commit out of the clone: the parent then.
git rev-parse --verify --quiet "$Base^{commit}" | Out-Null
if ($LASTEXITCODE -ne 0) {
  Write-Host "$Base isn't in this clone: comparing with the parent instead."
  $Base = 'HEAD^1'
}
$head = (git rev-parse HEAD).Trim()
# The branch to come back to; none when HEAD is detached.
$branch = git symbolic-ref --short -q HEAD
$targetDir = 'target'
if ($env:CARGO_TARGET_DIR) { $targetDir = $env:CARGO_TARGET_DIR }
$criterion = Join-Path $targetDir 'criterion'

$madeFolder = $null
if (-not $env:FILES_BIG_FOLDER) {
  $temp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }
  $madeFolder = Join-Path $temp 'files-bench-100k'
  if (Test-Path $madeFolder) { Remove-Item -Recurse -Force $madeFolder }
  # As the make-big-folder example makes it: 100 folders and 100,000 empty files.
  New-Item -ItemType Directory $madeFolder | Out-Null
  foreach ($i in 1..100) { New-Item -ItemType Directory (Join-Path $madeFolder ('folder-{0:D3}' -f $i)) | Out-Null }
  foreach ($i in 1..100000) { [IO.File]::Create((Join-Path $madeFolder ('file-{0:D6}.txt' -f $i))).Dispose() }
  $env:FILES_BIG_FOLDER = $madeFolder
}

function Measure-Base {
  git checkout --quiet $Base
  if ($LASTEXITCODE -ne 0) { throw "can't check out $Base" }
  try {
    foreach ($b in $benches) {
      cargo bench -p $b.Crate --bench $b.Bench -- --save-baseline parent
      # A benchmark the base lacks has nothing to be compared with.
      if ($LASTEXITCODE -ne 0) { Write-Host "The base has no $($b.Bench) benchmark to compare with." }
    }
  } finally {
    if ($branch) { git checkout --quiet $branch } else { git checkout --quiet $head }
  }
}

function Measure-Head {
  foreach ($b in $benches) {
    # Lenient: a benchmark this commit adds is measured, not compared.
    cargo bench -p $b.Crate --bench $b.Bench -- --baseline-lenient parent
    if ($LASTEXITCODE -ne 0) { throw "the $($b.Bench) benchmark failed" }
  }
}

try {
  Measure-Base
  Measure-Head
  uv run scripts/check-bench.py compare $criterion
  if ($LASTEXITCODE -eq 0) { exit 0 }
  Write-Host 'Measuring both commits again before failing: one slow run on a shared runner proves nothing.'
  Measure-Base
  Measure-Head
  uv run scripts/check-bench.py compare $criterion
  exit $LASTEXITCODE
} finally {
  if ($madeFolder) {
    Remove-Item -Recurse -Force $madeFolder -ErrorAction SilentlyContinue
    Remove-Item Env:FILES_BIG_FOLDER
  }
}
