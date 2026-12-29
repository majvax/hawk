# Runs hawk-accounts-test as SYSTEM, as the agent runs, with three accounts made
# for it: a user, an administrator, and one that's turned off. For CI: it adds
# them to this PC, and removes them again.
param([Parameter(Mandatory)][string]$Test)
$ErrorActionPreference = 'Stop'
$names = 'hawk-user', 'hawk-admin', 'hawk-off'
$task = "hawk-accounts-$PID"
$log = Join-Path $env:TEMP "$task.txt"
try {
    foreach ($name in $names) {
        # Nobody has to know it: they're signed in without.
        $password = ConvertTo-SecureString "Aa1!$([guid]::NewGuid())" -AsPlainText -Force
        New-LocalUser $name -Password $password | Out-Null
        Add-LocalGroupMember Users -Member $name
    }
    Add-LocalGroupMember Administrators -Member 'hawk-admin'
    Disable-LocalUser 'hawk-off'

    $action = New-ScheduledTaskAction -Execute 'cmd.exe' -Argument "/c `"`"$Test`" $names > `"$log`" 2>&1`""
    Register-ScheduledTask $task -Action $action -User 'NT AUTHORITY\SYSTEM' -RunLevel Highest | Out-Null
    Start-ScheduledTask $task
    $until = (Get-Date).AddMinutes(5)
    do { Start-Sleep -Milliseconds 500 } while ((Get-ScheduledTask $task).State -ne 'Ready' -and (Get-Date) -lt $until)
    $result = (Get-ScheduledTaskInfo $task).LastTaskResult
    Get-Content $log
    if ($result -ne 0 -or (Select-String $log -Pattern '^skipped' -Quiet)) { throw "failed ($result)" }
} finally {
    Unregister-ScheduledTask $task -Confirm:$false -ErrorAction SilentlyContinue
    foreach ($name in $names) { Remove-LocalUser $name -ErrorAction SilentlyContinue }
}
