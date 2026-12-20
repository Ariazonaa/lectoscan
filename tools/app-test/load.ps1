# Load test of a test build without the debug port (e.g. in Windows Sandbox, see README.md): drives
# the main window through UI Automation. Each cycle scans the next sheet count from the test scanner
# (LECTOSCAN_FAKE_REFILL) and saves the pages as PDF; every -Reopen cycles the main window is closed
# (as with its X button) and opened again by starting the program a second time (single instance);
# every -Measure cycles the private memory of the app and its WebView2 processes goes into
# memory.csv. Afterwards the window is closed and, after -IdleSeconds in the tray, measured once
# more; then the pages in the PDFs (/Count) are checked against the pages scanned.
#
#   powershell -ExecutionPolicy Bypass -File load.ps1 -Exe <lectoscan-app.exe> -Pages <jpeg folder>
#       -Work <folder> [-Cycles 200] [-Reopen 5] [-Measure 20] [-Sheets 1,2,3,4,5]
#       [-IdleSeconds 120] [-NoOcr] [-ThenOcrOff] [-Stop]
#
# <Work> gets the app folder (APPDATA with a made-up identity and settings.json: PDFs into
# <Work>\pdfs, no autostart, no update check, German texts), memory.csv, cycles.csv and load.log.
# -NoOcr starts with text recognition off; -ThenOcrOff afterwards opens the window again,
# switches text recognition off there (the same process), closes it and measures once more after
# -IdleSeconds ("idle-ocr-off"). -Stop ends the app at the end.
# Runs in Windows PowerShell 5.1 (the sandbox has no pwsh). Never on someone's working desktop:
# the window keeps opening and takes the focus.
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Pages,
    [Parameter(Mandatory)][string]$Work,
    [int]$Cycles = 200,
    [int]$Reopen = 5,
    [int]$Measure = 20,
    [int[]]$Sheets = @(1, 2, 3, 4, 5),
    [int]$IdleSeconds = 120,
    [switch]$NoOcr,
    [switch]$ThenOcrOff,
    [switch]$Stop
)
$ErrorActionPreference = 'Stop'
# numbers with a dot in the CSV files and the log, whatever the system language
[System.Threading.Thread]::CurrentThread.CurrentCulture = [System.Globalization.CultureInfo]::InvariantCulture

# the window's texts (settings.json below sets "language": "de")
$TxtScan = 'Scannen'
$TxtAdd = "Anf$([char]0xFC)gen" # kept ASCII: Windows PowerShell reads scripts without BOM as ANSI
$TxtSave = 'Als PDF speichern'
$TxtSaved = 'Gespeichert'
$TxtOcr = 'Text erkennen'
$ThumbPattern = '^Seite \d+ anzeigen$'

New-Item -ItemType Directory -Force -Path $Work | Out-Null
$appData = Join-Path $Work 'appdata'
$pdfDir = Join-Path $Work 'pdfs'
$log = Join-Path $Work 'load.log'
$memCsv = Join-Path $Work 'memory.csv'
$cycCsv = Join-Path $Work 'cycles.csv'
# appends a line; someone reading the file (e.g. through the sandbox's mapped folder) may hold it
# for a moment
function Add-Line([string]$path, [string]$line) {
    for ($i = 0; $i -lt 40; $i++) {
        try { Add-Content -Path $path -Value $line -Encoding utf8 -ErrorAction Stop; return } catch { Start-Sleep -Milliseconds 250 }
    }
    Write-Host "could not write to $path"
}
function Log([string]$t) {
    $line = '[{0:HH:mm:ss}] {1}' -f (Get-Date), $t
    Write-Host $line
    Add-Line $log $line
}

# ---------- app folder and environment ----------

$dir = Join-Path $appData 'Lectoscan'
New-Item -ItemType Directory -Force -Path $dir, $pdfDir | Out-Null
# a made-up identity (locally administered MAC), so the app starts paired
@'
{
  "host_id": "0123456789abcdef",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "00000000000000000000000000000001"}},
    {"sub": "0x0610", "request": {"prof_id": "00000000000000000000000000000002"}}
  ]
}
'@ | Set-Content -Path (Join-Path $dir 'identity.json') -Encoding ascii
[ordered]@{
    folder       = $pdfDir
    autostart    = $false
    update_check = $false
    language     = 'de'
    ocr          = -not $NoOcr
} | ConvertTo-Json | ForEach-Object {
    # without a byte order mark (Set-Content -Encoding utf8 writes one in Windows PowerShell)
    [System.IO.File]::WriteAllText((Join-Path $dir 'settings.json'), $_, (New-Object System.Text.UTF8Encoding $false))
}

$env:APPDATA = $appData
$env:LECTOSCAN_FAKE = '1'
$env:LECTOSCAN_FAKE_PAIRED = '1'
$env:LECTOSCAN_FAKE_IMAGES = $Pages
$env:LECTOSCAN_FAKE_REFILL = ($Sheets -join ',')
if (-not $env:WEBVIEW2_BROWSER_EXECUTABLE_FOLDER) {
    # Windows Sandbox: WebView2 is there only as a folder, not registered
    $wv = Get-ChildItem 'C:\Program Files (x86)\Microsoft\EdgeWebView\Application' -Directory -ErrorAction SilentlyContinue |
        Where-Object Name -Match '^\d+\.' | Sort-Object { [version]$_.Name } | Select-Object -Last 1
    $registered = Test-Path 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    if ($wv -and -not $registered) { $env:WEBVIEW2_BROWSER_EXECUTABLE_FOLDER = $wv.FullName }
}

# ---------- Windows and UI Automation ----------

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing
Add-Type -Namespace LectoLoad -Name Win -MemberDefinition @'
public delegate bool EnumProc(System.IntPtr hwnd, System.IntPtr lparam);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool EnumWindows(EnumProc cb, System.IntPtr lparam);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern uint GetWindowThreadProcessId(System.IntPtr hwnd, out uint pid);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool IsWindowVisible(System.IntPtr hwnd);
[System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
public static extern int GetWindowText(System.IntPtr hwnd, System.Text.StringBuilder text, int max);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool PostMessage(System.IntPtr hwnd, uint msg, System.IntPtr w, System.IntPtr l);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool GetWindowRect(System.IntPtr h, out RECT r);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool PrintWindow(System.IntPtr h, System.IntPtr dc, uint f);
public struct RECT { public int L, T, R, B; }
'@
$A = [System.Windows.Automation.AutomationElement]
$Scope = [System.Windows.Automation.TreeScope]

# the app's visible top-level windows titled "Lectoscan" (the main window)
function Get-MainHandles([int]$id) {
    $found = New-Object System.Collections.Generic.List[System.IntPtr]
    $cb = [LectoLoad.Win+EnumProc] {
        param($h, $l)
        $owner = [uint32]0
        [void][LectoLoad.Win]::GetWindowThreadProcessId($h, [ref]$owner)
        if ($owner -eq $id -and [LectoLoad.Win]::IsWindowVisible($h)) {
            $sb = New-Object System.Text.StringBuilder 256
            [void][LectoLoad.Win]::GetWindowText($h, $sb, 256)
            if ($sb.ToString() -eq 'Lectoscan') { $found.Add($h) }
        }
        $true
    }.GetNewClosure()
    [void][LectoLoad.Win]::EnumWindows($cb, [System.IntPtr]::Zero)
    , $found
}

function Get-Main([int]$id) {
    foreach ($h in (Get-MainHandles $id)) {
        try { return $A::FromHandle($h) } catch { }
    }
    $null
}

function Find-Named($root, [string]$name) {
    $c = New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, $name)
    $root.FindFirst($Scope::Descendants, $c)
}

function Find-Enabled([int]$id, [string]$name) {
    $w = Get-Main $id
    if (-not $w) { return $null }
    $e = Find-Named $w $name
    if ($e -and $e.Current.IsEnabled) { return $e }
    $null
}

function Count-Thumbs($root) {
    $c = New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
    @($root.FindAll($Scope::Descendants, $c) | Where-Object { $_.Current.Name -match $ThumbPattern }).Count
}

function Shot([int]$id, [string]$file) {
    foreach ($h in (Get-MainHandles $id)) {
        $r = New-Object LectoLoad.Win+RECT
        [void][LectoLoad.Win]::GetWindowRect($h, [ref]$r)
        $wd = $r.R - $r.L; $ht = $r.B - $r.T
        if ($wd -le 0 -or $ht -le 0) { continue }
        $bmp = New-Object System.Drawing.Bitmap $wd, $ht
        $g = [System.Drawing.Graphics]::FromImage($bmp); $dc = $g.GetHdc()
        [void][LectoLoad.Win]::PrintWindow($h, $dc, 2); $g.ReleaseHdc($dc)
        $bmp.Save((Join-Path $Work $file)); $g.Dispose(); $bmp.Dispose()
        Log "screenshot $file"
        return
    }
}

# waits until $cond returns something truthy and returns it; on timeout a screenshot and an error
function Wait-For([string]$what, [int]$seconds, [scriptblock]$cond) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        try { $r = & $cond; if ($r) { return $r } } catch { }
        Start-Sleep -Milliseconds 150
    }
    Shot $script:appId ('timeout-{0:HHmmss}.png' -f (Get-Date))
    throw "timeout ($seconds s): $what"
}

function Invoke-Element($e) {
    $e.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}

# ---------- memory ----------

# private memory of the app and all its descendants (the WebView2 processes hang below it)
function Get-Memory([int]$id) {
    $all = @(Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, PrivatePageCount)
    $tree = @{}
    $todo = New-Object System.Collections.Generic.Queue[int]
    $todo.Enqueue($id)
    while ($todo.Count) {
        $p = $todo.Dequeue()
        foreach ($c in $all) {
            if (($c.ProcessId -eq $p -or $c.ParentProcessId -eq $p) -and -not $tree.ContainsKey([int]$c.ProcessId)) {
                $tree[[int]$c.ProcessId] = $c
                if ($c.ProcessId -ne $p) { $todo.Enqueue([int]$c.ProcessId) }
            }
        }
    }
    $app = 0; $web = 0
    foreach ($c in $tree.Values) {
        if ($c.ProcessId -eq $id) { $app += $c.PrivatePageCount } else { $web += $c.PrivatePageCount }
    }
    [pscustomobject]@{
        app       = [math]::Round($app / 1MB, 1)
        webview   = [math]::Round($web / 1MB, 1)
        total     = [math]::Round(($app + $web) / 1MB, 1)
        processes = $tree.Count
    }
}

function Write-Memory([string]$at) {
    $m = Get-Memory $script:appId
    if (-not (Test-Path $memCsv)) { 'at,app_mb,webview_mb,total_mb,processes,pages,seconds' | Set-Content $memCsv -Encoding ascii }
    $secs = [int]((Get-Date) - $script:started).TotalSeconds
    Add-Line $memCsv "$at,$($m.app),$($m.webview),$($m.total),$($m.processes),$($script:pagesScanned),$secs"
    Log ("memory {0}: app {1} MB, WebView2 {2} MB ({3} processes)" -f $at, $m.app, $m.webview, $m.processes)
    $m
}

# ---------- window ----------

function Close-Main {
    foreach ($h in (Get-MainHandles $script:appId)) {
        # WM_CLOSE, as the X button sends it
        [void][LectoLoad.Win]::PostMessage($h, 0x10, [System.IntPtr]::Zero, [System.IntPtr]::Zero)
    }
    [void](Wait-For 'main window closed' 20 { (Get-MainHandles $script:appId).Count -eq 0 })
}

function Open-Main {
    Start-Sleep -Milliseconds 300
    # a second start hands over to the running app, which opens its main window
    Start-Process -FilePath $Exe | Out-Null
    [void](Wait-For 'main window ready' 60 { Find-Enabled $script:appId $TxtScan })
}

# ---------- run ----------

if (Get-Process lectoscan-app -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq (Resolve-Path $Exe).Path }) {
    throw "$Exe is already running"
}
'cycle,sheets,expected,shown,pdf' | Set-Content $cycCsv -Encoding utf8
$script:started = Get-Date
$script:pagesScanned = 0
$script:appId = (Start-Process -FilePath $Exe -PassThru).Id
$failed = $null
try {
    Log "started $Exe (pid $($script:appId)), text recognition $(if ($NoOcr) { 'off' } else { 'on' })"
    [void](Wait-For 'main window ready' 120 { Find-Enabled $script:appId $TxtScan })
    [void](Write-Memory 0)
    $reopened = 0
    for ($c = 1; $c -le $Cycles; $c++) {
        if ($c -gt 1 -and ($c - 1) % $Reopen -eq 0) {
            Close-Main
            Open-Main
            $reopened++
        }
        # (PowerShell names ignore case: not $sheets, that is the parameter)
        $n = $Sheets[($c - 1) % $Sheets.Count]
        $expected = 2 * $n
        Invoke-Element (Wait-For 'scan button' 60 { Find-Enabled $script:appId $TxtScan })
        # scan finished: the add button instead of the scan button, saving possible
        [void](Wait-For "scan of $n sheets" 120 {
                (Find-Enabled $script:appId $TxtAdd) -and (Find-Enabled $script:appId $TxtSave) })
        $shown = 0
        try { $shown = Wait-For "$expected pages shown" 10 { $n = Count-Thumbs (Get-Main $script:appId); if ($n -ge $expected) { $n } } }
        catch { $shown = Count-Thumbs (Get-Main $script:appId); Log "cycle ${c}: $shown pages shown, $expected expected" }
        $script:pagesScanned += $shown
        Invoke-Element (Find-Enabled $script:appId $TxtSave)
        $pdf = Wait-For 'saved' 180 {
            $w = Get-Main $script:appId
            if ($w -and (Find-Named $w $TxtSaved) -and (Find-Enabled $script:appId $TxtScan)) {
                $c2 = New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)
                $p = $w.FindAll($Scope::Descendants, $c2) | Where-Object { $_.Current.Name -match '\.pdf$' } | Select-Object -First 1
                if ($p) { $p.Current.Name }
            }
        }
        Add-Line $cycCsv "$c,$n,$expected,$shown,`"$pdf`""
        if ($c % $Measure -eq 0) { [void](Write-Memory $c) }
    }
    Log "$Cycles cycles, $($script:pagesScanned) pages, window reopened $reopened times, $([int]((Get-Date) - $script:started).TotalSeconds) s"

    Close-Main
    Log "window closed, waiting $IdleSeconds s in the tray"
    [void](Write-Memory 'closed')
    Start-Sleep -Seconds $IdleSeconds
    [void](Write-Memory 'idle')

    if ($ThenOcrOff) {
        # the same process: text recognition off in the main window, closed again, idle again
        Open-Main
        # the switch, not its label of the same name
        $box = Wait-For 'text recognition switch' 20 {
            $cond = New-Object System.Windows.Automation.AndCondition(
                (New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, $TxtOcr)),
                (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, [System.Windows.Automation.ControlType]::CheckBox)))
            (Get-Main $script:appId).FindFirst($Scope::Descendants, $cond)
        }
        $toggle = $box.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
        if ($toggle.Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) { $toggle.Toggle() }
        Start-Sleep -Seconds 2
        $s = Get-Content (Join-Path $dir 'settings.json') -Raw | ConvertFrom-Json
        Log "text recognition switched off in the window: settings.json ocr = $($s.ocr)"
        Close-Main
        Start-Sleep -Seconds $IdleSeconds
        [void](Write-Memory 'idle-ocr-off')
    }
} catch {
    $failed = $_.Exception.Message
    Log "ERROR: $failed"
}

# ---------- pages in the PDFs ----------

$files = @(Get-ChildItem $pdfDir -Filter *.pdf)
$inPdfs = 0; $withText = 0; $bad = @()
foreach ($f in $files) {
    $t = [System.Text.Encoding]::GetEncoding(28591).GetString([System.IO.File]::ReadAllBytes($f.FullName))
    $m = [regex]::Match($t, '/Type /Pages /Kids \[[^\]]*\] /Count (\d+)')
    if ($m.Success) { $inPdfs += [int]$m.Groups[1].Value } else { $bad += $f.Name }
    # invisible text layer of the text recognition, one per page with text
    $withText += ([regex]::Matches($t, 'BT 3 Tr')).Count
}
$rows = @(Import-Csv $cycCsv)
$expectedSum = ($rows | Measure-Object expected -Sum).Sum
$shownSum = ($rows | Measure-Object shown -Sum).Sum
$distinct = @($rows | Select-Object -ExpandProperty pdf -Unique).Count
Log ("PDFs: {0} files ({1} distinct names reported), {2} pages in them, {3} shown, {4} scanned by the test scanner, {5} pages with a text layer" -f
    $files.Count, $distinct, $inPdfs, $shownSum, $expectedSum, $withText)
if ($bad) { Log "PDFs without a page count: $($bad -join ', ')" }
$ok = -not $failed -and $inPdfs -eq $expectedSum -and $shownSum -eq $expectedSum -and $files.Count -eq $rows.Count -and -not $bad
Log $(if ($ok) { 'RESULT ok: no page lost or twice' } else { 'RESULT FAILED' })

if ($Stop) {
    Stop-Process -Id $script:appId -Force -ErrorAction SilentlyContinue
    Log 'app stopped'
}
if (-not $ok) { exit 1 }
