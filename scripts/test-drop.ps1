# Drops files with `hawk-capture --drop` on this PC's real desktop, a folder
# in Explorer and programs' windows. For CI: it moves the mouse and opens
# windows, so don't run it on a PC you're using.
param([Parameter(Mandatory)][string]$Capture, [string]$Pictures = "$env:TEMP\hawk-drop-pictures")
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Win {
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr w, int x, int y, int cx, int cy, bool r);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr w, IntPtr after, int x, int y, int cx, int cy, uint f);
}
'@
[void][Win]::SetProcessDpiAwarenessContext([IntPtr](-4))
$screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$work = Join-Path $env:TEMP "hawk-drop-$PID"
$source = New-Item -ItemType Directory "$work\Hawk"
New-Item -ItemType Directory -Force $Pictures | Out-Null
$failed = @()

function Picture($name) {
    $bitmap = [System.Drawing.Bitmap]::new($screen.Width, $screen.Height)
    [System.Drawing.Graphics]::FromImage($bitmap).CopyFromScreen($screen.Location, [System.Drawing.Point]::Empty, $screen.Size)
    $bitmap.Save("$Pictures\$name.png")
}

function File($name) {
    $path = Join-Path $source $name
    [System.IO.File]::WriteAllText($path, "this is $name")
    $path
}

# Lets the files go at that pixel, as hawk-service would, and gives the answer.
function Drop([int]$x, [int]$y, [string[]]$paths, [scriptblock]$meanwhile) {
    $start = [System.Diagnostics.ProcessStartInfo]::new($Capture)
    $culture = [cultureinfo]::InvariantCulture
    $start.Arguments = '--drop {0} {1}' -f ($x / ($screen.Width - 1)).ToString($culture), ($y / ($screen.Height - 1)).ToString($culture)
    $start.UseShellExecute = $false
    $start.RedirectStandardInput = $start.RedirectStandardOutput = $true
    $process = [System.Diagnostics.Process]::Start($start)
    Start-Sleep -Milliseconds 700
    if ($meanwhile) { & $meanwhile }
    foreach ($path in $paths) {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($path + "`0")
        $process.StandardInput.BaseStream.Write($bytes, 0, $bytes.Length)
    }
    $process.StandardInput.Close()
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $answer = $process.StandardOutput.Read()
    Write-Host "  answered after $($clock.ElapsedMilliseconds) ms"
    if (-not $process.WaitForExit(20000)) { Write-Host '  still being read from after 20 s'; $process.Kill() }
    if ($answer -lt 0) { '' } else { [string][char]$answer }
}

function Check($name, [bool]$ok, $detail) {
    Picture ($name -replace '\W+', '-')
    Write-Host "$(if ($ok) { 'ok    ' } else { 'FAILED' }) $name $detail"
    if (-not $ok) { $script:failed += $name }
}

# For five seconds, unless told otherwise in tenths of one.
function Wait-For([scriptblock]$condition, [int]$tenths = 50) {
    for ($i = 0; $i -lt $tenths -and -not (& $condition); $i++) { Start-Sleep -Milliseconds 100 }
    [bool](& $condition)
}

# A window of another program, which writes down what it was given.
function Window($name, [bool]$takes, $x, $y) {
    $log = Join-Path $work "$name.txt"
    $script = @"
Add-Type -AssemblyName System.Windows.Forms
`$f = [System.Windows.Forms.Form]::new()
`$f.Text = '$name'; `$f.StartPosition = 'Manual'; `$f.TopMost = `$true
`$f.SetBounds($x, $y, 260, 200); `$f.AllowDrop = `$$takes
`$f.Add_DragEnter({ `$_.Effect = 'Copy' })
`$f.Add_DragDrop({ [IO.File]::WriteAllLines('$log', [string[]]`$_.Data.GetData('FileDrop')) })
`$f.Add_Shown({ [IO.File]::WriteAllText('$log.shown', '') })
[System.Windows.Forms.Application]::Run(`$f)
"@
    $encoded = [Convert]::ToBase64String([System.Text.Encoding]::Unicode.GetBytes($script))
    $start = [System.Diagnostics.ProcessStartInfo]::new('powershell', "-STA -NoProfile -EncodedCommand $encoded")
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $process = [System.Diagnostics.Process]::Start($start)
    if (-not (Wait-For { Test-Path "$log.shown" } 300)) { throw "$name didn't open" }
    Start-Sleep -Milliseconds 300
    @{ Log = $log; Process = $process }
}

(New-Object -ComObject Shell.Application).MinimizeAll()
Start-Sleep 1
Picture 'before'

# Nothing is dropped in the middle of the screen: that's where Windows puts its
# own dialogs, and CI's PCs show one at some point.

# The desktop.
$desktop = [Environment]::GetFolderPath('Desktop')
$answer = Drop ($screen.Width * 0.6) ($screen.Height * 0.8) @(File 'on the desktop.txt')
$there = Wait-For { Test-Path "$desktop\on the desktop.txt" }
Check 'desktop' ($answer -eq 'd' -and $there -and -not (Test-Path "$source\on the desktop.txt")) "($answer)"
Remove-Item "$desktop\on the desktop.txt" -ErrorAction Ignore

# A folder open in Explorer.
$folder = (New-Item -ItemType Directory "$work\open folder").FullName
Start-Process explorer.exe "`"$folder`""
$shell = New-Object -ComObject Shell.Application
$find = { $shell.Windows() | Where-Object { $_.Document.Folder.Self.Path -eq $folder } | Select-Object -First 1 }
if (Wait-For { & $find }) {
    $window = [IntPtr](& $find).HWND
    Start-Sleep 1
    [void][Win]::SetWindowPos($window, [IntPtr](-1), 100, 60, 700, 500, 0)
    Start-Sleep 1
    $answer = Drop 560 280 @((File 'one.txt'), (File 'été 2.txt'))
    $there = Wait-For { (Test-Path "$folder\one.txt") -and (Test-Path "$folder\été 2.txt") }
    Check 'folder' ($answer -eq 'd' -and $there -and (Get-Content "$folder\one.txt") -eq 'this is one.txt') "($answer)"

    # A folder goes in whole.
    New-Item -ItemType Directory "$source\a folder\inside" | Out-Null
    [System.IO.File]::WriteAllText("$source\a folder\inside\deep.txt", 'deep')
    $answer = Drop 560 280 @("$source\a folder")
    $there = Wait-For { Test-Path "$folder\a folder\inside\deep.txt" }
    Check 'whole folder' ($answer -eq 'd' -and $there) "($answer)"

    # It shows another folder by the time they've arrived.
    $answer = Drop 560 280 @(File 'moved on.txt') { (& $find).Navigate($work); Start-Sleep 2 }
    Check 'other folder' ($answer -eq 'c' -and (Test-Path "$source\moved on.txt")) "($answer)"
    $shell.Windows() | ForEach-Object { $_.Quit() }
} else { Check 'folder' $false 'Explorer opened no window' }

# Programs.
$takes = Window 'takes' $true 40 40
$answer = Drop 170 160 @((File 'a.txt'), (File 'b.txt'))
$there = Wait-For { Test-Path $takes.Log }
Check 'program' ($answer -eq 'd' -and $there -and (Get-Content $takes.Log).Count -eq 2) "($answer)"

$answer = Drop 170 160 @()
Check 'nothing' ($answer -eq '') "($answer)"

$refuses = Window 'refuses' $false 400 40
$answer = Drop 530 160 @(File 'c.txt')
Check 'program without files' ($answer -eq 'r' -and (Test-Path "$source\c.txt")) "($answer)"

$script:covers = $null
$answer = Drop 170 160 @(File 'd.txt') { $script:covers = Window 'covers' $true 60 60 }
Check 'covered since' ($answer -eq 'c' -and -not (Test-Path $script:covers.Log)) "($answer)"

$takes, $refuses, $script:covers | ForEach-Object { Stop-Process -Id $_.Process.Id -ErrorAction Ignore }
Remove-Item -Recurse -Force $work -ErrorAction Ignore
if ($failed) { throw "failed: $($failed -join ', ')" }
