#Requires -RunAsAdministrator
# Sets up the helper behind the Remote Code page. Run it in your own terminal.
# Re-run it to update the helper, or with -NewKey to replace the authenticator key.
param([switch]$NewKey)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

$name = 'mono-trader-remote'
$dest = 'C:\mono-trader-remote'
$keyFile = 'C:\mono-trader-app\remote.key'
$copilot = 'C:\ProgramData\npm-global\node_modules\@github\copilot\node_modules\@github\copilot-win32-x64\copilot.exe'
$node = (Get-Command node).Source

if (-not (Test-Path $copilot)) { throw "Copilot was not found at $copilot" }

# The helper runs these as administrator, so nobody else may be able to replace them.
. "$PSScriptRoot\ops\assert-protected.ps1"
Assert-Protected $copilot
Assert-Protected $node

# Only SYSTEM and Administrators may read this folder, not the website's account.
New-Item -ItemType Directory -Force $dest | Out-Null
icacls $dest /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' /Q | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Could not restrict the folder' }

if ($NewKey -or -not (Test-Path "$dest\config.json") -or -not (Test-Path $keyFile)) {
    & $node "$PSScriptRoot\remote\setup.mjs" "$dest\config.json" $keyFile $PSScriptRoot $copilot
    if ($LASTEXITCODE -ne 0) { throw 'Authenticator setup was not finished' }
}

Get-NetTCPConnection -LocalPort 3003 -State Listen -ErrorAction SilentlyContinue |
    ForEach-Object { Stop-Process -Id $_.OwningProcess -Force }
Copy-Item "$PSScriptRoot\remote\runner.mjs" "$dest\runner.mjs" -Force

# Runs in your Windows session because Copilot's sign-in is stored there.
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$action = New-ScheduledTaskAction -Execute 'conhost.exe' -Argument "--headless `"$node`" `"$dest\runner.mjs`""
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit 0 -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
Register-ScheduledTask $name -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force | Out-Null
Start-ScheduledTask $name

for ($i = 0; $i -lt 20; $i++) {
    if (Get-NetTCPConnection -LocalPort 3003 -State Listen -ErrorAction SilentlyContinue) {
        Write-Host 'Remote Code is ready.'
        exit 0
    }
    Start-Sleep -Milliseconds 500
}
throw 'The helper did not start'
