// QA-only: inspect/resize exactly one verified owned browser HWND. No global input.
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class ChromeRustQaLongPage {
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int Left,Top,Right,Bottom; public int W {get{return Right-Left;}} public int H {get{return Bottom-Top;}} }
    [StructLayout(LayoutKind.Sequential)] struct MonitorInfo { public uint Size; public Rect Monitor,Work; public uint Flags; }
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h,uint which);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr h,int id);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h,StringBuilder name,int cap);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h,out Rect r);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,out Rect r);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr h,uint flags);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool GetMonitorInfo(IntPtr h,ref MonitorInfo info);
    [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr h,int command);
    [DllImport("user32.dll",SetLastError=true)] static extern bool SetWindowPos(IntPtr h,IntPtr after,int x,int y,int w,int height,uint flags);
    [DllImport("user32.dll",EntryPoint="SendMessageTimeoutW",ExactSpelling=true,SetLastError=true)] static extern IntPtr SendMessage(IntPtr h,uint m,UIntPtr w,IntPtr l,uint flags,uint timeout,out UIntPtr result);

    static string ClassName(IntPtr h) { var s=new StringBuilder(128); return GetClassName(h,s,s.Capacity)>0?s.ToString():""; }
    static bool Owned(IntPtr h,uint owner) { uint actual; return h!=IntPtr.Zero && IsWindow(h) && GetWindowThreadProcessId(h,out actual)!=0 && actual==owner; }
    static void Host(IntPtr h,uint owner) { if(!Owned(h,owner)||ClassName(h)!="ChromeRustHostWindow"||!IsWindowVisible(h)) throw new InvalidOperationException("Owned browser host required"); }
    static void Send(IntPtr h,uint message,uint w,IntPtr l){ UIntPtr r; if(SendMessage(h,message,(UIntPtr)w,l,0x23,3000,out r)==IntPtr.Zero) throw new InvalidOperationException("Owned native message failed"); }
    static List<IntPtr> Children(IntPtr parent,uint owner){
        var result=new List<IntPtr>(); int count=0;
        for(IntPtr h=GetWindow(parent,5);h!=IntPtr.Zero;h=GetWindow(h,2)){
            if(++count>4096)throw new InvalidOperationException("Child enumeration bound");
            if(Owned(h,owner)&&GetParent(h)==parent)result.Add(h);
        }
        return result;
    }
    public static bool PanelVisible(IntPtr root,uint owner){Host(root,owner);IntPtr h=GetDlgItem(root,24);if(!Owned(h,owner)||GetParent(h)!=root||!ClassName(h).Equals("Static",StringComparison.OrdinalIgnoreCase))throw new InvalidOperationException("Expected owned panel header");return IsWindowVisible(h);}
    public static bool AddressVisible(IntPtr root,uint owner){Host(root,owner);IntPtr h=GetDlgItem(root,10);if(!Owned(h,owner)||GetParent(h)!=root||!ClassName(h).Equals("Edit",StringComparison.OrdinalIgnoreCase))throw new InvalidOperationException("Expected owned address edit");return IsWindowVisible(h);}
    public static void TogglePanel(IntPtr root,uint owner,int id){Host(root,owner);if(id!=19&&id!=41)throw new InvalidOperationException("Only Downloads and Settings fixture controls");IntPtr h=GetDlgItem(root,id);if(!Owned(h,owner)||GetParent(h)!=root||!ClassName(h).Equals("Button",StringComparison.OrdinalIgnoreCase)||!IsWindowVisible(h)||!IsWindowEnabled(h))throw new InvalidOperationException("Unexpected owned panel button");Send(h,0xf5,0,IntPtr.Zero);}
    // F11 is sent only to the browser's verified root window, never SendInput.
    public static void F11(IntPtr root,uint owner){Host(root,owner);Send(root,0x100,0x7a,new IntPtr(1));Host(root,owner);Send(root,0x101,0x7a,new IntPtr(unchecked((int)0xc0000001)));}
    static IntPtr DpiContext(){var old=SetThreadDpiAwarenessContext(new IntPtr(-4));if(old==IntPtr.Zero)throw new InvalidOperationException("Physical-pixel DPI context unavailable");return old;}
    public static void Size(IntPtr root,uint owner,bool compact){
        var old=DpiContext();try{SizePhysical(root,owner,compact);}finally{SetThreadDpiAwarenessContext(old);}
    }
    static void SizePhysical(IntPtr root,uint owner,bool compact){
        Host(root,owner); var info=new MonitorInfo();info.Size=(uint)Marshal.SizeOf(typeof(MonitorInfo));
        if(!GetMonitorInfo(MonitorFromWindow(root,2),ref info))throw new InvalidOperationException("Monitor work area unavailable");
        int w=Math.Min(compact?854:1440,info.Work.W-20),h=Math.Min(compact?480:900,info.Work.H-20);
        if(w<420||h<370)throw new InvalidOperationException("Hosted work area too small for layout regression");
        if(!SetWindowPos(root,IntPtr.Zero,info.Work.Left+10,info.Work.Top+10,w,h,0x14))throw new InvalidOperationException("Owned resize failed");
    }
    // Actual HWND bounds for fixture screenshots only (not a monitor-mode change).
    public static int[] CaptureBounds(IntPtr root,uint owner){
        var old=DpiContext();try{
            Host(root,owner);Rect r;
            if(IsIconic(root)||!GetWindowRect(root,out r))throw new InvalidOperationException("Owned capture bounds unavailable");
            return new int[]{r.Left,r.Top,r.W,r.H};
        }finally{SetThreadDpiAwarenessContext(old);}
    }
    public static void SetCaptureBounds(IntPtr root,uint owner,int[] bounds){
        if(Environment.GetEnvironmentVariable("GITHUB_ACTIONS")!="true"||Environment.GetEnvironmentVariable("RUNNER_ENVIRONMENT")!="github-hosted")
            throw new InvalidOperationException("Owned screenshot resize is hosted CI only");
        if(bounds==null||bounds.Length!=4||bounds[2]<320||bounds[2]>4096||bounds[3]<240||bounds[3]>2160)
            throw new InvalidOperationException("Invalid bounded capture window size");
        var old=DpiContext();try{
            Host(root,owner);
            if(IsIconic(root)||!SetWindowPos(root,IntPtr.Zero,bounds[0],bounds[1],bounds[2],bounds[3],0x14))
                throw new InvalidOperationException("Owned screenshot resize failed");
        }finally{SetThreadDpiAwarenessContext(old);}
    }
    public static bool Minimized(IntPtr root,uint owner){Host(root,owner);return IsIconic(root);}
    public static void Minimize(IntPtr root,uint owner){Host(root,owner);if(!ShowWindowAsync(root,6))throw new InvalidOperationException("Owned minimize failed");}
    public static void Restore(IntPtr root,uint owner){Host(root,owner);if(!ShowWindowAsync(root,9))throw new InvalidOperationException("Owned restore failed");}
    // [active container HWND, page client width/height, root client width/height].
    // Exactly one visible direct tab container with a native widget filling it.
    public static long[] Pane(IntPtr root,uint owner){
        var old=DpiContext();try{return PanePhysical(root,owner);}finally{SetThreadDpiAwarenessContext(old);}
    }
    static long[] PanePhysical(IntPtr root,uint owner){
        Host(root,owner);if(IsIconic(root))throw new InvalidOperationException("Host minimized");
        var visible=new List<IntPtr>();foreach(IntPtr h in Children(root,owner))if(ClassName(h)=="ChromeRustTabContainer"&&IsWindowVisible(h))visible.Add(h);
        if(visible.Count!=1)throw new InvalidOperationException("Expected exactly one visible tab container: "+visible.Count);
        IntPtr pane=visible[0]; Rect pr,rr,screen;
        if(!GetClientRect(pane,out pr)||!GetClientRect(root,out rr)||!GetWindowRect(pane,out screen)||pr.W<1||pr.H<1||pr.W>rr.W||pr.H>rr.H)throw new InvalidOperationException("Invalid native viewport geometry");
        bool fill=false;foreach(IntPtr child in Children(pane,owner)){
            Rect r;if(IsWindowVisible(child)&&GetWindowRect(child,out r)&&Math.Abs(r.Left-screen.Left)<=2&&Math.Abs(r.Top-screen.Top)<=2&&Math.Abs(r.W-pr.W)<=2&&Math.Abs(r.H-pr.H)<=2)fill=true;
        }
        if(!fill)throw new InvalidOperationException("CEF native child does not fill the visible container");
        return new long[]{pane.ToInt64(),pr.W,pr.H,rr.W,rr.H};
    }
}
