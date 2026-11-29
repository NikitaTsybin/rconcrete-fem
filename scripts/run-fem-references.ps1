param([ValidateSet('', 'cantilever', 'plates', 'membrane', 'spectrum', 'nonlinear', 'lengths')][string]$Group = '')
$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
Push-Location $taskRoot
$oldGroup = $env:FEM_REFERENCE_GROUP
$oldReport = $env:FEM_REFERENCE_REPORT
try {
    python verification/generate.py --check
    if ($LASTEXITCODE -ne 0) { throw 'Reference models/oracles are stale or invalid.' }
    $env:FEM_REFERENCE_GROUP = $Group
    $reportName = if ($Group) { "report-$Group.json" } else { 'report.json' }
    $env:FEM_REFERENCE_REPORT = Join-Path $taskRoot "target/verification/$reportName"
    cargo test --bin slab_contours reference_suite --config profile.test.package.mini_fem.debug=0 -- --ignored --nocapture --test-threads=1
    if ($LASTEXITCODE -ne 0) { throw "Reference verification failed. See $env:FEM_REFERENCE_REPORT" }
} finally {
    $env:FEM_REFERENCE_GROUP = $oldGroup
    $env:FEM_REFERENCE_REPORT = $oldReport
    Pop-Location
}
