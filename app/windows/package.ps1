# Makes the installer from the built app (flutter build windows --release).
#
#   app\windows\package.ps1 <version> <folder for it>
#
# Needs NSIS 3.
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = 'Stop'
$from = (Resolve-Path "$PSScriptRoot\..\build\windows\x64\runner\Release").Path
$folder = (New-Item -ItemType Directory -Force $Out).FullName
$makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
if (-not $makensis) { $makensis = "${env:ProgramFiles(x86)}\NSIS\makensis.exe" }
if (-not (Test-Path $makensis)) { throw 'NSIS 3 is needed: https://nsis.sourceforge.io' }

$setup = "$folder\hawk-app-$Version-windows-x64-setup.exe"
& $makensis -V2 "-DVERSION=$Version" "-DFROM=$from" "-DOUT=$setup" "$PSScriptRoot\installer.nsi"
if ($LASTEXITCODE) { throw "makensis ended with $LASTEXITCODE" }
Get-Item $setup
