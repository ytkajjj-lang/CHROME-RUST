// Explicitly owned installer windows only. No foreground control, hooks, global keyboard input,
// clipboard, or reading captions from unrelated processes.
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class InstallerQaNative
{
    const uint Flags = 1 | 2 | 32;
    const uint Timeout = 1500;
    delegate bool EnumProc(IntPtr hwnd, IntPtr state);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc fn, IntPtr state);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr root, EnumProc fn, IntPtr state);
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsChild(IntPtr root, IntPtr child);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", EntryPoint="GetClassNameW", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern int GetClassName(IntPtr hwnd, StringBuilder value, int capacity);
    [DllImport("user32.dll", EntryPoint="GetWindowTextW", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern int GetWindowText(IntPtr hwnd, StringBuilder value, int capacity);
    [DllImport("user32.dll", EntryPoint="SendMessageTimeoutW", ExactSpelling=true, SetLastError=true, CharSet=CharSet.Unicode)]
    static extern IntPtr GetTextMessage(IntPtr hwnd, uint msg, UIntPtr w, [Out] StringBuilder text, uint flags, uint timeout, out UIntPtr result);
    [DllImport("user32.dll", EntryPoint="SendMessageTimeoutW", ExactSpelling=true, SetLastError=true)]
    static extern IntPtr SendMessage(IntPtr hwnd, uint msg, UIntPtr w, IntPtr l, uint flags, uint timeout, out UIntPtr result);

    [DllImport("user32.dll", EntryPoint="PostMessageW", ExactSpelling=true, SetLastError=true)]
    static extern bool PostMessage(IntPtr hwnd, uint msg, UIntPtr w, IntPtr l);

    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hwnd);

    public sealed class Control
    {
        public long Handle;
        public string ClassName, Text;
        public bool Enabled;
    }
    public sealed class Window
    {
        public long Handle;
        public uint Owner;
        public string ClassName, Title;
        public bool Visible;
        public Control[] Controls;
    }
    static bool Owned(IntPtr hwnd, uint owner)
    {
        uint actual;
        return hwnd != IntPtr.Zero && IsWindow(hwnd) &&
            GetWindowThreadProcessId(hwnd, out actual) != 0 && actual == owner;
    }
    static string Class(IntPtr hwnd)
    {
        StringBuilder text = new StringBuilder(128);
        GetClassName(hwnd, text, text.Capacity);
        return text.ToString();
    }
    static string Caption(IntPtr hwnd)
    {
        StringBuilder text = new StringBuilder(4096);
        GetWindowText(hwnd,text,text.Capacity);
        return text.ToString();
    }
    static string ChildText(IntPtr hwnd)
    {
        StringBuilder text = new StringBuilder(32768);
        UIntPtr result;
        if (GetTextMessage(hwnd,0x000D,(UIntPtr)text.Capacity,text,Flags,Timeout,out result) == IntPtr.Zero)
            return "";
        return text.ToString();
    }
    static bool ButtonClass(string cls)
    {
        return cls == "Button" || cls == "TButton" || cls == "TNewButton";
    }
    public static string Normalize(string caption) { return caption.Replace("&","").Trim(); }
    public static Window[] Snapshot(uint[] owners)
    {
        HashSet<uint> ids = new HashSet<uint>(owners);
        List<Window> result = new List<Window>();
        EnumWindows(delegate(IntPtr hwnd, IntPtr state) {
            uint owner;
            // Do not inspect foreign titles or child trees.
            if (GetWindowThreadProcessId(hwnd, out owner) == 0 || !ids.Contains(owner)) return true;
            if (!Owned(hwnd,owner)) return true;
            string cls = Class(hwnd);
            // Only standard Inno Wizard/progress and Win32 confirmation dialogs.
            bool visible = IsWindowVisible(hwnd);
            bool recognized = cls == "TWizardForm" || cls == "TUninstallProgressForm" || cls == "#32770";
            List<Control> controls = new List<Control>();
            if (visible && recognized) EnumChildWindows(hwnd, delegate(IntPtr child, IntPtr unused) {
                if (controls.Count >= 512) return false;
                if (!Owned(child,owner) || !IsChild(hwnd,child) || !IsWindowVisible(child))
                    return true;
                string c = Class(child);
                bool read = ButtonClass(c) || c == "Static" || c == "Edit" ||
                    c == "TEdit" || c == "TNewEdit" || c == "TPathEdit" || c == "TNewPathEdit" ||
                    c == "TNewStaticText" || c == "TStaticText" || c == "TMemo" ||
                    c == "TNewMemo" || c == "TRichEditViewer" || c == "TNewCheckBox" ||
                    c == "TCheckBox";
                controls.Add(new Control { Handle=child.ToInt64(), ClassName=c,
                    Text=read ? ChildText(child) : "", Enabled=IsWindowEnabled(child) });
                return true;
            },IntPtr.Zero);
            result.Add(new Window { Handle=hwnd.ToInt64(), Owner=owner, ClassName=cls,
                Title=Caption(hwnd), Visible=visible, Controls=controls.ToArray() });
            return true;
        },IntPtr.Zero);
        return result.ToArray();
    }
    public static void Click(Window window, Control control, string expectedCaption)
    {
        IntPtr root=new IntPtr(window.Handle), child=new IntPtr(control.Handle);
        if (!Owned(root,window.Owner) || !IsWindowVisible(root) || Class(root)!=window.ClassName ||
            Caption(root)!=window.Title || !Owned(child,window.Owner) || !IsChild(root,child) ||
            !IsWindowVisible(child) || !IsWindowEnabled(child) || !ButtonClass(Class(child)) ||
            Normalize(ChildText(child))!=expectedCaption)
            throw new InvalidOperationException("Installer button no longer matches owned snapshot");
        // VCL's button handler may remain active throughout installation.
        // Post only once to the just-validated owned button; the next observed
        // wizard state proves delivery. Never retry a click on uncertainty.
        SetForegroundWindow(root); // best effort on the disposable hosted test desktop
        if (!PostMessage(child,0x00F5,UIntPtr.Zero,IntPtr.Zero))
            throw new InvalidOperationException("Owned BM_CLICK could not be queued");
    }
}
