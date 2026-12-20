# Takes the README screenshots inside Windows Sandbox, where the WebView2 debug port stays closed:
# the same steps files as shoot.sh (steps-de.json, steps-en.json), carried out through the test
# build's control folder (LECTOSCAN_FAKE_CONTROL, see ../README.md) instead of cdp.mjs. Started by
# shoot-sandbox.ps1 on the PC; runs in Windows PowerShell 5.1 (the sandbox has no pwsh).
#
#   powershell -ExecutionPolicy Bypass -File sandbox-shots.ps1 -Exe <lectoscan-app.exe>
#       -Pages <jpeg folder> -Out <folder> [-Langs de,en] [-Ocr <folder>] [-Shutdown]
#
# -Ocr: a folder holding <lang>\MsOcrRes.orp copied from a PC; they go into C:\Windows\OCR, so
# the app reads the letter (the sandbox has no text recognition of its own).
#
# Per language: a fresh app folder below %TEMP% (made-up identity, settings-<lang>.json), the
# made-up ScanSnap Home file PfuSsHome.xml, then steps-<lang>.json. "shot" saves the client area
# of the window the last "page" step named (main or quick window) from the screen; "cdp" steps
# are skipped (the windows open at their own size, 1280 x 840 and 460 x 540, at 100 % scaling).
# Writes shots.log and, at the end, done.txt into -Out; -Shutdown then closes the sandbox.
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Pages,
    [Parameter(Mandatory)][string]$Out,
    [string[]]$Langs = @('de', 'en'),
    [string]$Ocr = '',
    [switch]$Shutdown
)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$log = Join-Path $Out 'shots.log'
$utf8 = New-Object System.Text.UTF8Encoding $false
function Log([string]$t) {
    $line = '[{0:HH:mm:ss}] {1}' -f (Get-Date), $t
    Write-Host $line
    # someone reading the file through the mapped folder may hold it for a moment
    for ($i = 0; $i -lt 40; $i++) {
        try { [System.IO.File]::AppendAllText($log, $line + "`r`n", $utf8); return } catch { Start-Sleep -Milliseconds 250 }
    }
}

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -Namespace LectoShots -Name Win -MemberDefinition @'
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
public static extern bool GetWindowRect(System.IntPtr h, out RECT r);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool GetClientRect(System.IntPtr h, out RECT r);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool ClientToScreen(System.IntPtr h, ref POINT p);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool SetWindowPos(System.IntPtr h, System.IntPtr after, int x, int y, int cx, int cy, uint flags);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool SetCursorPos(int x, int y);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool IsHungAppWindow(System.IntPtr h);
public struct RECT { public int L, T, R, B; }
public struct POINT { public int X, Y; }
'@
# real pixels, whatever the scaling
[void][LectoShots.Win]::SetProcessDPIAware()

# Windows Sandbox: WebView2 is there only as a folder, not registered
if (-not $env:WEBVIEW2_BROWSER_EXECUTABLE_FOLDER) {
    $wv = Get-ChildItem 'C:\Program Files (x86)\Microsoft\EdgeWebView\Application' -Directory -ErrorAction SilentlyContinue |
        Where-Object Name -Match '^\d+\.' | Sort-Object { [version]$_.Name } | Select-Object -Last 1
    $registered = Test-Path 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    if ($wv -and -not $registered) { $env:WEBVIEW2_BROWSER_EXECUTABLE_FOLDER = $wv.FullName }
}

# ---------- control folder ----------

$script:seq = 0
# sends one control line and returns the answer (`ok`, a JSON value, `error: ...`), or $null
# when none came within $ms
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
        Start-Sleep -Milliseconds 50
    }
    # not picked up (the app hangs) or the page never answered (a script error, page loading)
    $cmd = Join-Path $script:ctl "$id.cmd"
    $alive = @(Get-Process lectoscan-app -ErrorAction SilentlyContinue | ForEach-Object { "pid $($_.Id) responding $($_.Responding)" }) -join ', '
    if (Test-Path $cmd) { Remove-Item $cmd -ErrorAction SilentlyContinue; Log "$id not picked up ($alive): $line" }
    else { Log "$id no answer ($alive): $line" }
    $null
}

function Invoke-Js([string]$js, [int]$ms = 8000) {
    # one line: the control file holds a single command
    Send-Control ("eval {0} {1}" -f $script:window, ($js -replace "[`r`n]+", ' ')) $ms
}

function Test-Truthy($a) {
    $a -and -not $a.StartsWith('error:') -and @('false', 'null', '0', '""', 'undefined') -notcontains $a
}

# ---------- windows ----------

# the visible top-level windows of the test app, with their client size
function Get-AppWindows {
    $ids = @(Get-Process lectoscan-app -ErrorAction SilentlyContinue | Where-Object Path -eq $script:exePath | ForEach-Object { [uint32]$_.Id })
    $found = New-Object System.Collections.Generic.List[object]
    $cb = [LectoShots.Win+EnumProc] {
        param($h, $l)
        $owner = [uint32]0
        [void][LectoShots.Win]::GetWindowThreadProcessId($h, [ref]$owner)
        if ($ids -contains $owner -and [LectoShots.Win]::IsWindowVisible($h)) {
            $c = New-Object LectoShots.Win+RECT
            [void][LectoShots.Win]::GetClientRect($h, [ref]$c)
            if ($c.R -gt 0 -and $c.B -gt 0) { $found.Add([pscustomobject]@{ Handle = $h; W = $c.R; H = $c.B }) }
        }
        $true
    }.GetNewClosure()
    [void][LectoShots.Win]::EnumWindows($cb, [System.IntPtr]::Zero)
    , $found
}

# both windows are titled "Lectoscan": the small one is the quick window
function Get-WindowHandle([string]$label) {
    # (a plain loop: the list comes back as one object, not unrolled)
    $best = $null
    foreach ($w in (Get-AppWindows)) {
        $small = $w.W -lt 700
        if (($label -eq 'quick') -ne $small) { continue }
        if (-not $best -or $w.W * $w.H -gt $best.W * $best.H) { $best = $w }
    }
    if ($best) { $best.Handle } else { $null }
}

# Copies the window's client area from the screen. Not PrintWindow: that waits for the app's
# window thread, and in the sandbox the app hung after it now and then (WebView2 content).
# Only calls that do not wait for the app: the window goes topmost asynchronously, the mouse
# into the screen's corner (no hover effects).
function Save-Shot([string]$file) {
    $h = Get-WindowHandle $script:window
    if (-not $h) { Log "shot ${file}: no $($script:window) window"; $script:failed = $true; return }
    if ([LectoShots.Win]::IsHungAppWindow($h)) { Log "shot ${file}: the window does not respond"; $script:failed = $true; return }
    # HWND_TOPMOST, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS
    [void][LectoShots.Win]::SetWindowPos($h, [System.IntPtr](-1), 0, 0, 0, 0, 0x4013)
    $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    [void][LectoShots.Win]::SetCursorPos($screen.Right - 1, $screen.Bottom - 1)
    Start-Sleep -Milliseconds 600
    $c = New-Object LectoShots.Win+RECT
    [void][LectoShots.Win]::GetClientRect($h, [ref]$c)
    $p = New-Object LectoShots.Win+POINT
    [void][LectoShots.Win]::ClientToScreen($h, [ref]$p)
    $rect = New-Object System.Drawing.Rectangle $p.X, $p.Y, $c.R, $c.B
    if (-not $screen.Contains($rect)) { Log "shot ${file}: the window $rect is not fully on the screen $screen"; $script:failed = $true }
    $bmp = New-Object System.Drawing.Bitmap $c.R, $c.B, ([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($p.X, $p.Y, 0, 0, $rect.Size)
    $g.Dispose()
    # Windows 11 rounds the window's bottom corners, so the desktop shows through there: paint
    # those 8 x 8 squares with the page colour next to them (plain background in every shot)
    $w = $c.R; $hh = $c.B
    $left = $bmp.GetPixel(8, $hh - 9); $right = $bmp.GetPixel($w - 9, $hh - 9)
    for ($y = $hh - 8; $y -lt $hh; $y++) {
        for ($x = 0; $x -lt 8; $x++) {
            $bmp.SetPixel($x, $y, $left)
            $bmp.SetPixel($w - 1 - $x, $y, $right)
        }
    }
    $bmp.Save((Join-Path $Out $file), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    # HWND_NOTOPMOST again, so a window opening later comes in front
    [void][LectoShots.Win]::SetWindowPos($h, [System.IntPtr](-2), 0, 0, 0, 0, 0x4013)
    Log ("shot {0}: {1} x {2}" -f $file, $c.R, $c.B)
}

# ---------- run ----------

function Stop-TestApp {
    Get-Process lectoscan-app -ErrorAction SilentlyContinue | Where-Object Path -eq $script:exePath |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
}

$script:exePath = (Resolve-Path $Exe).Path
$script:failed = $false
$work = Join-Path $env:TEMP 'lecto-shots'
Log ("screen {0}, exe {1}" -f [System.Windows.Forms.Screen]::PrimaryScreen.Bounds, $script:exePath)

# text recognition: the PC's language files (the sandbox has none and cannot download them)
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
        # (not $langs: PowerShell names are case-insensitive, and $Langs holds the app languages)
        $ocrTags = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]::AvailableRecognizerLanguages | ForEach-Object { $_.LanguageTag }
        Log ("text recognition: {0}" -f ($ocrTags -join ', '))
    } catch { Log "text recognition: not listed ($($_.Exception.Message))" }
} else {
    Log 'text recognition: none (no -Ocr folder)'
}
foreach ($lang in $Langs) {
    Stop-TestApp
    $base = Join-Path $work $lang
    Remove-Item -Recurse -Force $base -ErrorAction SilentlyContinue
    $dir = Join-Path $base 'Lectoscan'
    # in -Out, so control.log (what the app received and answered) stays after the run
    $script:ctl = Join-Path $Out "control-$lang"
    Remove-Item -Recurse -Force $script:ctl -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path $dir, $script:ctl | Out-Null
    Copy-Item (Join-Path $here "settings-$lang.json") (Join-Path $dir 'settings.json')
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

    $env:APPDATA = $base
    $env:LECTOSCAN_FAKE = '1'
    $env:LECTOSCAN_FAKE_PAIRED = '1'
    $env:LECTOSCAN_FAKE_IMAGES = (Resolve-Path $Pages).Path
    $env:LECTOSCAN_FAKE_SSHOME_PROFILES = Join-Path $here 'PfuSsHome.xml'
    $env:LECTOSCAN_FAKE_CONTROL = $script:ctl
    # the sandbox has no text recognition languages: no hint about them in the settings
    $env:LECTOSCAN_FAKE_OCR_MISSING = ','
    $proc = Start-Process -FilePath $script:exePath -PassThru
    Log "$lang`: started (pid $($proc.Id))"

    $steps = [System.IO.File]::ReadAllText((Join-Path $here "steps-$lang.json"), $utf8) | ConvertFrom-Json
    $script:window = 'main'
    foreach ($s in $steps) {
        if ($s.page) {
            $script:window = if ($s.page -match 'quick') { 'quick' } else { 'main' }
            # wait for the window and its page
            $end = (Get-Date).AddSeconds(60); $ok = $false
            while (-not $ok -and (Get-Date) -lt $end) {
                $ok = Test-Truthy (Invoke-Js "document.readyState === 'complete'" 3000)
                if (-not $ok) { Start-Sleep -Milliseconds 300 }
            }
            Log ("page {0}: {1}" -f $script:window, $(if ($ok) { 'ok' } else { 'TIMEOUT' }))
            if (-not $ok) { $script:failed = $true }
        } elseif ($s.eval) {
            Log ("eval: {0}" -f (Invoke-Js $s.eval 60000))
        } elseif ($s.click) {
            $sel = $s.click | ConvertTo-Json
            Log ("click {0}: {1}" -f $s.click, (Invoke-Js "(() => { const e = document.querySelector($sel); if (!e) return 'missing'; if (e.disabled) return 'disabled'; e.click(); return 'ok'; })()"))
        } elseif ($s.wait) {
            Start-Sleep -Milliseconds ([int]$s.wait)
        } elseif ($s.until) {
            $ms = if ($s.timeout) { [int]$s.timeout } else { 15000 }
            $end = (Get-Date).AddMilliseconds($ms); $ok = $false
            while (-not $ok -and (Get-Date) -lt $end) {
                $ok = Test-Truthy (Invoke-Js $s.until 5000)
                if (-not $ok) { Start-Sleep -Milliseconds 250 }
            }
            Log ("until {0}: {1}" -f $s.until, $(if ($ok) { 'ok' } else { 'TIMEOUT' }))
            if (-not $ok) { $script:failed = $true }
        } elseif ($s.shot) {
            Save-Shot $s.shot
        } elseif ($s.cdp) {
            Log "cdp $($s.cdp): skipped"
        } elseif ($s.log) {
            Log "--- $($s.log)"
        }
    }
    Stop-TestApp
    Copy-Item (Join-Path $dir 'logs\lectoscan.log') (Join-Path $Out "app-$lang.log") -ErrorAction SilentlyContinue
}
# crash reports of the test app, if any
Get-ChildItem 'C:\ProgramData\Microsoft\Windows\WER\ReportArchive', 'C:\ProgramData\Microsoft\Windows\WER\ReportQueue' -Directory -ErrorAction SilentlyContinue |
    Where-Object Name -Match 'lectoscan' | ForEach-Object { Log "crash report: $($_.Name)"; $script:failed = $true }
Log $(if ($script:failed) { 'RESULT FAILED' } else { 'RESULT ok' })
[System.IO.File]::WriteAllText((Join-Path $Out 'done.txt'), $(if ($script:failed) { 'failed' } else { 'ok' }), $utf8)
if ($Shutdown) { shutdown.exe /s /t 5 }
