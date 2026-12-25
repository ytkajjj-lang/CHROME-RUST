param(
    [Parameter(Mandatory=$true)][long]$RootHandle,
    [Parameter(Mandatory=$true)][uint32]$OwnerPid,
    [Parameter(Mandatory=$true)][string]$StartedUtc,
    [Parameter(Mandatory=$true)][string]$OutputPath
)
$ErrorActionPreference='Stop'
# Restricted to disposable hosted Windows CI, never a user's desktop.
if ($env:OS -ne 'Windows_NT' -or $env:GITHUB_ACTIONS -ne 'true' -or
    $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$env:RUNNER_TEMP) { throw 'Owned screenshot is hosted CI only.' }
$p = [IO.Path]::GetFullPath($OutputPath)
$evidence = [IO.Path]::GetFullPath((Join-Path $env:RUNNER_TEMP 'cef-smoke-evidence')).TrimEnd('\') + '\'
$directory = Split-Path -Parent $p
if (!$p.StartsWith($evidence,[StringComparison]::OrdinalIgnoreCase) -or
    (Split-Path -Parent $directory).TrimEnd('\') -ne $evidence.TrimEnd('\') -or
    (Split-Path -Leaf $directory) -notmatch '^ChromeRust-QA-[a-f0-9]{32}$' -or
    (Split-Path -Leaf $p) -notin @('native-window-one.png','native-window-media.png','native-window-settings.png','native-window-appearance.png','native-window-browser.png','native-window-browser-wide.png','native-window-settings-wide.png','native-window-appearance-wide.png','native-window-browser-light.png','native-window-browser-light-wide.png') -or
    (Test-Path -LiteralPath $p) -or
    ((Get-Item -LiteralPath $directory).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Unexpected isolated capture destination.'
}
$expectedStart = [DateTime]::Parse($StartedUtc).ToUniversalTime()
$root = [IntPtr]$RootHandle
function Assert-Process {
    $proc = Get-Process -Id $OwnerPid -ErrorAction Stop
    try {
        if ($proc.HasExited -or $proc.StartTime.ToUniversalTime() -ne $expectedStart -or
            $proc.MainWindowHandle -ne $root -or $proc.ProcessName -ne 'chrome-rust') { throw 'Owned browser identity changed.' }
    } finally { $proc.Dispose() }
}
Assert-Process
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class ChromeRustQaCapture {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left,Top,Right,Bottom; }
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,EntryPoint="GetClassNameW",ExactSpelling=true)]
    static extern int GetClassName(IntPtr hwnd,StringBuilder text,int n);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd,out Rect r);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr hwnd,IntPtr hdc,uint flags);
    static void Check(IntPtr hwnd,uint expected) {
        uint actual;
        var name=new StringBuilder(128);
        if (!IsWindow(hwnd) || !IsWindowVisible(hwnd) || IsIconic(hwnd) ||
            GetWindowThreadProcessId(hwnd,out actual)==0 || actual!=expected ||
            GetClassName(hwnd,name,name.Capacity)==0 || name.ToString()!="ChromeRustHostWindow")
            throw new InvalidOperationException("Not the visible owned fixture host.");
    }
    public static Rect Bounds(IntPtr hwnd,uint expected) {
        Check(hwnd,expected); Rect r;
        if(!GetWindowRect(hwnd,out r)) throw new InvalidOperationException("Owned HWND bounds unavailable.");
        return r;
    }
    public static bool Render(IntPtr hwnd,uint expected,IntPtr hdc) {
        Check(hwnd,expected);
        // HWND only. Never fetch desktop DC, screen pixels, foreground window or global input.
        bool rendered=PrintWindow(hwnd,hdc,2);
        Check(hwnd,expected);
        return rendered;
    }
}
'@
$r=[ChromeRustQaCapture]::Bounds($root,$OwnerPid)
$width=$r.Right-$r.Left;$height=$r.Bottom-$r.Top
if ($width -lt 320 -or $height -lt 240 -or $width -gt 4096 -or $height -gt 2160) { throw 'Unexpected fixture window size.' }
$bmp=New-Object Drawing.Bitmap($width,$height)
try {
    $graphics=[Drawing.Graphics]::FromImage($bmp)
    try {
        $dc=$graphics.GetHdc()
        try {
            if (![ChromeRustQaCapture]::Render($root,$OwnerPid,$dc)) { throw 'Native PrintWindow unavailable.' }
        } finally { $graphics.ReleaseHdc($dc) }
    } finally { $graphics.Dispose() }
    Assert-Process
    # Reject black/flat captures of the expected page region. This is merely a
    # sanity check, not an assertion that CEF paint or the UI is correct.
    $colors=New-Object 'System.Collections.Generic.HashSet[int]'
    for ($y=2;$y -lt 17;$y++) {
        for ($x=1;$x -lt 17;$x++) {
            [void]$colors.Add($bmp.GetPixel([int]($x*$width/18),[int]($height*(0.15+0.83*$y/18))).ToArgb())
        }
    }
    if ($colors.Count -lt 3) { throw 'Owned capture is flat; no screenshot evidence.' }
    $bmp.Save($p,[Drawing.Imaging.ImageFormat]::Png)
} finally { $bmp.Dispose() }
