#Requires -RunAsAdministrator
# Builds the app and deploys it to C:\mono-trader-app. Safe to re-run; user data is kept.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

$name = 'mono-trader-api'
$dest = 'C:\mono-trader-app'
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

function Invoke-Native([scriptblock]$Command) {
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "Failed ($LASTEXITCODE): $Command" }
}

# This builds the files as they are now, which could include another chat's unfinished work.
function Assert-Committed {
    $changes = git -C $PSScriptRoot status --porcelain
    if ($LASTEXITCODE -ne 0) { throw 'Could not check for uncommitted changes' }
    if ($changes) { throw "Not deploying: there are uncommitted changes.`n$($changes -join "`n")" }
}

Assert-Committed
$turn = [Threading.Mutex]::new($false, 'Global\mono-trader-deploy')
try {
    if (-not $turn.WaitOne(0)) {
        Write-Host 'Waiting for another deployment to finish.'
        if (-not $turn.WaitOne([TimeSpan]::FromMinutes(20))) { throw 'Another deployment is still running' }
        Assert-Committed
    }
} catch [Threading.AbandonedMutexException] {
    # The previous deployment was stopped partway. It is now this one's turn.
}

Push-Location "$PSScriptRoot\frontend"
try {
    # Not "npm ci": it deletes node_modules, which breaks a running dev server.
    Invoke-Native { npm install --no-audit --no-fund }
    Invoke-Native { npm run build }
} finally { Pop-Location }

Push-Location "$PSScriptRoot\backend"
try { Invoke-Native { cargo build --release --locked } } finally { Pop-Location }

New-Item -ItemType Directory -Force "$dest\bin", "$dest\www", "$dest\data", "$dest\logs" | Out-Null

# Daily backups, plus one now. Kept outside the site's folder, for administrators only.
$backups = 'C:\mono-trader-backups'
New-Item -ItemType Directory -Force $backups | Out-Null
Invoke-Native { icacls $backups /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' /Q }
Copy-Item "$PSScriptRoot\ops\backup.mjs" "$backups\backup.mjs" -Force
$node = (Get-Command node).Source
if (Test-Path "$dest\data\app.db") { Invoke-Native { & $node "$backups\backup.mjs" "$dest\data\app.db" $backups } }
Register-ScheduledTask 'mono-trader-backup' -Force `
    -Action (New-ScheduledTaskAction -Execute $node -Argument "`"$backups\backup.mjs`" `"$dest\data\app.db`" `"$backups`"") `
    -Trigger (New-ScheduledTaskTrigger -Daily -At '03:00') `
    -Principal (New-ScheduledTaskPrincipal -UserId 'SYSTEM' -LogonType ServiceAccount) `
    -Settings (New-ScheduledTaskSettingsSet -StartWhenAvailable) | Out-Null

$service = Get-Service $name -ErrorAction SilentlyContinue
if ($service) {
    Stop-Service $name
    $service.WaitForStatus('Stopped', '00:00:30')
}
Copy-Item "$PSScriptRoot\backend\target\release\backend.exe" "$dest\bin\backend.exe" -Force

if (-not $service) {
    Invoke-Native { nssm install $name "$dest\bin\backend.exe" }
    Invoke-Native { nssm set $name AppDirectory $dest }
    Invoke-Native { nssm set $name AppStdout "$dest\logs\api.log" }
    Invoke-Native { nssm set $name AppStderr "$dest\logs\api.log" }
    # A virtual account has no password and no rights beyond those granted below.
    Invoke-Native { sc.exe config $name obj= "NT SERVICE\$name" }
}

$owner = if (Test-Path "$PSScriptRoot\.env") {
    (Select-String -LiteralPath "$PSScriptRoot\.env" -Pattern '^REMOTE_OWNER=(\S+)').Matches.ForEach({ $_.Groups[1].Value })
}
Invoke-Native { nssm set $name AppEnvironmentExtra "DATABASE_PATH=$dest\data\app.db" 'BIND_ADDR=127.0.0.1:3001' "ENV_FILE=$dest\.env" "REMOTE_KEY_FILE=$dest\remote.key" "REMOTE_OWNER=$owner" }
if (Test-Path "$PSScriptRoot\.env") { Copy-Item "$PSScriptRoot\.env" "$dest\.env" -Force }

# SYSTEM (Caddy) and Administrators: full. The service: read, plus write to data and logs.
Invoke-Native { icacls $dest /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' "NT SERVICE\${name}:(OI)(CI)RX" /Q }
Invoke-Native { icacls "$dest\data" /grant:r "NT SERVICE\${name}:(OI)(CI)M" /Q }
Invoke-Native { icacls "$dest\logs" /grant:r "NT SERVICE\${name}:(OI)(CI)M" /Q }

robocopy "$PSScriptRoot\frontend\build" "$dest\www" /MIR /NFL /NDL /NJH /NJS /NP
if ($LASTEXITCODE -ge 8) { throw "robocopy failed ($LASTEXITCODE)" }

Start-Service $name
for ($i = 0; $i -lt 20; $i++) {
    if ((curl.exe -s --max-time 2 http://127.0.0.1:3001/health) -eq 'ok') {
        Write-Host 'Deployed.'
        exit 0
    }
    Start-Sleep -Milliseconds 500
}
throw "The service did not become healthy. See $dest\logs\api.log"
