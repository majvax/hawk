# Installs the app with its installer, updates it while it's open as the app
# itself does, and removes it. It replaces the Hawk that's installed here for
# you, so it's for CI.
#
#   app\windows\test-installer.ps1 <the installer>
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'
$folder = "$env:LOCALAPPDATA\Programs\Hawk"
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Hawk'
$shortcut = "$([Environment]::GetFolderPath('Programs'))\Hawk.lnk"

function Get-App { Get-Process hawk -ErrorAction SilentlyContinue | Where-Object Path -eq "$folder\hawk.exe" }
function Wait-For([string]$What, [scriptblock]$Done) {
    for ($i = 0; $i -lt 120; $i++) {
        if (& $Done) { return }
        Start-Sleep -Milliseconds 250
    }
    throw "Not after 30 seconds: $What"
}
function Assert([string]$What, $Is) { if ($Is) { Write-Host "ok: $What" } else { throw "Not so: $What" } }

$installed = Start-Process $Setup /S -Wait -PassThru
Assert 'it installs' ($installed.ExitCode -eq 0)
Assert 'the app, its shortcut and its uninstaller are there' ((Test-Path "$folder\hawk.exe") -and (Test-Path $shortcut) -and (Test-Path "$folder\uninstall.exe"))
$before = (Get-ItemProperty $key).DisplayVersion

Start-Process "$folder\hawk.exe"
Wait-For 'the app shows its window' { (Get-App).MainWindowTitle -eq 'Hawk' }
Write-Host 'ok: the app shows its window'
$old = (Get-App).Id

# The next version: this one's files under another number.
$next = & "$PSScriptRoot\package.ps1" 99.0.0 "$env:RUNNER_TEMP\next"
$update = Start-Process $next.FullName '/S', '/RESTART' -PassThru
Start-Sleep 2
Assert 'it waits for the app to be closed' (-not $update.HasExited -and (Get-ItemProperty $key).DisplayVersion -eq $before)
Stop-Process -Id $old
Wait-For 'the update is in' { $update.HasExited }
Assert 'it updates' ((Get-ItemProperty $key).DisplayVersion -eq '99.0.0')
Wait-For 'the app is back' { (Get-App).MainWindowTitle -eq 'Hawk' }
Assert 'the app is back, as another program' ((Get-App).Id -ne $old)
Assert 'nothing is left beside it' (-not (Test-Path "$folder.new") -and -not (Test-Path "$folder.old"))

Get-App | Stop-Process
New-Item -ItemType Directory -Force "$env:LOCALAPPDATA\Hawk" | Out-Null
Set-Content "$env:LOCALAPPDATA\Hawk\kept-by-the-test" 'kept'
Start-Process "$folder\uninstall.exe" /S
Wait-For 'it is gone' { -not (Test-Path $folder) -and -not (Test-Path $key) -and -not (Test-Path $shortcut) }
Assert 'it goes, and keeps what the app keeps' (Test-Path "$env:LOCALAPPDATA\Hawk\kept-by-the-test")
