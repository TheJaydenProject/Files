# Benchmarks this commit against its parent (DESIGN 16), as CI does: the parent first,
# saved as criterion's "parent" baseline, then this commit compared with it, one after the
# other on the same machine, so a slower machine slows both. Fails when
# scripts/check-bench.py finds a benchmark surely more than 10 % slower twice running:
# before failing it measures both again, since a neighbour on a shared runner can slow
# one run.
#
#   ./scripts/bench-against-parent.ps1 [-Base <commit>]
#
# It checks the parent out and comes back, so it needs a clean working tree.
param([string]$Base = 'HEAD^1')

$ErrorActionPreference = 'Stop'
$benches = @(
  @{ Crate = 'files-vfs'; Bench = 'listing' },
  @{ Crate = 'files-index'; Bench = 'hashing' }
)
if (git status --porcelain) {
  throw 'Commit or stash your changes first: this checks the parent commit out.'
}
$head = (git rev-parse HEAD).Trim()
$targetDir = 'target'
if ($env:CARGO_TARGET_DIR) { $targetDir = $env:CARGO_TARGET_DIR }
$criterion = Join-Path $targetDir 'criterion'

function Measure-Parent {
  git checkout --quiet $Base
  if ($LASTEXITCODE -ne 0) { throw "can't check out $Base" }
  try {
    foreach ($b in $benches) {
      cargo bench -p $b.Crate --bench $b.Bench -- --save-baseline parent
      # A benchmark the parent lacks has nothing to be compared with.
      if ($LASTEXITCODE -ne 0) { Write-Host "The parent has no $($b.Bench) benchmark to compare with." }
    }
  } finally {
    git checkout --quiet $head
  }
}

function Measure-Head {
  foreach ($b in $benches) {
    # Lenient: a benchmark this commit adds is measured, not compared.
    cargo bench -p $b.Crate --bench $b.Bench -- --baseline-lenient parent
    if ($LASTEXITCODE -ne 0) { throw "the $($b.Bench) benchmark failed" }
  }
}

Measure-Parent
Measure-Head
uv run scripts/check-bench.py compare $criterion
if ($LASTEXITCODE -eq 0) { exit 0 }
Write-Host 'Measuring both commits again before failing: one slow run on a shared runner proves nothing.'
Measure-Parent
Measure-Head
uv run scripts/check-bench.py compare $criterion
exit $LASTEXITCODE
