param([ValidateSet('', 'cantilever', 'plates', 'membrane', 'spectrum', 'nonlinear', 'lengths', 'bending', 'fields', 'thin', 'timoshenko', 'recovery', 'plates_thin', 'timoshenko_beam6')][string]$Group = '')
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
    $testExitCode = $LASTEXITCODE
    if ($Group -eq 'plates_thin') {
        python verification/report_limits.py $env:FEM_REFERENCE_REPORT --out target/verification/plates-thin
        if ($LASTEXITCODE -ne 0) { throw 'Limit study report generation failed.' }
    }
    if ($Group -eq 'timoshenko_beam6') {
        python verification/report_limits.py $env:FEM_REFERENCE_REPORT --out target/verification/timoshenko-beam6
        if ($LASTEXITCODE -ne 0) { throw 'Timoshenko study report generation failed.' }
    }
    if ($testExitCode -ne 0) { throw "Reference verification failed. See $env:FEM_REFERENCE_REPORT" }
} finally {
    $env:FEM_REFERENCE_GROUP = $oldGroup
    $env:FEM_REFERENCE_REPORT = $oldReport
    Pop-Location
}
