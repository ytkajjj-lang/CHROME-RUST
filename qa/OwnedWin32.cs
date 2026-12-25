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
    const uint BmClick = 0x00f5, GwChild = 5, GwNext = 2, GwOwner = 4, GwEnabledPopup = 6;

    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr hwnd, uint relation);
    [DllImport("user32.dll", EntryPoint="PostMessageW", ExactSpelling=true, SetLastError=true)]
    static extern bool PostMessage(IntPtr hwnd, uint msg, UIntPtr w, IntPtr l);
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
        if (id != 15 && id != 16 && id != 19)
            throw new InvalidOperationException("Only New Tab, Close Active and Downloads controls allowed");
        CheckHost(root, owner);
        IntPtr child = GetDlgItem(root, id);
        CheckChild(root, owner, child, "BUTTON");
        Send(child, BmClick, 0, IntPtr.Zero);
    }
    static IntPtr StateControl(IntPtr root, uint owner, int id)
    {
        if (id != 17 && id != 18 && id != 20 && id != 25)
            throw new InvalidOperationException("Only bookmark/panel/filter/exception fixture controls allowed");
        CheckHost(root, owner);
        IntPtr child = GetDlgItem(root, id);
        CheckChild(root, owner, child, "BUTTON");
        return child;
    }
    public static void ClickStateControl(IntPtr root, uint owner, int id)
    {
        Send(StateControl(root, owner, id), BmClick, 0, IntPtr.Zero);
    }
    public static string StateControlText(IntPtr root, uint owner, int id)
    {
        return ReadText(StateControl(root, owner, id));
    }
    // Do not enumerate top-level windows or act on arbitrary modal prompts. Only
    // the exact shutdown warning owned by our verified browser host is accepted.
    public static bool ConfirmOwnedExit(IntPtr root, uint owner)
    {
        CheckHost(root, owner);
        IntPtr dialog = GetWindow(root, GwEnabledPopup);
        if (dialog == IntPtr.Zero || dialog == root) return false;
        if (!Owned(dialog, owner) || GetWindow(dialog, GwOwner) != root ||
            ClassName(dialog) != "#32770" || !IsWindowVisible(dialog) ||
            ReadText(dialog) != "Chrome-Rust")
            throw new InvalidOperationException("Unexpected owned modal; not confirmed");
        const string expected = "\u0417\u0430\u043a\u0440\u044b\u0442\u044c \u0431\u0440\u0430\u0443\u0437\u0435\u0440? \u0410\u043a\u0442\u0438\u0432\u043d\u044b\u0435 \u0437\u0430\u0433\u0440\u0443\u0437\u043a\u0438 \u0431\u0443\u0434\u0443\u0442 \u043e\u0442\u043c\u0435\u043d\u0435\u043d\u044b; \u043d\u0435\u0441\u043e\u0445\u0440\u0430\u043d\u0451\u043d\u043d\u044b\u0435 \u0434\u0430\u043d\u043d\u044b\u0435 \u0441\u0442\u0440\u0430\u043d\u0438\u0446 \u043c\u043e\u0433\u0443\u0442 \u0431\u044b\u0442\u044c \u043f\u043e\u0442\u0435\u0440\u044f\u043d\u044b. \u0421\u0435\u0441\u0441\u0438\u044f \u0432\u043a\u043b\u0430\u0434\u043e\u043a \u0441\u043e\u0445\u0440\u0430\u043d\u044f\u0435\u0442\u0441\u044f.";
        bool verifiedText = false;
        HashSet<IntPtr> seen = new HashSet<IntPtr>();
        for (IntPtr child = GetWindow(dialog, GwChild);
             child != IntPtr.Zero && seen.Add(child) && seen.Count <= 64;
             child = GetWindow(child, GwNext))
        {
            if (GetParent(child) == dialog && Owned(child, owner) &&
                ClassName(child).Equals("STATIC", StringComparison.OrdinalIgnoreCase) &&
                ReadText(child) == expected) verifiedText = true;
        }
        if (!verifiedText) throw new InvalidOperationException("Unexpected exit prompt text; not confirmed");
        IntPtr yes = GetDlgItem(dialog, 6); // IDYES: standard MB_YESNO button
        if (!Owned(yes, owner) || GetParent(yes) != dialog || !IsWindowVisible(yes) ||
            !IsWindowEnabled(yes) || !ClassName(yes).Equals("BUTTON", StringComparison.OrdinalIgnoreCase) ||
            GetWindow(dialog, GwOwner) != root || !Owned(dialog, owner))
            throw new InvalidOperationException("Expected owned enabled exit confirmation button");
        // Post only to this proven child; the synchronous BM_CLICK variant may
        // report ERRORONEXIT as the MessageBox destroys the button during close.
        if (!PostMessage(yes, BmClick, UIntPtr.Zero, IntPtr.Zero))
            throw new InvalidOperationException("Posting exit confirmation failed");
        return true;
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
    public static string DownloadCaption(IntPtr root, uint owner, string filename, string state)
    {
        if (filename != "fixture-16m.bin" && filename != "fixture-fast-16m.bin")
            throw new InvalidOperationException("Only local fixture names are allowed");
        if (state != "Загружается" && state != "Пауза" && state != "Готово" && state != "Отменена")
            throw new InvalidOperationException("Only fixture download states are allowed");
        string prefix = filename + " · " + state + " · ";
        List<string> matches = new List<string>();
        foreach (IntPtr child in DynamicButtons(root, owner))
        {
            CheckChild(root, owner, child, "BUTTON");
            string text = ReadText(child);
            if (text.StartsWith(prefix, StringComparison.Ordinal)) matches.Add(text);
        }
        // Never select ambiguous rows. The caller only tests one active item.
        return matches.Count == 1 ? matches[0] : "";
    }
    public static bool DownloadCommandAvailable(IntPtr root, uint owner, string caption)
    {
        if (caption != "Пауза" && caption != "Продолжить" && caption != "Отмена")
            throw new InvalidOperationException("Only local download controls allowed");
        int count = 0;
        foreach (IntPtr child in DynamicButtons(root, owner))
        {
            CheckChild(root, owner, child, "BUTTON");
            if (ReadText(child) == caption) count++;
        }
        return count == 1;
    }
    public static void DownloadCommand(IntPtr root, uint owner, string caption)
    {
        if (caption != "Пауза" && caption != "Продолжить" && caption != "Отмена")
            throw new InvalidOperationException("Only download playback commands allowed");
        List<IntPtr> matches = new List<IntPtr>();
        foreach (IntPtr child in DynamicButtons(root, owner))
        {
            CheckChild(root, owner, child, "BUTTON");
            if (ReadText(child) == caption) matches.Add(child);
        }
        if (matches.Count != 1) throw new InvalidOperationException("Download control absent/ambiguous: " + caption);
        CheckChild(root, owner, matches[0], "BUTTON");
        if (ReadText(matches[0]) != caption) throw new InvalidOperationException("Download control was recreated");
        Send(matches[0], BmClick, 0, IntPtr.Zero);
    }
}
