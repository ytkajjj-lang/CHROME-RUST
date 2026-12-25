// QA-only, explicit process/window ownership. Never enumerates top-level windows or sends global input.
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class ChromeRustQaWin32
{
    const uint AbortIfHung = 0x0002, Block = 0x0001, ErrorOnExit = 0x0020;
    const uint TimeoutMs = 3000;
    const uint WmGetText = 0x000d, WmSetText = 0x000c, WmKeyDown = 0x0100, WmKeyUp = 0x0101;
    const uint BmClick = 0x00f5, GwChild = 5, GwNext = 2;

    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr hwnd, uint relation);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr hwnd, int id);
    [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr hwnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", EntryPoint="GetClassNameW", CharSet=CharSet.Unicode, ExactSpelling=true)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder value, int capacity);
    [DllImport("user32.dll", EntryPoint="SendMessageTimeoutW", ExactSpelling=true, SetLastError=true)]
    static extern IntPtr Message(IntPtr hwnd, uint msg, UIntPtr w, IntPtr l, uint flags, uint timeout, out UIntPtr result);
    [DllImport("user32.dll", EntryPoint="SendMessageTimeoutW", ExactSpelling=true, SetLastError=true, CharSet=CharSet.Unicode)]
    static extern IntPtr SetTextMessage(IntPtr hwnd, uint msg, UIntPtr w, string text, uint flags, uint timeout, out UIntPtr result);
    [DllImport("user32.dll", EntryPoint="SendMessageTimeoutW", ExactSpelling=true, SetLastError=true, CharSet=CharSet.Unicode)]
    static extern IntPtr GetTextMessage(IntPtr hwnd, uint msg, UIntPtr w, [Out] StringBuilder text, uint flags, uint timeout, out UIntPtr result);

    static bool Owned(IntPtr hwnd, uint expectedPid)
    {
        uint actual;
        return hwnd != IntPtr.Zero && IsWindow(hwnd) &&
            GetWindowThreadProcessId(hwnd, out actual) != 0 && actual == expectedPid;
    }
    static string ClassName(IntPtr hwnd)
    {
        StringBuilder text = new StringBuilder(128);
        return GetClassNameW(hwnd, text, text.Capacity) != 0 ? text.ToString() : "";
    }
    static void CheckHost(IntPtr root, uint owner)
    {
        if (!Owned(root, owner) || ClassName(root) != "ChromeRustHostWindow" ||
            !IsWindowVisible(root))
            throw new InvalidOperationException("Expected visible process-owned ChromeRustHostWindow");
    }
    static void CheckChild(IntPtr root, uint owner, IntPtr child, string expectedClass)
    {
        CheckHost(root, owner);
        if (!Owned(child, owner) || GetParent(child) != root ||
            !String.Equals(ClassName(child), expectedClass, StringComparison.OrdinalIgnoreCase) ||
            !IsWindowVisible(child) || !IsWindowEnabled(child))
            throw new InvalidOperationException("Expected enabled, visible, direct owned control: " + expectedClass);
    }
    static string ReadText(IntPtr child)
    {
        StringBuilder text = new StringBuilder(4096);
        UIntPtr result;
        if (GetTextMessage(child, WmGetText, (UIntPtr)text.Capacity, text,
             AbortIfHung|Block|ErrorOnExit, TimeoutMs, out result) == IntPtr.Zero)
             throw new InvalidOperationException("WM_GETTEXT failed/timed out");
        return text.ToString();
    }
    static void Send(IntPtr child, uint message, uint w, IntPtr l)
    {
        UIntPtr result;
        if (Message(child, message, (UIntPtr)w, l, AbortIfHung|Block|ErrorOnExit,
                    TimeoutMs, out result) == IntPtr.Zero)
            throw new InvalidOperationException("Native control message failed/timed out");
    }
    public static void ValidateRoot(IntPtr root, uint owner) { CheckHost(root, owner); }
    public static string Address(IntPtr root, uint owner)
    {
        CheckHost(root, owner);
        IntPtr edit = GetDlgItem(root, 10);
        CheckChild(root, owner, edit, "EDIT");
        return ReadText(edit);
    }
    public static void Navigate(IntPtr root, uint owner, string url)
    {
        // This is QA code: refuse even a mistakenly supplied external destination.
        Uri uri;
        if (!Uri.TryCreate(url, UriKind.Absolute, out uri) ||
            uri.Scheme != "http" || uri.Host != "127.0.0.1" ||
            !String.IsNullOrEmpty(uri.UserInfo))
            throw new InvalidOperationException("Only local fixture URLs are allowed");
        CheckHost(root, owner);
        IntPtr edit = GetDlgItem(root, 10);
        CheckChild(root, owner, edit, "EDIT");
        UIntPtr result;
        if (SetTextMessage(edit, WmSetText, UIntPtr.Zero, url, AbortIfHung|Block|ErrorOnExit,
                           TimeoutMs, out result) == IntPtr.Zero || result == UIntPtr.Zero)
            throw new InvalidOperationException("Address WM_SETTEXT failed");
        CheckChild(root, owner, edit, "EDIT");
        if (ReadText(edit) != url)
            throw new InvalidOperationException("Address edit did not accept the fixture URL");
        // Enter is delivered to this child only. app's native subclass dispatches Navigate.
        Send(edit, WmKeyDown, 13, new IntPtr(1));
        CheckChild(root, owner, edit, "EDIT");
        Send(edit, WmKeyUp, 13, new IntPtr(unchecked((long)0xC0000001)));
    }
    public static void ClickStatic(IntPtr root, uint owner, int id)
    {
        if (id != 15 && id != 16)
            throw new InvalidOperationException("Only New Tab and Close Active controls allowed");
        CheckHost(root, owner);
        IntPtr child = GetDlgItem(root, id);
        CheckChild(root, owner, child, "BUTTON");
        Send(child, BmClick, 0, IntPtr.Zero);
    }
    static List<IntPtr> DynamicButtons(IntPtr root, uint owner)
    {
        CheckHost(root, owner);
        List<IntPtr> buttons = new List<IntPtr>();
        HashSet<IntPtr> seen = new HashSet<IntPtr>();
        // Direct children only, not UI of unrelated windows or other CEF processes.
        for (IntPtr child = GetWindow(root, GwChild);
             child != IntPtr.Zero && seen.Add(child) && seen.Count <= 4096;
             child = GetWindow(child, GwNext))
        {
            if (GetParent(child) == root && Owned(child, owner) && GetDlgCtrlID(child) >= 100 &&
                ClassName(child).Equals("BUTTON", StringComparison.OrdinalIgnoreCase) &&
                IsWindowVisible(child) && IsWindowEnabled(child))
                buttons.Add(child);
        }
        return buttons;
    }
    public static int DynamicButtonCount(IntPtr root, uint owner) { return DynamicButtons(root, owner).Count; }
    public static int TitleCount(IntPtr root, uint owner, string caption)
    {
        int n = 0;
        foreach (IntPtr child in DynamicButtons(root, owner))
        {
            CheckChild(root, owner, child, "BUTTON");
            if (ReadText(child) == caption) n++;
        }
        return n;
    }
    public static void SelectTab(IntPtr root, uint owner, string caption)
    {
        if (caption != "Fixture One" && caption != "Fixture Two")
            throw new InvalidOperationException("Only fixture tab titles allowed");
        List<IntPtr> matches = new List<IntPtr>();
        foreach (IntPtr child in DynamicButtons(root, owner))
        {
            CheckChild(root, owner, child, "BUTTON");
            if (ReadText(child) == caption) matches.Add(child);
        }
        if (matches.Count != 1)
            throw new InvalidOperationException("Tab title is absent or ambiguous: " + caption);
        CheckChild(root, owner, matches[0], "BUTTON");
        if (ReadText(matches[0]) != caption)
            throw new InvalidOperationException("Tab control was recreated before click");
        Send(matches[0], BmClick, 0, IntPtr.Zero);
    }
}
