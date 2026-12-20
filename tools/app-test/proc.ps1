# Helper for load.mjs: the private memory of a process and all its descendants (the WebView2
# processes hang below the app), or a close request to its main window, as the X button sends it.
#   pwsh -File proc.ps1 mem <pid>     -> {"app":MB,"webview":MB,"total":MB,"processes":n}
#   pwsh -File proc.ps1 close <pid>   -> closes the visible top-level window titled "Lectoscan"
param(
    [Parameter(Mandatory)][ValidateSet('mem', 'close')][string]$Action,
    [Parameter(Mandatory)][int]$Id
)
$ErrorActionPreference = 'Stop'

if ($Action -eq 'mem') {
    $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name, PrivatePageCount
    $tree = [System.Collections.Generic.List[object]]::new()
    $todo = [System.Collections.Generic.Queue[int]]::new()
    $todo.Enqueue($Id)
    while ($todo.Count) {
        $p = $todo.Dequeue()
        foreach ($c in $all | Where-Object { $_.ProcessId -eq $p -or $_.ParentProcessId -eq $p }) {
            if ($tree.ProcessId -contains $c.ProcessId) { continue }
            $tree.Add($c)
            if ($c.ProcessId -ne $p) { $todo.Enqueue([int]$c.ProcessId) }
        }
    }
    $mb = { param($list) [math]::Round((($list | Measure-Object PrivatePageCount -Sum).Sum) / 1MB, 1) }
    $app = $tree | Where-Object { $_.ProcessId -eq $Id }
    $web = $tree | Where-Object { $_.ProcessId -ne $Id }
    [ordered]@{
        app       = & $mb $app
        webview   = & $mb $web
        total     = & $mb $tree
        processes = $tree.Count
    } | ConvertTo-Json -Compress
    exit 0
}

Add-Type -Namespace LectoTest -Name Win -MemberDefinition @'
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
'@
$found = [System.Collections.Generic.List[System.IntPtr]]::new()
$cb = [LectoTest.Win+EnumProc] {
    param($h, $l)
    $owner = [uint32]0
    [void][LectoTest.Win]::GetWindowThreadProcessId($h, [ref]$owner)
    if ($owner -eq $Id -and [LectoTest.Win]::IsWindowVisible($h)) {
        $sb = [System.Text.StringBuilder]::new(256)
        [void][LectoTest.Win]::GetWindowText($h, $sb, 256)
        if ($sb.ToString() -eq 'Lectoscan') { $found.Add($h) }
    }
    $true
}
[void][LectoTest.Win]::EnumWindows($cb, [System.IntPtr]::Zero)
foreach ($h in $found) {
    # WM_CLOSE
    [void][LectoTest.Win]::PostMessage($h, 0x10, [System.IntPtr]::Zero, [System.IntPtr]::Zero)
}
"closed $($found.Count)"
