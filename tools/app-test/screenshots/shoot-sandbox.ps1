# Takes the README screenshots (docs/screenshots) in Windows Sandbox, so no test window opens on
# the PC's desktop (shoot.sh does the same with the debug port on a free PC). Copies the test
# build, the test pages and this folder into a staging folder, starts one sandbox with it mapped
# as C:\lecto (networking off), lets sandbox-shots.ps1 run there, waits for it, and copies the
# pictures and shots.log to <Out>. The sandbox shuts itself down at the end.
#
#   pwsh -File shoot-sandbox.ps1 -Exe <lectoscan-app.exe> -Pages <jpeg folder> -Out <folder>
#       [-Langs de,en] [-Stage <folder>] [-TimeoutMinutes 20] [-Demo]
#
# <lectoscan-app.exe>: test build with `--features fake` and its own identifier (see ../README.md);
# <jpeg folder>: p01.jpg .. p08.jpg from `cargo run -p lectoscan-cli --example test-pages -- scans`.
#
# The PC's text recognition files (C:\Windows\OCR\<lang>\MsOcrRes.orp) go along into the
# sandbox, which has none: the main window shows the fields read from the letter.
#
# -Demo records the frames of the demo animation instead (demo-frames.ps1, in English): <Out>
# then gets frames\ (PNG, frames.csv, marks.csv), demo.log, demo.pdf and app.log. Turn the
# frames into the animation with demo-assemble.py (see ../README.md).
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Pages,
    [Parameter(Mandatory)][string]$Out,
    [string[]]$Langs = @('de', 'en'),
    [string]$Stage = (Join-Path ([System.IO.Path]::GetTempPath()) 'lecto-shots-sandbox'),
    [int]$TimeoutMinutes = 20,
    [switch]$Demo
)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$sandboxNames = 'WindowsSandboxRemoteSession', 'WindowsSandboxClient', 'WindowsSandbox'

# one sandbox at a time: Windows runs only one
if (Get-Process -Name $sandboxNames -ErrorAction SilentlyContinue) {
    throw 'a Windows Sandbox is already running; close it first'
}

Remove-Item -Recurse -Force $Stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path "$Stage\app", "$Stage\pages", "$Stage\tools", "$Stage\out" | Out-Null
Copy-Item $Exe "$Stage\app\lectoscan-app.exe"
Copy-Item (Join-Path $Pages '*.jpg') "$Stage\pages"
Copy-Item (Join-Path $here '*') "$Stage\tools"
$langList = ($Langs | ForEach-Object { "'$_'" }) -join ','
$maps = ''
# the sandbox has no text recognition: the PC's language files go along (the fields read from
# the letter in the main window, the searchable PDF of the demo)
foreach ($orp in Get-ChildItem "$env:WINDIR\OCR\*\MsOcrRes.orp" -ErrorAction SilentlyContinue) {
    $lang = Split-Path -Leaf (Split-Path -Parent $orp.FullName)
    New-Item -ItemType Directory -Force -Path "$Stage\ocr\$lang" | Out-Null
    Copy-Item $orp.FullName "$Stage\ocr\$lang\"
}
$run = "C:\lecto\tools\sandbox-shots.ps1 -Exe C:\lecto\app\lectoscan-app.exe -Pages C:\lecto\pages -Out C:\lecto\out -Ocr C:\lecto\ocr -Langs $langList -Shutdown"
if ($Demo) {
    $run = 'C:\lecto\tools\demo-frames.ps1 -Exe C:\lecto\app\lectoscan-app.exe -Pages C:\lecto\pages -Out C:\lecto\out -Ocr C:\lecto\ocr -Shutdown'
    # the PDF is shown in Edge, which the sandbox may lack: the PC's Edge program folder goes
    # along read-only as C:\edge (newer Edge keeps msedge.exe in EdgeCore\<version>)
    $edgeExe = @("${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe") +
        @(Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft\EdgeCore\*\msedge.exe" -ErrorAction SilentlyContinue |
            Sort-Object { [version](Split-Path -Leaf $_.DirectoryName) } -Descending | ForEach-Object FullName) |
        Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $edgeExe) { throw 'no msedge.exe on this PC for the demo' }
    $maps += @"
    <MappedFolder>
      <HostFolder>$(Split-Path -Parent $edgeExe)</HostFolder>
      <SandboxFolder>C:\edge</SandboxFolder>
      <ReadOnly>true</ReadOnly>
    </MappedFolder>
"@
}

$wsb = @"
<Configuration>
  <Networking>Disable</Networking>
  <MemoryInMB>4096</MemoryInMB>
  <MappedFolders>
    <MappedFolder>
      <HostFolder>$Stage</HostFolder>
      <SandboxFolder>C:\lecto</SandboxFolder>
      <ReadOnly>false</ReadOnly>
    </MappedFolder>
$maps  </MappedFolders>
  <LogonCommand>
    <Command>powershell -WindowStyle Hidden -ExecutionPolicy Bypass -Command "&amp; $run"</Command>
  </LogonCommand>
</Configuration>
"@
$wsbFile = Join-Path $Stage 'shots.wsb'
Set-Content -Path $wsbFile -Value $wsb -Encoding utf8
Start-Process -FilePath "$env:WINDIR\System32\WindowsSandbox.exe" -ArgumentList "`"$wsbFile`""
Write-Host "sandbox started, waiting for $Stage\out\done.txt"

$end = (Get-Date).AddMinutes($TimeoutMinutes)
while (-not (Test-Path "$Stage\out\done.txt") -and (Get-Date) -lt $end) { Start-Sleep -Seconds 5 }
$result = if (Test-Path "$Stage\out\done.txt") { (Get-Content "$Stage\out\done.txt" -Raw).Trim() } else { 'timeout' }

# the sandbox shuts down by itself; end it if it does not within a minute
$stopAt = (Get-Date).AddSeconds(60)
while ((Get-Process -Name $sandboxNames -ErrorAction SilentlyContinue) -and (Get-Date) -lt $stopAt) { Start-Sleep -Seconds 2 }
Get-Process -Name $sandboxNames -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue

New-Item -ItemType Directory -Force -Path $Out | Out-Null
Copy-Item "$Stage\out\*" $Out -Recurse -Force
Write-Host "result: $result"
Get-ChildItem $Out | Format-Table Name, Length -AutoSize | Out-String | Write-Host
Remove-Item -Recurse -Force $Stage -ErrorAction SilentlyContinue
if ($result -ne 'ok') { exit 1 }
