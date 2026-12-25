// QA-only: inspect/resize exactly one verified owned browser HWND. No global input.
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class ChromeRustQaLongPage {
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int Left,Top,Right,Bottom; public int W {get{return Right-Left;}} public int H {get{return Bottom-Top;}} }
    [StructLayout(LayoutKind.Sequential)] struct Point { public int X,Y; }
    [StructLayout(LayoutKind.Sequential)] struct MonitorInfo { public uint Size; public Rect Monitor,Work; public uint Flags; }
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr h);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr h);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h,ref Point point);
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
    public static bool Zoomed(IntPtr root,uint owner){Host(root,owner);return IsZoomed(root);}
    public sealed class CaptionMeasure {
        public int[] Outer,Client,Work;
        public bool Maximized;
        public uint Dpi;
        public bool WorkAreaMatches { get {
            for(int i=0;i<4;i++) if(Math.Abs(Client[i]-Work[i])>2) return false;
            return true;
        } }
    }
    static int[] Edges(Rect r){return new int[]{r.Left,r.Top,r.Right,r.Bottom};}
    static Rect ClientScreen(IntPtr root){
        Rect c;var p=new Point();
        if(!GetClientRect(root,out c)||!ClientToScreen(root,ref p))throw new InvalidOperationException("Actual client screen bounds unavailable");
        return new Rect{Left=p.X,Top=p.Y,Right=p.X+c.W,Bottom=p.Y+c.H};
    }
    static Rect WindowRect(IntPtr h){Rect r;if(!GetWindowRect(h,out r)||r.W<1||r.H<1)throw new InvalidOperationException("Actual owned window bounds unavailable");return r;}
    public static CaptionMeasure MeasureCaption(IntPtr root,uint owner){
        var old=DpiContext();try{
            Host(root,owner);if(IsIconic(root))throw new InvalidOperationException("Caption measurement requires restored or maximized window");
            var info=new MonitorInfo();info.Size=(uint)Marshal.SizeOf(typeof(MonitorInfo));
            if(!GetMonitorInfo(MonitorFromWindow(root,2),ref info))throw new InvalidOperationException("Monitor work area unavailable");
            uint dpi=GetDpiForWindow(root);if(dpi==0)throw new InvalidOperationException("Caption DPI unavailable");
            return new CaptionMeasure{Outer=Edges(WindowRect(root)),Client=Edges(ClientScreen(root)),Work=Edges(info.Work),Maximized=IsZoomed(root),Dpi=dpi};
        }finally{SetThreadDpiAwarenessContext(old);}
    }
    static bool Contains(Rect r,int x,int y){return x>=r.Left&&x<r.Right&&y>=r.Top&&y<r.Bottom;}
    static Rect CaptionButtonRect(IntPtr root,uint owner,int id){
        IntPtr h=GetDlgItem(root,id);
        if(!Owned(h,owner)||GetParent(h)!=root||GetDlgCtrlID(h)!=id||!ClassName(h).Equals("Button",StringComparison.OrdinalIgnoreCase)||!IsWindowVisible(h)||!IsWindowEnabled(h))
            throw new InvalidOperationException("Expected real visible owned caption Button ID "+id);
        return WindowRect(h);
    }
    static int[] ProbeHit(IntPtr root,uint owner,int x,int y,int expected,string label){
        Host(root,owner);
        if(x<short.MinValue||x>short.MaxValue||y<short.MinValue||y>short.MaxValue)throw new InvalidOperationException("Hit-test screen coordinates outside Win32 signed range");
        int packed=unchecked((int)(((uint)y&0xffffU)<<16|((uint)x&0xffffU)));
        UIntPtr result;if(SendMessage(root,0x84,UIntPtr.Zero,new IntPtr(packed),0x23,3000,out result)==IntPtr.Zero)
            throw new InvalidOperationException("WM_NCHITTEST timed out: "+label);
        int actual=unchecked((int)result.ToUInt64());
        if(actual!=expected)throw new InvalidOperationException("WM_NCHITTEST "+label+": expected "+expected+", got "+actual+" at "+x+","+y);
        return new int[]{x,y,actual};
    }
    public static Dictionary<string,object> CaptionHits(IntPtr root,uint owner){
        var old=DpiContext();try{
            Host(root,owner);if(IsIconic(root)||IsZoomed(root))throw new InvalidOperationException("Resize hit-test requires normal owned window");
            Rect outer=WindowRect(root),client=ClientScreen(root),min=CaptionButtonRect(root,owner,7);
            int y=min.Top+min.H/2,left=client.Left;
            var children=Children(root,owner);var hits=new Dictionary<string,object>();
            // Infer the actual reserved strip: no DPI guess or fixed x. The
            // product leaves an empty drag interval immediately before min.
            foreach(IntPtr h in children)if(IsWindowVisible(h)){
                Rect r;if(!GetWindowRect(h,out r))throw new InvalidOperationException("Visible child geometry unavailable");
                if(r.W>0&&r.H>0&&y>=r.Top&&y<r.Bottom&&r.Left<min.Left)left=Math.Max(left,r.Right);
            }
            int width=min.Left-left;uint dpi=GetDpiForWindow(root);
            if(dpi==0||width<(int)((32*dpi+48)/96)-1)throw new InvalidOperationException("Actual tab strip lacks the 32 DIP empty drag gap: "+width+" px");
            // The product guarantees 32 DIP immediately before Minimize; a
            // wider no-HWND interval may include painted non-control branding.
            int x=min.Left-(int)((16*dpi+48)/96);
            if(x<left||!Contains(client,x,y))throw new InvalidOperationException("Reserved drag gap outside measured empty region/client");
            foreach(IntPtr h in children)if(IsWindowVisible(h)){
                Rect r;if(!GetWindowRect(h,out r)||Contains(r,x,y))throw new InvalidOperationException("Drag gap intersects a visible native child or child rect unavailable");
            }
            hits["drag_gap_px"]=width;hits["dpi"]=dpi;hits["drag_gap"]=ProbeHit(root,owner,x,y,2,"empty drag gap");
            for(int id=7;id<=9;id++){
                Rect r=CaptionButtonRect(root,owner,id);
                int bx=r.Left+r.W/2,by=r.Top+r.H/2;
                if(!Contains(client,bx,by))throw new InvalidOperationException("Caption control outside actual client");
                // Custom native maximize intentionally does not advertise HTMAXBUTTON.
                hits["button_"+id]=ProbeHit(root,owner,bx,by,1,"native caption button "+id);
            }
            int tabCount=0;
            foreach(IntPtr h in children)if(IsWindowVisible(h)&&ClassName(h).Equals("Button",StringComparison.OrdinalIgnoreCase)&&GetDlgCtrlID(h)>=100){
                Rect r;if(!GetWindowRect(h,out r)||r.W<1||r.H<1)continue;
                int bx=r.Left+r.W/2,by=r.Top+r.H/2;
                if(y>=r.Top&&y<r.Bottom&&Contains(client,bx,by)){
                    hits["tab_control_"+GetDlgCtrlID(h)]=ProbeHit(root,owner,bx,by,1,"native tab button");tabCount++;
                }
            }
            if(tabCount<1)throw new InvalidOperationException("No actual tab button in caption strip");
            // Retained native resize frame: probe only measured nonclient strips,
            // not an assumed DWM invisible border or a random interior pixel.
            if(client.Left<=outer.Left||client.Top<=outer.Top||client.Right>=outer.Right||client.Bottom>=outer.Bottom)
                throw new InvalidOperationException("Normal client lacks a retained native resize frame: outer="+String.Join(",",Edges(outer))+" client="+String.Join(",",Edges(client)));
            int topFrame=client.Top-outer.Top,bottomFrame=outer.Bottom-client.Bottom;
            if(Math.Abs(topFrame-bottomFrame)>2)
                throw new InvalidOperationException("Former separate caption still occupies nonclient height: top="+topFrame+" bottom="+bottomFrame);
            hits["top_frame_px"]=topFrame;hits["bottom_frame_px"]=bottomFrame;
            int cx=client.Left+client.W/2,cy=client.Top+client.H/2;
            hits["left_edge"]=ProbeHit(root,owner,outer.Left+(client.Left-outer.Left-1)/2,cy,10,"left resize edge");
            hits["right_edge"]=ProbeHit(root,owner,client.Right+(outer.Right-client.Right-1)/2,cy,11,"right resize edge");
            hits["top_edge"]=ProbeHit(root,owner,cx,outer.Top+(client.Top-outer.Top-1)/2,12,"top resize edge");
            hits["bottom_edge"]=ProbeHit(root,owner,cx,client.Bottom+(outer.Bottom-client.Bottom-1)/2,15,"bottom resize edge");
            return hits;
        }finally{SetThreadDpiAwarenessContext(old);}
    }
    public static bool Minimized(IntPtr root,uint owner){Host(root,owner);return IsIconic(root);}
    public static void Minimize(IntPtr root,uint owner){Host(root,owner);if(!ShowWindowAsync(root,6))throw new InvalidOperationException("Owned minimize failed");}
    public static void Restore(IntPtr root,uint owner){Host(root,owner);if(!ShowWindowAsync(root,9))throw new InvalidOperationException("Owned restore failed");}
    // Exact previously recorded tab container while minimized. The root may
    // have icon-sized geometry, but its CEF child's usable viewport must not.
    public static long[] RetainedWhileMinimized(IntPtr root,uint owner,long container){
        var old=DpiContext();try{
            Host(root,owner);if(!IsIconic(root))throw new InvalidOperationException("Expected minimized root for retention probe");
            IntPtr pane=new IntPtr(container);
            if(!Owned(pane,owner)||GetParent(pane)!=root||ClassName(pane)!="ChromeRustTabContainer")
                throw new InvalidOperationException("Exact prior tab container missing while minimized");
            Rect pr,screen;if(!GetClientRect(pane,out pr)||!GetWindowRect(pane,out screen))throw new InvalidOperationException("Minimized tab geometry unavailable");
            // Ancestor visibility can change on minimize. Check only actual
            // bounds of the owned direct CEF child, without showing or moving it.
            foreach(IntPtr child in Children(pane,owner)){
                Rect r;if(GetWindowRect(child,out r)&&Math.Abs(r.Left-screen.Left)<=2&&Math.Abs(r.Top-screen.Top)<=2&&Math.Abs(r.W-pr.W)<=2&&Math.Abs(r.H-pr.H)<=2)
                    return new long[]{container,pr.W,pr.H,r.W,r.H};
            }
            throw new InvalidOperationException("Native CEF child no longer fills retained minimized container "+pr.W+"x"+pr.H);
        }finally{SetThreadDpiAwarenessContext(old);}
    }
    // Actual visible native viewport bottom, not a pure layout calculation.
    // Status toast is an overlay and must never reserve a footer in the page.
    public static long[] FooterFree(IntPtr root,uint owner){
        var old=DpiContext();try{
            long[] pane=PanePhysical(root,owner);
            Rect bounds=WindowRect(new IntPtr(pane[0])),client=ClientScreen(root);
            if(Math.Abs(bounds.Bottom-client.Bottom)>1)throw new InvalidOperationException("CEF viewport reserves a bottom strip: "+bounds.Bottom+" vs root client "+client.Bottom);
            return new long[]{bounds.Bottom,client.Bottom,pane[2],pane[4]};
        }finally{SetThreadDpiAwarenessContext(old);}
    }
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
