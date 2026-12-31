# Runs every check for the whole application. Never touches the live site or its data.
#   .\test.ps1           everything
#   .\test.ps1 -Quick    skips the browser tests
param([switch]$Quick)
$PSNativeCommandUseErrorActionPreference = $false
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
$results = [ordered]@{}

function Step([string]$Name, [string]$Folder, [scriptblock]$Command) {
    Write-Host "`n=== $Name" -ForegroundColor Cyan
    Push-Location "$PSScriptRoot\$Folder"
    try {
        $global:LASTEXITCODE = 0
        & $Command | Out-Host
        $results[$Name] = $LASTEXITCODE -eq 0
    } catch {
        Write-Host $_ -ForegroundColor Red
        $results[$Name] = $false
    } finally { Pop-Location }
}

Step 'Backend format' 'backend' { cargo fmt --check }
Step 'Backend lint' 'backend' { cargo clippy --quiet --all-targets -- -D warnings }
Step 'Backend tests' 'backend' { cargo test --quiet }
Step 'Remote helper tests' 'remote' { node --test }
Step 'Backup and deploy tests' 'ops' { node --test }
if (-not (Test-Path "$PSScriptRoot\frontend\node_modules")) {
    Step 'Frontend packages' 'frontend' { npm ci --no-audit --no-fund }
}
Step 'Frontend types' 'frontend' { npm run check }

if (-not $Quick) {
    Step 'Frontend build' 'frontend' { npm run build }
    Step 'Backend build' 'backend' { cargo build --quiet }
    if (-not (Test-Path "$PSScriptRoot\e2e\node_modules")) {
        Step 'Browser test packages' 'e2e' { npm ci --no-audit --no-fund }
    }
    if ($results['Frontend build'] -and $results['Backend build']) {
        Step 'Browser tests' 'e2e' { npm test }
    } else { $results['Browser tests'] = $false }
}

Write-Host "`n=== Results" -ForegroundColor Cyan
foreach ($name in $results.Keys) {
    if ($results[$name]) { Write-Host "PASS  $name" -ForegroundColor Green }
    else { Write-Host "FAIL  $name" -ForegroundColor Red }
}
exit [int]($results.Values -contains $false)
