// Native minimize/restore of exactly the known isolated test window.
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class ChromeRustQaMediaWindow
{
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr hwnd, int how);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", EntryPoint="GetClassNameW", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern int GetClassNameW(IntPtr hwnd, StringBuilder value, int capacity);
    static void Check(IntPtr hwnd, uint owner)
    {
        uint actual;
        var name = new StringBuilder(128);
        if (hwnd == IntPtr.Zero || !IsWindow(hwnd) || GetWindowThreadProcessId(hwnd, out actual) == 0 ||
            actual != owner || GetClassNameW(hwnd, name, name.Capacity) == 0 ||
            name.ToString() != "ChromeRustHostWindow")
            throw new InvalidOperationException("Expected exact owned fixture host.");
    }
    public static bool Iconic(IntPtr hwnd, uint owner)
    {
        Check(hwnd, owner);
        return IsIconic(hwnd);
    }
    public static void Minimize(IntPtr hwnd, uint owner)
    {
        Check(hwnd, owner);
        if (!ShowWindowAsync(hwnd, 6)) throw new InvalidOperationException("Minimize failed.");
    }
    public static void Restore(IntPtr hwnd, uint owner)
    {
        Check(hwnd, owner);
        if (!ShowWindowAsync(hwnd, 9)) throw new InvalidOperationException("Restore failed.");
    }
}
