param(
    [Parameter(Mandatory=$true)][long]$RootHandle,
    [Parameter(Mandatory=$true)][uint32]$OwnerPid,
    [Parameter(Mandatory=$true)][string]$StartedUtc,
    [Parameter(Mandatory=$true)][string]$OutputPath,
    [switch]$ComposedCaption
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
    (Split-Path -Leaf $p) -notin @('native-window-one.png','native-window-media.png','native-window-settings.png','native-window-appearance.png','native-window-browser.png','native-window-browser-wide.png','native-window-settings-wide.png','native-window-appearance-wide.png','native-window-browser-light.png','native-window-browser-light-wide.png','native-window-caption-start.png','native-window-caption-f11.png','native-window-caption-start-composed.png','native-window-caption-f11-composed.png') -or
    (Test-Path -LiteralPath $p) -or
    ((Get-Item -LiteralPath $directory).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Unexpected isolated capture destination.'
}
$isComposedName = (Split-Path -Leaf $p) -in @('native-window-caption-start-composed.png','native-window-caption-f11-composed.png')
if ([bool]$ComposedCaption -ne $isComposedName) { throw 'Composed crop requires exact caption evidence name.' }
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
    [StructLayout(LayoutKind.Sequential)] struct Point { public int X,Y; }
    [StructLayout(LayoutKind.Sequential)] struct MonitorInfo { public uint Size; public Rect Monitor,Work; public uint Flags; }
    [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr hwnd,uint flags);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool GetMonitorInfo(IntPtr monitor,ref MonitorInfo info);
    [DllImport("user32.dll")] static extern IntPtr GetTopWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr hwnd,uint command);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point pt);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr hwnd,uint flags);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr hwnd,uint attr,out Rect r,uint bytes);
    [DllImport("dwmapi.dll")] static extern int DwmFlush();
    public static IntPtr PhysicalPixels() {
        var old=SetThreadDpiAwarenessContext(new IntPtr(-4)); // PMv2, no virtualized coordinates
        if(old==IntPtr.Zero) throw new InvalidOperationException("Physical pixel DPI context unavailable");
        return old;
    }
    public static void RestoreDpi(IntPtr old) {
        if(SetThreadDpiAwarenessContext(old)==IntPtr.Zero) throw new InvalidOperationException("DPI context restoration failed");
    }
    static bool HasArea(Rect r) { return r.Right>r.Left && r.Bottom>r.Top; }
    static bool Contains(Rect a,Rect b) { return a.Left<=b.Left && a.Top<=b.Top && a.Right>=b.Right && a.Bottom>=b.Bottom; }
    static bool Intersects(Rect a,Rect b) { return a.Left<b.Right && a.Right>b.Left && a.Top<b.Bottom && a.Bottom>b.Top; }
    public static bool SameBounds(Rect a,Rect b) { return a.Left==b.Left && a.Top==b.Top && a.Right==b.Right && a.Bottom==b.Bottom; }
    // A real, NOT PrintWindow, top-band crop is ever permitted only with the
    // isolated restored fixture foreground and proven unobscured. DWM's visual
    // frame excludes invisible resize margins. Exclude both rounded corners.
    // No focus manipulation, whole-screen capture or unrelated window capture.
    public static Rect ComposedBand(IntPtr hwnd,uint expected) {
        Check(hwnd,expected);
        if(IsZoomed(hwnd) || GetForegroundWindow()!=hwnd)
            throw new InvalidOperationException("Restored owned fixture is not the foreground window");
        if(DwmFlush()!=0) throw new InvalidOperationException("Composed desktop unavailable");
        Rect outer=Bounds(hwnd,expected),visual;
        if(DwmGetWindowAttribute(hwnd,9,out visual,(uint)Marshal.SizeOf(typeof(Rect)))!=0 || !HasArea(visual) || !Contains(outer,visual))
            throw new InvalidOperationException("Actual DWM visible frame unavailable");
        var info=new MonitorInfo();info.Size=(uint)Marshal.SizeOf(typeof(MonitorInfo));
        if(!GetMonitorInfo(MonitorFromWindow(hwnd,0),ref info)||!Contains(info.Monitor,outer))
            throw new InvalidOperationException("Owned window not completely within one monitor");
        uint dpi=GetDpiForWindow(hwnd);
        if(dpi<96 || dpi>768) throw new InvalidOperationException("Composed caption DPI unavailable");
        int inset=(int)((16*dpi+48)/96),band=(int)((80*dpi+48)/96);
        var crop=new Rect{Left=visual.Left+inset,Right=visual.Right-inset,Top=visual.Top,Bottom=visual.Top+band};
        if(!HasArea(crop)||!Contains(visual,crop)||crop.Right-crop.Left>4096||crop.Bottom-crop.Top>640)
            throw new InvalidOperationException("Unexpected bounded composed caption crop");
        // Walk only top-level windows above our fixture in z-order. Fail
        // closed even for layered/transparent windows with uncertain pixels.
        int count=0;IntPtr current=GetTopWindow(IntPtr.Zero);
        for(;current!=IntPtr.Zero&&current!=hwnd;current=GetWindow(current,2)){
            if(++count>4096)throw new InvalidOperationException("Unbounded window order");
            if(IsWindowVisible(current)&&!IsIconic(current)){
                Rect r;
                if(!GetWindowRect(current,out r)||Intersects(crop,r))
                    throw new InvalidOperationException("Potentially obscured caption; composed crop refused");
            }
        }
        if(current!=hwnd)throw new InvalidOperationException("Could not verify owned foreground z-order");
        // Confirm sampled points are rooted in our host, including each edge.
        // Combined with the top-level occlusion check above, this catches an
        // unexpected visible overlay or desktop gap without reading its pixels.
        CheckPoint(hwnd,crop.Left,crop.Top);CheckPoint(hwnd,crop.Right-1,crop.Top);
        CheckPoint(hwnd,crop.Left,crop.Bottom-1);CheckPoint(hwnd,crop.Right-1,crop.Bottom-1);
        for(int y=crop.Top;y<crop.Bottom;y+=8)
            for(int x=crop.Left;x<crop.Right;x+=8)CheckPoint(hwnd,x,y);
        Check(hwnd,expected);
        if(GetForegroundWindow()!=hwnd)throw new InvalidOperationException("Foreground changed during crop validation");
        return crop;
    }
    static void CheckPoint(IntPtr root,int x,int y) {
        IntPtr hit=WindowFromPoint(new Point{X=x,Y=y});
        if(hit==IntPtr.Zero || GetAncestor(hit,2)!=root)
            throw new InvalidOperationException("Composed crop contains points outside the owned fixture");
    }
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
$priorDpi=[ChromeRustQaCapture]::PhysicalPixels()
try {
if ($ComposedCaption) {
    $crop=[ChromeRustQaCapture]::ComposedBand($root,$OwnerPid)
    $width=$crop.Right-$crop.Left;$height=$crop.Bottom-$crop.Top
    $bmp=New-Object Drawing.Bitmap($width,$height)
    try {
        $graphics=[Drawing.Graphics]::FromImage($bmp)
        try {
            # Immediately revalidate before copying and after copying. If any
            # identity, geometry, occlusion or foreground check fails, the
            # in-memory image is discarded and no file is written.
            $before=[ChromeRustQaCapture]::ComposedBand($root,$OwnerPid)
            if (![ChromeRustQaCapture]::SameBounds($before,$crop)) { throw 'Composed crop moved before capture.' }
            $graphics.CopyFromScreen($crop.Left,$crop.Top,0,0,$bmp.Size,[Drawing.CopyPixelOperation]::SourceCopy)
            $after=[ChromeRustQaCapture]::ComposedBand($root,$OwnerPid)
            if (![ChromeRustQaCapture]::SameBounds($after,$crop)) { throw 'Composed crop moved during capture.' }
        } finally { $graphics.Dispose() }
        Assert-Process
        $colors=New-Object 'System.Collections.Generic.HashSet[int]'
        for($y=0;$y -lt $height;$y+=8){for($x=0;$x -lt $width;$x+=8){[void]$colors.Add($bmp.GetPixel($x,$y).ToArgb())}}
        if($colors.Count -lt 3){throw 'Composed crop is flat; no screenshot evidence.'}
        $bmp.Save($p,[Drawing.Imaging.ImageFormat]::Png)
    } finally { $bmp.Dispose() }
    return
}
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
} finally { [ChromeRustQaCapture]::RestoreDpi($priorDpi) }
