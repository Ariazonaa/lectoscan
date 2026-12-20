# Schneidet nur den Verkehr mit dem Scanner mit (Windows pktmon). Braucht Adminrechte.
# Ergebnis: captures/<yyyyMMdd-HHmm>-<Name>/scan.pcapng, status.txt = LAEUFT | FERTIG | FEHLER: ...
# Stoppt, sobald im Ordner eine Datei "stop" liegt oder die Zeit abgelaufen ist.
#Requires -RunAsAdministrator
param(
    [string]$Name = 'mitschnitt',
    [int]$Minutes = 20,
    # Scanner address: parameter, else captures/scanner.json (written by `lectoscan find`)
    [string]$Scanner = (Get-Content (Join-Path $PSScriptRoot '..\..\captures\scanner.json') -ErrorAction Stop | ConvertFrom-Json).ip
)
$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..\..')
$dir = Join-Path $root ("captures\{0}-{1}" -f (Get-Date -Format 'yyyyMMdd-HHmm'), $Name)
New-Item -ItemType Directory -Force $dir | Out-Null
$etl = Join-Path $dir 'scan.etl'
$pcap = Join-Path $dir 'scan.pcapng'
$status = Join-Path $dir 'status.txt'
$stop = Join-Path $dir 'stop'

$failed = $false
$started = $false
$filterSet = $false
try {
    $existing = pktmon filter list | Out-String
    if ($existing -match '(?m)^\s*\d+\s') { throw 'Es gibt schon pktmon-Filter, nichts angefasst.' }
    pktmon filter add Lectoscan -i $Scanner | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "pktmon filter add: Fehler $LASTEXITCODE" }
    $filterSet = $true
    # Alle Komponenten: Mit --comp nics sieht pktmon hier nur die VPN-Tunnel, nicht die Ethernet-Karte.
    # Doppelte Pakete entfernt die Auswertung (lectoscan capture analyse).
    pktmon start --capture --pkt-size 0 --file-name $etl --file-size 1024 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "pktmon start: Fehler $LASTEXITCODE" }
    $started = $true
    Set-Content $status 'LAEUFT'
    $end = (Get-Date).AddMinutes($Minutes)
    while (-not (Test-Path $stop) -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 500 }
} catch {
    $failed = $true
    Set-Content $status "FEHLER: $($_.Exception.Message)"
} finally {
    if ($started) { pktmon stop | Out-Null }
    if ($filterSet) { pktmon filter remove | Out-Null }
    if ($started) {
        pktmon etl2pcap $etl --out $pcap | Out-Null
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path $pcap)) {
            # keep the .etl: it can be converted by hand later
            Set-Content $status "FEHLER: pktmon etl2pcap: Fehler $LASTEXITCODE (Rohdaten in $etl)"
        } else {
            Remove-Item $etl -ErrorAction SilentlyContinue
            # an earlier error stays in status.txt
            if (-not $failed) { Set-Content $status 'FERTIG' }
        }
    }
}
