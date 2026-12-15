# Takes the README screenshots (docs/screenshots) in Windows Sandbox, so no test window opens on
# the PC's desktop (shoot.sh does the same with the debug port on a free PC). Copies the test
# build, the test pages and this folder into a staging folder, starts one sandbox with it mapped
# as C:\onyx (networking off), lets sandbox-shots.ps1 run there, waits for it, and copies the
# pictures and shots.log to <Out>. The sandbox shuts itself down at the end.
#
#   pwsh -File shoot-sandbox.ps1 -Exe <onyxscan-app.exe> -Pages <jpeg folder> -Out <folder>
#       [-Langs de,en] [-Stage <folder>] [-TimeoutMinutes 20]
#
# <onyxscan-app.exe>: test build with `--features fake` and its own identifier (see ../README.md);
# <jpeg folder>: p01.jpg .. p08.jpg from `cargo run -p onyxscan-cli --example test-pages -- scans`.
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Pages,
    [Parameter(Mandatory)][string]$Out,
    [string[]]$Langs = @('de', 'en'),
    [string]$Stage = (Join-Path ([System.IO.Path]::GetTempPath()) 'onyx-shots-sandbox'),
    [int]$TimeoutMinutes = 20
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
Copy-Item $Exe "$Stage\app\onyxscan-app.exe"
Copy-Item (Join-Path $Pages '*.jpg') "$Stage\pages"
Copy-Item (Join-Path $here '*') "$Stage\tools"

$langList = ($Langs | ForEach-Object { "'$_'" }) -join ','
$wsb = @"
<Configuration>
  <Networking>Disable</Networking>
  <MemoryInMB>4096</MemoryInMB>
  <MappedFolders>
    <MappedFolder>
      <HostFolder>$Stage</HostFolder>
      <SandboxFolder>C:\onyx</SandboxFolder>
      <ReadOnly>false</ReadOnly>
    </MappedFolder>
  </MappedFolders>
  <LogonCommand>
    <Command>powershell -WindowStyle Hidden -ExecutionPolicy Bypass -Command "&amp; C:\onyx\tools\sandbox-shots.ps1 -Exe C:\onyx\app\onyxscan-app.exe -Pages C:\onyx\pages -Out C:\onyx\out -Langs $langList -Shutdown"</Command>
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
