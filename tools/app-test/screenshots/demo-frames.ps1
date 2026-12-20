# Records the frames of the README and website demo animation inside Windows Sandbox: the main
# window waiting, a Scan button press on the "panel" (test scanner), the small window scanning
# and preparing the pages, naming and saving the PDF, then the PDF in Edge with a word found in
# its text layer. Started by shoot-sandbox.ps1 -Demo on the PC; runs in Windows PowerShell 5.1.
#
#   powershell -ExecutionPolicy Bypass -File demo-frames.ps1 -Exe <lectoscan-app.exe>
#       -Pages <jpeg folder> -Out <folder> [-Fps 10] [-Ocr <folder>] [-Edge <msedge.exe>]
#       [-Name <file name>] [-Find <word>] [-Shutdown]
#
# Copies the visible frame of the main window (title bar included) from the screen -Fps times a
# second into <Out>\frames (f00001.png ...; frames.csv: number, milliseconds), and writes
# marks.csv (what happened when, on the same clock, plus the small window's place in the
# frame) for demo-assemble.py. -Ocr: a folder holding <lang>\MsOcrRes.orp copied from a PC
# (the sandbox has no text recognition of its own); without it the pages are neither turned nor
# searchable. -Edge: msedge.exe (default: the sandbox's own, else C:\edge\msedge.exe, which
# shoot-sandbox.ps1 -Demo maps from the PC). Only made-up data: the test pages, a made-up
# identity, folders below C:\Scans.
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Pages,
    [Parameter(Mandatory)][string]$Out,
    [int]$Fps = 10,
    [string]$Ocr = '',
    [string]$Name = 'Invoice Musterwerke',
    [string]$Find = 'Musterwerke',
    [string]$Edge = '',
    [switch]$Shutdown
)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$log = Join-Path $Out 'demo.log'
$utf8 = New-Object System.Text.UTF8Encoding $false
$script:failed = $false
function Log([string]$t) {
    $line = '[{0:HH:mm:ss}] {1}' -f (Get-Date), $t
    Write-Host $line
    for ($i = 0; $i -lt 40; $i++) {
        try { [System.IO.File]::AppendAllText($log, $line + "`r`n", $utf8); return } catch { Start-Sleep -Milliseconds 250 }
    }
}

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -Namespace LectoDemo -Name Win -MemberDefinition @'
public delegate bool EnumProc(System.IntPtr hwnd, System.IntPtr lparam);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool SetProcessDPIAware();
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool EnumWindows(EnumProc cb, System.IntPtr lparam);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern uint GetWindowThreadProcessId(System.IntPtr hwnd, out uint pid);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool IsWindowVisible(System.IntPtr hwnd);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool GetClientRect(System.IntPtr h, out RECT r);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool GetWindowRect(System.IntPtr h, out RECT r);
[System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
public static extern int GetWindowText(System.IntPtr h, System.Text.StringBuilder s, int max);
[System.Runtime.InteropServices.DllImport("dwmapi.dll")]
public static extern int DwmGetWindowAttribute(System.IntPtr h, int attr, out RECT r, int size);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool SetWindowPos(System.IntPtr h, System.IntPtr after, int x, int y, int cx, int cy, uint flags);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool SetForegroundWindow(System.IntPtr h);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern void keybd_event(byte vk, byte scan, uint flags, System.UIntPtr extra);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool SetCursorPos(int x, int y);
[System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
public static extern bool SystemParametersInfo(uint action, uint param, string value, uint flags);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool SetSysColors(int n, int[] elements, int[] colors);
public struct RECT { public int L, T, R, B; }
'@
[void][LectoDemo.Win]::SetProcessDPIAware()

# Windows Sandbox: WebView2 is there only as a folder, not registered
if (-not $env:WEBVIEW2_BROWSER_EXECUTABLE_FOLDER) {
    $wv = Get-ChildItem 'C:\Program Files (x86)\Microsoft\EdgeWebView\Application' -Directory -ErrorAction SilentlyContinue |
        Where-Object Name -Match '^\d+\.' | Sort-Object { [version]$_.Name } | Select-Object -Last 1
    $registered = Test-Path 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    if ($wv -and -not $registered) { $env:WEBVIEW2_BROWSER_EXECUTABLE_FOLDER = $wv.FullName }
}

# ---------- the sandbox's desktop ----------

# a black desktop (it shows at the windows' rounded corners)
[void][LectoDemo.Win]::SystemParametersInfo(0x0014, 0, '', 3)
[void][LectoDemo.Win]::SetSysColors(1, [int[]]@(1), [int[]]@(0))

# text recognition: the PC's language files (the sandbox has none and cannot download them)
Log 'setting up the sandbox'
if ($Ocr -and (Test-Path $Ocr)) {
    & takeown.exe /f C:\Windows\OCR /a | Out-Null
    & icacls.exe C:\Windows\OCR /grant '*S-1-5-32-544:(OI)(CI)F' | Out-Null
    foreach ($d in Get-ChildItem $Ocr -Directory) {
        try {
            New-Item -ItemType Directory -Force -Path "C:\Windows\OCR\$($d.Name)" | Out-Null
            Copy-Item (Join-Path $d.FullName 'MsOcrRes.orp') "C:\Windows\OCR\$($d.Name)\" -Force
        } catch { Log "text recognition $($d.Name): $($_.Exception.Message)"; $script:failed = $true }
    }
    try {
        $langs = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]::AvailableRecognizerLanguages | ForEach-Object { $_.LanguageTag }
        Log ("text recognition: {0}" -f ($langs -join ', '))
    } catch { Log "text recognition: not listed ($($_.Exception.Message))" }
} else {
    Log 'text recognition: none (no -Ocr folder)'
}

# Edge for the PDF: no first-run pages, English, no offers
$edgePolicy = 'HKLM:\SOFTWARE\Policies\Microsoft\Edge'
New-Item -Force -Path $edgePolicy | Out-Null
$dwords = @{
    HideFirstRunExperience = 1; DefaultBrowserSettingEnabled = 0; BrowserSignin = 0; AutoImportAtFirstRun = 4
    ShowPDFDefaultRecommendationsEnabled = 0; ShowAcrobatSubscriptionButton = 0; HubsSidebarEnabled = 0
    StartupBoostEnabled = 0; PromotionalTabsEnabled = 0; SpotlightExperiencesAndRecommendationsEnabled = 0
    UserFeedbackAllowed = 0; PersonalizationReportingEnabled = 0; ShowRecommendationsEnabled = 0
    EdgeCollectionsEnabled = 0; CopilotPageContext = 0; Microsoft365CopilotChatIconEnabled = 0
}
foreach ($k in $dwords.Keys) { New-ItemProperty -Force -Path $edgePolicy -Name $k -PropertyType DWord -Value $dwords[$k] | Out-Null }
New-ItemProperty -Force -Path $edgePolicy -Name ApplicationLocaleValue -PropertyType String -Value 'en-US' | Out-Null

# ---------- control folder ----------

$script:seq = 0
function Send-Control([string]$line, [int]$ms = 8000) {
    $script:seq++
    $id = 'c{0:d5}' -f $script:seq
    $tmp = Join-Path $script:ctl "$id.tmp"
    [System.IO.File]::WriteAllText($tmp, $line, $utf8)
    Move-Item $tmp (Join-Path $script:ctl "$id.cmd")
    $done = Join-Path $script:ctl "$id.done"
    $end = (Get-Date).AddMilliseconds($ms)
    while ((Get-Date) -lt $end) {
        if (Test-Path $done) {
            $a = [System.IO.File]::ReadAllText($done, $utf8)
            Remove-Item $done -ErrorAction SilentlyContinue
            return $a
        }
        Start-Sleep -Milliseconds 30
    }
    $cmd = Join-Path $script:ctl "$id.cmd"
    if (Test-Path $cmd) { Remove-Item $cmd -ErrorAction SilentlyContinue }
    $null
}

function Invoke-Js([string]$window, [string]$js, [int]$ms = 8000) {
    Send-Control ("eval {0} {1}" -f $window, ($js -replace "[`r`n]+", ' ')) $ms
}

function Test-Truthy($a) {
    $a -and -not $a.StartsWith('error:') -and @('false', 'null', '0', '""', 'undefined') -notcontains $a
}

function Wait-Js([string]$window, [string]$js, [int]$ms) {
    $end = (Get-Date).AddMilliseconds($ms)
    while ((Get-Date) -lt $end) {
        if (Test-Truthy (Invoke-Js $window $js 4000)) { return $true }
        Start-Sleep -Milliseconds 100
    }
    Log "TIMEOUT ($window): $js"
    $script:failed = $true
    $false
}

# ---------- windows ----------

function Get-TopWindows([int[]]$ids) {
    $found = New-Object System.Collections.Generic.List[object]
    $cb = [LectoDemo.Win+EnumProc] {
        param($h, $l)
        $owner = [uint32]0
        [void][LectoDemo.Win]::GetWindowThreadProcessId($h, [ref]$owner)
        if ($ids -contains [int]$owner -and [LectoDemo.Win]::IsWindowVisible($h)) {
            $c = New-Object LectoDemo.Win+RECT
            [void][LectoDemo.Win]::GetClientRect($h, [ref]$c)
            $sb = New-Object System.Text.StringBuilder 256
            [void][LectoDemo.Win]::GetWindowText($h, $sb, 256)
            if ($c.R -gt 200 -and $c.B -gt 200) { $found.Add([pscustomobject]@{ Handle = $h; W = $c.R; H = $c.B; Title = $sb.ToString() }) }
        }
        $true
    }.GetNewClosure()
    [void][LectoDemo.Win]::EnumWindows($cb, [System.IntPtr]::Zero)
    , $found
}

function Get-AppWindow([string]$label) {
    $ids = @(Get-Process lectoscan-app -ErrorAction SilentlyContinue | Where-Object Path -eq $script:exePath | ForEach-Object { $_.Id })
    foreach ($w in (Get-TopWindows $ids)) {
        if (($label -eq 'quick') -eq ($w.W -lt 700)) { return $w.Handle }
    }
    $null
}

# the window as it shows: without the invisible resize borders (DWMWA_EXTENDED_FRAME_BOUNDS)
function Get-Frame($h) {
    $r = New-Object LectoDemo.Win+RECT
    [void][LectoDemo.Win]::DwmGetWindowAttribute($h, 9, [ref]$r, 16)
    $r
}

function Set-Foreground($h) {
    # a hidden process may not take the foreground; a key press lets it (VK_MENU down, up)
    [LectoDemo.Win]::keybd_event(0x12, 0, 0, [System.UIntPtr]::Zero)
    [LectoDemo.Win]::keybd_event(0x12, 0, 2, [System.UIntPtr]::Zero)
    [void][LectoDemo.Win]::SetForegroundWindow($h)
}

# ---------- recorder ----------

$sync = [hashtable]::Synchronized(@{ stop = $false; sw = [System.Diagnostics.Stopwatch]::StartNew() })
$marks = New-Object System.Text.StringBuilder
function Mark([string]$name, [string]$extra = '') {
    $ms = $sync.sw.ElapsedMilliseconds
    [void]$marks.AppendLine("$name,$ms,$extra")
    Log "mark $name at $ms ms $extra"
}

function Start-Recorder([int]$x, [int]$y, [int]$w, [int]$h, [string]$dir) {
    $rs = [runspacefactory]::CreateRunspace()
    $rs.Open()
    $rs.SessionStateProxy.SetVariable('sync', $sync)
    $ps = [powershell]::Create()
    $ps.Runspace = $rs
    [void]$ps.AddScript({
        param($x, $y, $w, $h, $dir, $interval)
        Add-Type -AssemblyName System.Drawing
        $times = New-Object System.Text.StringBuilder
        $bmp = New-Object System.Drawing.Bitmap $w, $h, ([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $size = New-Object System.Drawing.Size $w, $h
        $n = 0
        $next = $sync.sw.ElapsedMilliseconds
        while (-not $sync.stop) {
            $t = $sync.sw.ElapsedMilliseconds
            try {
                $g.CopyFromScreen($x, $y, 0, 0, $size)
                $n++
                $bmp.Save((Join-Path $dir ('f{0:d5}.png' -f $n)), [System.Drawing.Imaging.ImageFormat]::Png)
                [void]$times.AppendLine("$n,$t")
            } catch {
                [void]$times.AppendLine("error,$t,$($_.Exception.Message)")
            }
            $next += $interval
            $wait = $next - $sync.sw.ElapsedMilliseconds
            if ($wait -gt 0) { Start-Sleep -Milliseconds $wait } else { $next = $sync.sw.ElapsedMilliseconds }
        }
        [System.IO.File]::WriteAllText((Join-Path $dir 'frames.csv'), $times.ToString())
        $g.Dispose(); $bmp.Dispose()
        $n
    }).AddArgument($x).AddArgument($y).AddArgument($w).AddArgument($h).AddArgument($dir).AddArgument([int](1000 / $Fps))
    @{ ps = $ps; handle = $ps.BeginInvoke() }
}

# ---------- run ----------

$script:exePath = (Resolve-Path $Exe).Path
$work = Join-Path $env:TEMP 'lecto-demo'
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
$dir = Join-Path $work 'Lectoscan'
$script:ctl = Join-Path $Out 'control'
Remove-Item -Recurse -Force $script:ctl -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $dir, $script:ctl, 'C:\Scans\Documents', 'C:\Scans\Receipts', 'C:\Scans\Business cards' | Out-Null

# the English settings of the screenshots, with folders that exist in the sandbox
# and the invoice saved into its folder only (the small window then shows the single path of
# the PDF to open)
$settings = [System.IO.File]::ReadAllText((Join-Path $here 'settings-en.json'), $utf8) -replace 'D:\\\\Scans', 'C:\\Scans'
$settings = $settings -replace ',\s*\{"kind": "folder", "path": "C:\\\\Scans\\\\Archive"\}', ''
[System.IO.File]::WriteAllText((Join-Path $dir 'settings.json'), $settings, $utf8)
# a made-up identity (locally administered MAC), so the app starts paired
$identity = @'
{
  "host_id": "0123456789abcdef",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "00000000000000000000000000000001"}},
    {"sub": "0x0610", "request": {"prof_id": "00000000000000000000000000000002"}}
  ]
}
'@
[System.IO.File]::WriteAllText((Join-Path $dir 'identity.json'), $identity, $utf8)

# The invoice (two sheets with blank backs), at twice the size: 300 dpi as the profile says, so
# preparing the pages takes as long as with real scans and the small window shows it. Its
# second page lies upside down in the feeder, so the app has one to turn.
$pagesDir = Join-Path $work 'pages'
New-Item -ItemType Directory -Force -Path $pagesDir | Out-Null
foreach ($f in Get-ChildItem (Join-Path $Pages 'p0[1-4].jpg')) {
    $src = [System.Drawing.Image]::FromFile($f.FullName)
    $big = New-Object System.Drawing.Bitmap ($src.Width * 2), ($src.Height * 2), ([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $g = [System.Drawing.Graphics]::FromImage($big)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.DrawImage($src, 0, 0, $big.Width, $big.Height)
    $g.Dispose(); $src.Dispose()
    if ($f.Name -eq 'p03.jpg') { $big.RotateFlip([System.Drawing.RotateFlipType]::Rotate180FlipNone) }
    $big.Save((Join-Path $pagesDir $f.Name), [System.Drawing.Imaging.ImageFormat]::Jpeg)
    $big.Dispose()
}

$env:APPDATA = $work
$env:LECTOSCAN_FAKE = '1'
$env:LECTOSCAN_FAKE_PAIRED = '1'
$env:LECTOSCAN_FAKE_IMAGES = $pagesDir
$env:LECTOSCAN_FAKE_CONTROL = $script:ctl
$env:LECTOSCAN_FAKE_OCR_MISSING = ','
$proc = Start-Process -FilePath $script:exePath -PassThru
Log ("screen {0}, app pid {1}" -f [System.Windows.Forms.Screen]::PrimaryScreen.Bounds, $proc.Id)
$screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
[void][LectoDemo.Win]::SetCursorPos($screen.Right - 1, $screen.Bottom - 1)

[void](Wait-Js 'main' "document.readyState === 'complete'" 60000)
Log ("select: {0}" -f (Invoke-Js 'main' "window.__TAURI__.core.invoke('dev_fake', {action: 'select', n: 0, text: ''}).then(() => 'ok')"))
Log ("connect: {0}" -f (Invoke-Js 'main' "window.__TAURI__.core.invoke('test_connection').then((c) => (ui.conn = c, render(), c.state))" 30000))
Log ("profile: {0}" -f (Invoke-Js 'main' "rewriteProfile().then(() => ui.conn.state)" 30000))
[void](Wait-Js 'main' "ui.conn.state === 'connected'" 30000)
[void](Invoke-Js 'main' "(document.activeElement.blur(), 'ok')")
Start-Sleep -Seconds 2

$main = Get-AppWindow 'main'
$frame = Get-Frame $main
$fw = $frame.R - $frame.L; $fh = $frame.B - $frame.T
Log ("main window frame {0},{1} {2} x {3}" -f $frame.L, $frame.T, $fw, $fh)
if ($frame.L -lt 0 -or $frame.T -lt 0 -or $frame.R -gt $screen.Right -or $frame.B -gt $screen.Bottom) {
    Log 'the main window is not fully on the screen'
    $script:failed = $true
}
$frames = Join-Path $env:TEMP 'lecto-demo-frames'
Remove-Item -Recurse -Force $frames -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $frames | Out-Null
$rec = Start-Recorder $frame.L $frame.T $fw $fh $frames
Mark 'start' "$fw,$fh"
Start-Sleep -Seconds 3

# the Scan button on the panel: the first sheet comes after 1.8 s, the second right after it,
# so the small window shows "Scanning ..." and then, while the last pages are still being
# prepared, "Preparing pages (x of y)"
Log ("slow: {0}" -f (Invoke-Js 'main' "window.__TAURI__.core.invoke('dev_fake', {action: 'slow', n: 1800, text: ''}).then(() => 'ok')"))
Log ("pages: {0}" -f (Invoke-Js 'main' "window.__TAURI__.core.invoke('dev_fake', {action: 'pages', n: 2, text: ''}).then(() => 'ok')"))
Mark 'button'
Log ("button: {0}" -f (Invoke-Js 'main' "window.__TAURI__.core.invoke('dev_fake', {action: 'button', n: 0, text: ''}).then(() => 'ok')"))
$end = (Get-Date).AddSeconds(20)
$quick = $null
while (-not $quick -and (Get-Date) -lt $end) { $quick = Get-AppWindow 'quick'; if (-not $quick) { Start-Sleep -Milliseconds 50 } }
if ($quick) {
    $q = Get-Frame $quick
    Mark 'quick' ("{0},{1},{2},{3}" -f ($q.L - $frame.L), ($q.T - $frame.T), ($q.R - $q.L), ($q.B - $q.T))
} else { Log 'the small window did not open'; $script:failed = $true }
[void](Wait-Js 'quick' "document.getElementById('waitText').textContent !== ''" 15000)
Mark 'scanning'
Log ("fast: {0}" -f (Invoke-Js 'main' "window.__TAURI__.core.invoke('dev_fake', {action: 'slow', n: 0, text: ''}).then(() => 'ok')"))
if (Wait-Js 'quick' "document.getElementById('waitText').textContent.startsWith('Preparing') || !document.getElementById('open').hidden" 30000) {
    Mark 'preparing'
}
[void](Wait-Js 'quick' "!document.getElementById('open').hidden && document.querySelectorAll('#sheets img').length > 0 && [...document.images].every((i) => i.complete)" 120000)
Mark 'pages' (Invoke-Js 'quick' "document.getElementById('head').textContent + ' / ' + document.getElementById('blank').textContent")
Start-Sleep -Milliseconds 3000

# the name, typed
Mark 'typing'
for ($i = 1; $i -le $Name.Length; $i++) {
    $part = $Name.Substring(0, $i) | ConvertTo-Json
    [void](Invoke-Js 'quick' "(() => { const n = document.getElementById('name'); n.focus(); n.value = $part; return 'ok'; })()")
    Start-Sleep -Milliseconds 40
}
Mark 'typed'
Start-Sleep -Milliseconds 900
Mark 'save'
[void](Invoke-Js 'quick' "(document.getElementById('save').click(), 'ok')")
[void](Wait-Js 'quick' "!document.getElementById('done').hidden" 120000)
$pdf = (Invoke-Js 'quick' "document.getElementById('doneText').textContent") | ConvertFrom-Json
Mark 'saved' $pdf
Start-Sleep -Milliseconds 2500

# close the small window (it answers no more: it is gone)
[void](Invoke-Js 'quick' "(window.__TAURI__.core.invoke('quick_close'), 'ok')" 1500)
Mark 'closed'

# the PDF in Edge, in the main window's place, and a word searched in its text
if ($pdf -and (Test-Path -LiteralPath $pdf)) {
    $bytes = [System.IO.File]::ReadAllBytes($pdf)
    Log ("pdf {0}: {1} bytes" -f $pdf, $bytes.Length)
    # Edge: -Edge, else the sandbox's own, else a folder holding msedge.exe mapped as C:\edge
    $edgeExe = @($Edge, 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe', 'C:\edge\msedge.exe') |
        Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
    Log "edge: $edgeExe"
    $url = ([System.Uri]$pdf).AbsoluteUri
    $before = @(Get-Process msedge -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
    Start-Process -FilePath $edgeExe -ArgumentList @("--app=$url", '--no-first-run', '--no-default-browser-check', '--lang=en-US', '--force-dark-mode',
        "--user-data-dir=$env:TEMP\lecto-demo-edge", "--window-position=$($frame.L),$($frame.T)", "--window-size=$fw,$fh")
    $edgeWin = $null
    $end = (Get-Date).AddSeconds(40)
    while (-not $edgeWin -and (Get-Date) -lt $end) {
        $ids = @(Get-Process msedge -ErrorAction SilentlyContinue | ForEach-Object { $_.Id } | Where-Object { $before -notcontains $_ })
        foreach ($w in (Get-TopWindows $ids)) { if ($w.Title) { $edgeWin = $w.Handle; Log "edge window: $($w.Title)"; break } }
        if (-not $edgeWin) { Start-Sleep -Milliseconds 100 }
    }
    if ($edgeWin) {
        # same place and size as the main window's visible frame (the invisible borders differ)
        $e = Get-Frame $edgeWin
        $r = New-Object LectoDemo.Win+RECT
        [void][LectoDemo.Win]::GetWindowRect($edgeWin, [ref]$r)
        $x = $frame.L - ($e.L - $r.L); $y = $frame.T - ($e.T - $r.T)
        $w = $fw + ($e.L - $r.L) + ($r.R - $e.R); $h = $fh + ($e.T - $r.T) + ($r.B - $e.B)
        [void][LectoDemo.Win]::SetWindowPos($edgeWin, [System.IntPtr]::Zero, $x, $y, $w, $h, 0x0040)
        Set-Foreground $edgeWin
        Mark 'edge'
        Start-Sleep -Seconds 4
        Mark 'edge-ready'
        Set-Foreground $edgeWin
        Start-Sleep -Milliseconds 300
        [System.Windows.Forms.SendKeys]::SendWait('^f')
        Start-Sleep -Milliseconds 700
        Mark 'find'
        foreach ($ch in $Find.ToCharArray()) {
            [System.Windows.Forms.SendKeys]::SendWait([string]$ch)
            Start-Sleep -Milliseconds 90
        }
        Mark 'found'
        Start-Sleep -Seconds 4
    } else { Log 'no Edge window'; $script:failed = $true }
} else { Log "no PDF at $pdf"; $script:failed = $true }
Mark 'end'

$sync.stop = $true
$n = $rec.ps.EndInvoke($rec.handle)
Log "frames: $n"
[System.IO.File]::WriteAllText((Join-Path $frames 'marks.csv'), $marks.ToString(), $utf8)
Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Get-Process lectoscan-app -ErrorAction SilentlyContinue | Where-Object Path -eq $script:exePath | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Seconds 1
Copy-Item (Join-Path $dir 'logs\lectoscan.log') (Join-Path $Out 'app.log') -ErrorAction SilentlyContinue
if ($pdf -and (Test-Path -LiteralPath $pdf)) { Copy-Item -LiteralPath $pdf (Join-Path $Out 'demo.pdf') }
# the frames were written on the sandbox's own disk (steadier than the mapped folder)
Copy-Item -Recurse $frames (Join-Path $Out 'frames')
Log $(if ($script:failed) { 'RESULT FAILED' } else { 'RESULT ok' })
[System.IO.File]::WriteAllText((Join-Path $Out 'done.txt'), $(if ($script:failed) { 'failed' } else { 'ok' }), $utf8)
if ($Shutdown) { shutdown.exe /s /t 5 }
