param([string]$Steps = 'C:\lecto\steps.txt', [string]$OutDir = 'C:\lecto\results')
# Drives Lectoscan through UI Automation: click <name>, wait <name> <seconds>, shot <file>, type <name>|<text>
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing, System.Windows.Forms
Add-Type @"
using System; using System.Runtime.InteropServices;
public class PW {
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  public struct RECT { public int L, T, R, B; }
}
"@
$A = [Windows.Automation.AutomationElement]
$log = Join-Path $OutDir 'ui-log.txt'
function Log($t) { Add-Content -Path $log -Value $t -Encoding utf8 }

function Get-Wins {
  $ids = (Get-Process lectoscan-app -ErrorAction SilentlyContinue).Id
  $out = @()
  foreach ($id in $ids) {
    $c = New-Object Windows.Automation.PropertyCondition($A::ProcessIdProperty, $id)
    $out += @($A::RootElement.FindAll([Windows.Automation.TreeScope]::Children, $c))
  }
  $out
}
function Find-Name($name) {
  $c = New-Object Windows.Automation.PropertyCondition($A::NameProperty, $name)
  foreach ($w in Get-Wins) { $e = $w.FindFirst([Windows.Automation.TreeScope]::Descendants, $c); if ($e) { return $e } }
  $null
}
function Shot($file) {
  $i = 0
  foreach ($w in Get-Wins) {
    $h = [IntPtr]$w.Current.NativeWindowHandle
    $r = New-Object PW+RECT; [PW]::GetWindowRect($h, [ref]$r) | Out-Null
    $wd = $r.R - $r.L; $ht = $r.B - $r.T
    if ($wd -le 0) { continue }
    $bmp = New-Object System.Drawing.Bitmap $wd, $ht
    $g = [System.Drawing.Graphics]::FromImage($bmp); $dc = $g.GetHdc()
    [PW]::PrintWindow($h, $dc, 2) | Out-Null; $g.ReleaseHdc($dc)
    $name = if ($i -eq 0) { $file } else { $file -replace '\.png$', "-$i.png" }
    $bmp.Save((Join-Path $OutDir $name)); $i++
  }
  Log "shot $file ($i Fenster)"
}

foreach ($line in Get-Content $Steps -Encoding utf8) {
  if (-not $line.Trim() -or $line.StartsWith('#')) { continue }
  $cmd, $rest = $line -split ' ', 2
  switch ($cmd) {
    'click' {
      $e = $null; for ($t = 0; $t -lt 40 -and -not $e; $t++) { $e = Find-Name $rest; if (-not $e) { Start-Sleep -Milliseconds 250 } }
      if (-not $e) { Log "click ${rest}: NICHT GEFUNDEN"; continue }
      try { $e.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke(); Log "click ${rest}: ok" }
      catch { Log "click ${rest}: $($_.Exception.Message)" }
    }
    'wait' {
      $name, $secs = $rest -split '\|', 2; if (-not $secs) { $secs = 20 }
      $end = (Get-Date).AddSeconds([int]$secs); $e = $null
      while ((Get-Date) -lt $end -and -not ($e = Find-Name $name)) { Start-Sleep -Milliseconds 300 }
      Log ("wait $name : " + $(if ($e) { 'ok' } else { 'TIMEOUT' }))
    }
    'sleep' { Start-Sleep -Milliseconds ([int]$rest) }
    'shot' { Shot $rest }
    'files' {
      Log "--- $rest"
      Get-ChildItem -Recurse -ErrorAction SilentlyContinue ([Environment]::ExpandEnvironmentVariables($rest)) | ForEach-Object { Log ("  " + $_.FullName + "  " + $_.Length) }
    }
    default { Log "? $line" }
  }
}
Log 'ENDE'
