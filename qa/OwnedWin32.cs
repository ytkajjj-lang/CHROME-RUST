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
    [DllImport("kernel32.dll",SetLastError=true)]
    static extern bool IsWow64Process2(IntPtr process,out ushort machine,out ushort native);
    public static void AssertHostedProcessMachine(IntPtr process,bool expectX86) {
        ushort machine,native;
        if(!IsWow64Process2(process,out machine,out native) || native!=0x8664 ||
           (expectX86 ? machine!=0x014c : machine!=0))
            throw new InvalidOperationException("Actual hosted browser process architecture does not match expected AMD64/WOW64.");
    }
    public static void ValidateRoot(IntPtr root, uint owner) { CheckHost(root, owner); }
    // Actual native custom caption HWNDs, never arbitrary WM_SYSCOMMAND targets.
    static IntPtr CaptionControl(IntPtr root, uint owner, int id) {
        if(id!=7 && id!=8 && id!=9) throw new InvalidOperationException("Only caption controls allowed");
        CheckHost(root,owner);
        IntPtr child=GetDlgItem(root,id);
        if(!Owned(child,owner)||GetParent(child)!=root||GetDlgCtrlID(child)!=id||!ClassName(child).Equals("BUTTON",StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Unexpected native caption button ownership/class/ID: "+id);
        return child;
    }
    static string CaptionLabel(int id,bool maximized) {
        return id==7?"Свернуть окно":id==8?(maximized?"Восстановить размер окна":"Развернуть окно"):"Закрыть окно";
    }
    public static bool CaptionVisibility(IntPtr root,uint owner,bool visible) {
        for(int id=7;id<=9;id++) if(IsWindowVisible(CaptionControl(root,owner,id))!=visible) return false;
        return true;
    }
    public static bool CaptionMatches(IntPtr root,uint owner,bool maximized) {
        for(int id=7;id<=9;id++) {
            IntPtr child=CaptionControl(root,owner,id);
            if(!IsWindowVisible(child)||!IsWindowEnabled(child)||ReadText(child)!=CaptionLabel(id,maximized)) return false;
        }
        return true;
    }
    public static void ClickCaption(IntPtr root,uint owner,int id,bool maximized) {
        IntPtr child=CaptionControl(root,owner,id);
        CheckChild(root,owner,child,"BUTTON");
        if(ReadText(child)!=CaptionLabel(id,maximized)) throw new InvalidOperationException("Unexpected native caption button name/state: "+id);
        if(id==9) {
            // Post BM_CLICK only to this exact verified button, because normal
            // teardown may destroy its HWND before SendMessageTimeout returns.
            if(!PostMessage(child,BmClick,UIntPtr.Zero,IntPtr.Zero)) throw new InvalidOperationException("Native caption close BM_CLICK failed");
        } else Send(child,BmClick,0,IntPtr.Zero);
    }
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
        EnterOwnedAddress(root,owner,url);
    }
    static void EnterOwnedAddress(IntPtr root,uint owner,string url)
    {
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
    public static void AttemptDeniedFixtureAddress(IntPtr root,uint owner,string kind,string qaDirectory) {
        // Not a general non-HTTP navigation helper. Only the single unregistered
        // inert marker or a nonexistent file beneath this fresh QA temp root.
        string full=System.IO.Path.GetFullPath(qaDirectory);
        string parent=System.IO.Path.GetFullPath(System.IO.Path.GetTempPath()).TrimEnd('\\','/');
        if(!String.Equals(System.IO.Path.GetDirectoryName(full),parent,StringComparison.OrdinalIgnoreCase)||
           !System.Text.RegularExpressions.Regex.IsMatch(System.IO.Path.GetFileName(full),@"^ChromeRust-QA-[a-f0-9]{32}$")||
           !System.IO.Directory.Exists(full)||
           (System.IO.File.GetAttributes(full)&System.IO.FileAttributes.ReparsePoint)!=0)
            throw new InvalidOperationException("Expected fresh isolated QA temp directory");
        string input;
        if(kind=="marker") input="chromerust-marker:ignored";
        else if(kind=="file") {
            string path=System.IO.Path.Combine(full,"never-created-security-marker.txt");
            if(System.IO.File.Exists(path)||System.IO.Directory.Exists(path))
                throw new InvalidOperationException("Marker path must be nonexistent");
            Uri uri=new Uri(path);
            if(!uri.IsFile||uri.IsUnc||!String.IsNullOrEmpty(uri.Host))
                throw new InvalidOperationException("Expected local nonexistent fixture file only");
            input=uri.AbsoluteUri;
        } else throw new InvalidOperationException("Only inert security fixture markers allowed");
        EnterOwnedAddress(root,owner,input);
    }
    static IntPtr StatusControl(IntPtr root,uint owner) {
        CheckHost(root,owner);
        IntPtr child=GetDlgItem(root,11);
        if(!Owned(child,owner)||GetParent(child)!=root||GetDlgCtrlID(child)!=11||
           !ClassName(child).Equals("STATIC",StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Expected exact owned status STATIC");
        return child;
    }
    public static string SecurityStatus(IntPtr root,uint owner) { return ReadText(StatusControl(root,owner)); }
    public static bool StatusVisible(IntPtr root,uint owner) { return IsWindowVisible(StatusControl(root,owner)); }
    public static bool IdleStatusHidden(IntPtr root,uint owner) {
        IntPtr child=StatusControl(root,owner);
        string text=ReadText(child);
        return !IsWindowVisible(child)&&(text=="Готово."||text=="Готово");
    }
    delegate bool OwnedWindowEnum(IntPtr hwnd,IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(OwnedWindowEnum fn,IntPtr data);
    public static int OwnedVisibleTopLevelCount(IntPtr root,uint owner) {
        CheckHost(root,owner);
        int count=0;
        // Filter ownership immediately; never read unrelated class/caption/content.
        if(!EnumWindows(delegate(IntPtr hwnd,IntPtr data) {
            uint actual;
            if(GetWindowThreadProcessId(hwnd,out actual)!=0 && actual==owner &&
               Owned(hwnd,owner)&&IsWindowVisible(hwnd)) count++;
            return true;
        },IntPtr.Zero))
            throw new InvalidOperationException("Owned top-level count unavailable");
        return count;
    }
    // Privacy QA uses only fixed native commands in the owned process and
    // exact local fixture pages. Never send global input or inspect DOM/data.
    public static void OpenPrivacyCategory(IntPtr root,uint owner) {
        if(!SettingsPanelOpen(root,owner)) throw new InvalidOperationException("Settings panel is not visible");
        IntPtr child=GetDlgItem(root,51);
        CheckChild(root,owner,child,"BUTTON");
        string caption=ReadText(child);
        if(caption=="Раздел Защита (выбран)") return;
        if(caption!="Раздел Защита") throw new InvalidOperationException("Unexpected privacy category caption");
        Send(child,BmClick,0,IntPtr.Zero);
    }
    public static bool PrivacyCategoryReady(IntPtr root,uint owner) {
        if(!SettingsPanelOpen(root,owner)) return false;
        IntPtr category=GetDlgItem(root,51);
        CheckChild(root,owner,category,"BUTTON");
        if(ReadText(category)!="Раздел Защита (выбран)") return false;
        // The extra first privacy rows may place cookie/cache/DevTools below
        // the fold. Each actual action must be revealed and verified separately.
        IntPtr child=ExactButton(root,owner,94);
        return KnownRowLabel(94,ReadText(child));
    }
    public static void PostPrivacyAction(IntPtr root,uint owner,string kind) {
        if(!PrivacyCategoryReady(root,owner)) throw new InvalidOperationException("Privacy category not ready");
        Uri url;
        if(!Uri.TryCreate(Address(root,owner),UriKind.Absolute,out url)||url.Scheme!="http"||url.Host!="127.0.0.1"||
           !String.IsNullOrEmpty(url.UserInfo)||!String.IsNullOrEmpty(url.Query)||!String.IsNullOrEmpty(url.Fragment)||
           !(url.AbsolutePath=="/one"||url.AbsolutePath=="/history-error"||
             System.Text.RegularExpressions.Regex.IsMatch(url.AbsolutePath,@"^/privacy-(read-[ab]|cache-[123])$")))
            throw new InvalidOperationException("Only the owned local privacy fixture page is allowed");
        int id;string caption;
        if(kind=="connection") {id=93;caption="Показать информацию о защите текущей страницы";}
        else if(kind=="cookies") {id=94;caption="Удалить файлы cookies этого браузера (с подтверждением)";}
        else if(kind=="cache") {id=95;caption="Очистить HTTP-кэш этого браузера (с подтверждением)";}
        else if(kind=="devtools") {id=96;caption="Открыть средства разработчика текущей страницы";}
        else throw new InvalidOperationException("Unexpected privacy QA action");
        IntPtr child=GetDlgItem(root,id);
        CheckChild(root,owner,child,"BUTTON");
        if(ReadText(child)!=caption) throw new InvalidOperationException("Unexpected privacy action caption");
        if(!PostMessage(child,BmClick,UIntPtr.Zero,IntPtr.Zero)) throw new InvalidOperationException("Posting native privacy command failed");
    }
    static IntPtr PrivacyDialog(IntPtr root,uint owner,string caption) {
        CheckHost(root,owner);
        IntPtr dialog=GetWindow(root,GwEnabledPopup);
        if(dialog==IntPtr.Zero||dialog==root) return IntPtr.Zero;
        if(!Owned(dialog,owner)||GetWindow(dialog,GwOwner)!=root||ClassName(dialog)!="#32770"||
           !IsWindowVisible(dialog)||ReadText(dialog)!=caption)
            throw new InvalidOperationException("Unexpected owned modal; not accepted");
        return dialog;
    }
    static bool PrivacyDialogText(IntPtr dialog,uint owner,string[] exactTexts) {
        var seen=new HashSet<IntPtr>();
        for(IntPtr child=GetWindow(dialog,GwChild);child!=IntPtr.Zero&&seen.Add(child)&&seen.Count<=64;child=GetWindow(child,GwNext)) {
            if(GetParent(child)!=dialog||!Owned(child,owner)||!ClassName(child).Equals("STATIC",StringComparison.OrdinalIgnoreCase)) continue;
            string text=ReadText(child).Replace("\r\n","\n");
            foreach(string expected in exactTexts) if(text==expected) return true;
        }
        return false;
    }
    static void PressOwnedPrivacyDialog(IntPtr root,uint owner,IntPtr dialog,int id) {
        IntPtr button=GetDlgItem(dialog,id);
        if(!Owned(dialog,owner)||GetWindow(dialog,GwOwner)!=root||!Owned(button,owner)||GetParent(button)!=dialog||
           !IsWindowVisible(button)||!IsWindowEnabled(button)||!ClassName(button).Equals("BUTTON",StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Expected exact owned dialog button");
        if(!PostMessage(button,BmClick,UIntPtr.Zero,IntPtr.Zero)) throw new InvalidOperationException("Posting privacy modal response failed");
    }
    public static bool ConfirmOwnedPrivacy(IntPtr root,uint owner,string kind,bool confirm) {
        string expected;
        if(kind=="cookies") expected="Удалить все cookies ТОЛЬКО текущего профиля Chrome-Rust? Некоторые сайты потребуют повторный вход. Закладки, история, загрузки и другие данные не очищаются; открытые страницы могут создать cookies снова.";
        else if(kind=="cache") expected="Очистить только HTTP-кэш текущего профиля Chrome-Rust? Cookies, закладки, история, загрузки, IndexedDB и service workers не удаляются.";
        else throw new InvalidOperationException("Unexpected privacy confirmation type");
        IntPtr dialog=PrivacyDialog(root,owner,"Chrome-Rust");
        if(dialog==IntPtr.Zero) return false;
        if(!PrivacyDialogText(dialog,owner,new[]{expected})) throw new InvalidOperationException("Wrong privacy confirmation; not clicked");
        PressOwnedPrivacyDialog(root,owner,dialog,confirm?6:7); // IDYES / IDNO
        return true;
    }
    // MB_OK is informational only. Windows may expose its button after the
    // dialog text, and GetDlgItem(IDOK) is not sufficient on every host.
    // Resolve only the unique, exact OK pushbutton on this verified owned dialog;
    // never fall back to a general keyboard event or arbitrary dialog command.
    static bool PressVerifiedInformationalOk(IntPtr root,uint owner,IntPtr dialog,string[] exactTexts,string dialogCaption="Chrome-Rust — сведения о соединении") {
        const int IDOK=1;
        const uint DM_GETDEFID=0x0400, DC_HASDEFID=0x534b;
        if(!Owned(dialog,owner)||GetWindow(dialog,GwOwner)!=root||ClassName(dialog)!="#32770"||
           !IsWindowVisible(dialog)||ReadText(dialog)!=dialogCaption||
           !PrivacyDialogText(dialog,owner,exactTexts))
            throw new InvalidOperationException("Informational privacy dialog identity changed");
        var buttons=new List<IntPtr>();
        var seen=new HashSet<IntPtr>();
        for(IntPtr child=GetWindow(dialog,GwChild);child!=IntPtr.Zero&&seen.Add(child)&&seen.Count<=64;child=GetWindow(child,GwNext)) {
            if(Owned(child,owner)&&GetParent(child)==dialog&&ClassName(child).Equals("BUTTON",StringComparison.OrdinalIgnoreCase))
                buttons.Add(child);
        }
        // Bounded Wait-Until in privacy-controls.ps1 retries while native
        // MessageBox is still constructing the exact child. Hidden template
        // controls are not actionable; require exactly one visible pushbutton.
        var visible=buttons.FindAll(b=>IsWindowVisible(b));
        if(visible.Count==0) return false;
        if(visible.Count!=1) throw new InvalidOperationException("Expected one visible owned MB_OK button, found "+visible.Count);
        IntPtr button=visible[0];
        if(!IsWindowEnabled(button)) return false;
        string caption=ReadText(button).Replace("&","").Trim();
        int actualId=GetDlgCtrlID(button);
        if(!caption.Equals("OK",StringComparison.OrdinalIgnoreCase)&&!caption.Equals("ОК",StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Unexpected MB_OK caption for owned button ID "+actualId);
        IntPtr idOk=GetDlgItem(dialog,IDOK);
        // Query the documented default-pushbutton identity, not a guessed
        // control index. It can corroborate an otherwise non-IDOK child ID.
        UIntPtr result;
        int defaultId=-1;
        if(Message(dialog,DM_GETDEFID,UIntPtr.Zero,IntPtr.Zero,AbortIfHung|Block|ErrorOnExit,TimeoutMs,out result)!=IntPtr.Zero) {
            ulong raw=result.ToUInt64();
            if(((raw>>16)&0xffff)==DC_HASDEFID) defaultId=(int)(raw&0xffff);
        }
        if(actualId!=IDOK&&defaultId!=actualId) {
            // IDCANCEL is the only additional standard dismiss ID accepted,
            // only in the precisely verified, non-consent MB_OK dialog above
            // with one visible direct button labelled exactly OK. Never do
            // this for a confirmation prompt or any other dialog.
            if(actualId!=2)
                throw new InvalidOperationException("Unexpected owned MB_OK control ID "+actualId+", default ID "+defaultId);
        }
        if(!Owned(dialog,owner)||GetWindow(dialog,GwOwner)!=root||!Owned(button,owner)||GetParent(button)!=dialog||
           !IsWindowVisible(button)||!IsWindowEnabled(button)||!ClassName(button).Equals("BUTTON",StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Verified informational OK button changed before click");
        // This is the only clicked HWND. Log only synthetic, fixture-native
        // identity details for diagnosing the prior failed lookup.
        Console.WriteLine("Informational MB_OK verified: child_id="+actualId+" default_id="+defaultId+" owned_buttons="+buttons.Count+" idok_lookup_matched="+(idOk==button));
        if(!PostMessage(button,BmClick,UIntPtr.Zero,IntPtr.Zero)) throw new InvalidOperationException("Posting verified MB_OK click failed");
        return true;
    }
    public static bool DismissConnectionDiagnostic(IntPtr root,uint owner,string expectedUrl,bool neutral) {
        Uri uri;
        if(!Uri.TryCreate(expectedUrl,UriKind.Absolute,out uri)||uri.Host!="127.0.0.1"||uri.Scheme!="http"||
           !String.IsNullOrEmpty(uri.UserInfo)||!String.IsNullOrEmpty(uri.Query)||!String.IsNullOrEmpty(uri.Fragment)||
           (neutral?uri.AbsolutePath!="/history-error":uri.AbsolutePath!="/one"))
            throw new InvalidOperationException("Unexpected connection fixture identity");
        IntPtr dialog=PrivacyDialog(root,owner,"Chrome-Rust — сведения о соединении");
        if(dialog==IntPtr.Zero) return false;
        string[] exact;
        if(neutral) {
            exact=new[]{"Соединение текущего документа ещё не подтверждено CEF. Это не проверка репутации сайта."};
        } else {
            // Exactly the committed local /one main response; only the
            // measured duration is variable. Reject missing, arbitrary or
            // implausible values, and never accept extra text or other URLs.
            const string middle="\nHTTP: соединение не зашифровано TLS.\nHTTP-статус основного документа: 200.\nНаблюдаемая длительность загрузки: ";
            const string suffix=" мс (от последнего допуска основного перехода до завершения загрузки).\nЭто не DNS, RTT или скорость сети.\nЭто снимок состояния соединения, а не проверка безопасности сайта, файлов или репутации.";
            string origin=uri.GetLeftPart(UriPartial.Authority);
            string[] prefixes={"Сайт: "+origin+middle,"Сайт: "+uri.Authority+middle,"Сайт: "+origin+"/"+middle};
            var matches=new List<string>();var seen=new HashSet<IntPtr>();long observed=-1;
            for(IntPtr h=GetWindow(dialog,GwChild);h!=IntPtr.Zero&&seen.Add(h)&&seen.Count<=64;h=GetWindow(h,GwNext)) {
                if(GetParent(h)!=dialog||!Owned(h,owner)||!ClassName(h).Equals("STATIC",StringComparison.OrdinalIgnoreCase))continue;
                string text=ReadText(h).Replace("\r\n","\n");
                foreach(string prefix in prefixes) {
                    if(!text.StartsWith(prefix,StringComparison.Ordinal)||!text.EndsWith(suffix,StringComparison.Ordinal)||text.Length<=prefix.Length+suffix.Length)continue;
                    string raw=text.Substring(prefix.Length,text.Length-prefix.Length-suffix.Length);long ms;
                    if(!System.Text.RegularExpressions.Regex.IsMatch(raw,@"\A[0-9]{1,6}\z")||!Int64.TryParse(raw,out ms)||ms<0||ms>300000)continue;
                    if(!matches.Contains(text)){matches.Add(text);observed=ms;}
                }
            }
            if(matches.Count!=1)throw new InvalidOperationException("Exact local HTTP 200 / observed load interval absent or ambiguous; dialog untouched");
            Console.WriteLine("Connection diagnostic verified: HTTP 200, observed load ms="+observed);
            exact=matches.ToArray();
        }
        if(!PrivacyDialogText(dialog,owner,exact)) throw new InvalidOperationException("Unexpected origin/transport diagnostic; not dismissed automatically");
        return PressVerifiedInformationalOk(root,owner,dialog,exact);
    }
    public static bool PrivacyModalClosed(IntPtr root,uint owner) {
        CheckHost(root,owner);
        IntPtr popup=GetWindow(root,GwEnabledPopup);
        return IsWindowEnabled(root)&&(popup==root||popup==IntPtr.Zero);
    }
    // Best-effort DevTools association: accept only the standard owned window
    // caption containing the exact /one fixture URL. Otherwise no action/claim.
    public static IntPtr FindFixtureDevTools(IntPtr root,uint owner,string expectedUrl) {
        CheckHost(root,owner);
        Uri uri;
        if(!Uri.TryCreate(expectedUrl,UriKind.Absolute,out uri)||uri.Scheme!="http"||uri.Host!="127.0.0.1"||
           uri.AbsolutePath!="/one"||!String.IsNullOrEmpty(uri.UserInfo)||!String.IsNullOrEmpty(uri.Query)||!String.IsNullOrEmpty(uri.Fragment))
            throw new InvalidOperationException("Unexpected DevTools fixture URL");
        var found=new List<IntPtr>();
        if(!EnumWindows(delegate(IntPtr hwnd,IntPtr unused) {
            uint actual;
            if(hwnd==root||GetWindowThreadProcessId(hwnd,out actual)==0||actual!=owner||!Owned(hwnd,owner)||!IsWindowVisible(hwnd)) return true;
            string cls=ClassName(hwnd);
            if(cls!="Chrome_WidgetWin_1"&&cls!="CefBrowserWindow") return true;
            string caption;
            try { caption=ReadText(hwnd); }
            catch(InvalidOperationException) { return true; } // no claim for hung/closed popup
            if(caption=="DevTools - "+expectedUrl||caption=="Developer Tools - "+expectedUrl) found.Add(hwnd);
            return true;
        },IntPtr.Zero)) throw new InvalidOperationException("Owned DevTools check unavailable");
        if(found.Count>1) throw new InvalidOperationException("Ambiguous owned fixture inspector");
        return found.Count==1?found[0]:IntPtr.Zero;
    }
    public static void CloseFixtureDevTools(IntPtr root,uint owner,string expectedUrl,IntPtr inspector) {
        if(inspector==IntPtr.Zero||FindFixtureDevTools(root,owner,expectedUrl)!=inspector)
            throw new InvalidOperationException("Owned inspector identity changed");
        if(!PostMessage(inspector,0x0010,UIntPtr.Zero,IntPtr.Zero)) throw new InvalidOperationException("Inspector normal close request failed");
    }
    public static void ClosePrivacyHost(IntPtr root,uint owner) {
        CheckHost(root,owner);
        if(!IsWindowEnabled(root)) throw new InvalidOperationException("Unexpected modal before normal close");
        if(!PostMessage(root,0x0010,UIntPtr.Zero,IntPtr.Zero)) throw new InvalidOperationException("Host normal close request failed");
    }
    public static void ClickStatic(IntPtr root, uint owner, int id)
    {
        if (id != 15 && id != 19)
            throw new InvalidOperationException("Only New Tab and Downloads static controls allowed");
        CheckHost(root, owner);
        IntPtr child = GetDlgItem(root, id);
        CheckChild(root, owner, child, "BUTTON");
        Send(child, BmClick, 0, IntPtr.Zero);
    }
    static IntPtr StateControl(IntPtr root, uint owner, int id)
    {
        if (id == 20 || id == 25) {
            IntPtr moved=MovedSettingsControl(root,owner,id);
            CheckChild(root,owner,moved,"BUTTON");
            return moved;
        }
        if (id != 17 && id != 18)
            throw new InvalidOperationException("Only bookmark/panel/exact moved filter fixture controls allowed");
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
    public static bool SettingsPanelOpen(IntPtr root,uint owner) {
        CheckHost(root,owner);
        IntPtr header=GetDlgItem(root,24);
        if(!Owned(header,owner)||GetParent(header)!=root||!ClassName(header).Equals("STATIC",StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Expected owned panel header");
        return IsWindowVisible(header) && ReadText(header)=="Настройки";
    }
    public static void ToggleSettingsPanel(IntPtr root,uint owner) {
        CheckHost(root,owner);
        IntPtr child=GetDlgItem(root,41);
        CheckChild(root,owner,child,"BUTTON");
        if(ReadText(child)!="Настройки (Ctrl+,)")
            throw new InvalidOperationException("Unexpected settings toolbar caption");
        Send(child,BmClick,0,IntPtr.Zero);
    }
    static IntPtr ExactButton(IntPtr root,uint owner,int id) {
        CheckHost(root,owner);
        IntPtr child=GetDlgItem(root,id);
        if(!Owned(child,owner)||GetParent(child)!=root||GetDlgCtrlID(child)!=id||!ClassName(child).Equals("BUTTON",StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Unexpected exact owned native button ID "+id);
        return child;
    }
    static bool SettingsCategory(IntPtr root,uint owner,int id,string label) {
        if(!SettingsPanelOpen(root,owner))return false;
        IntPtr c=ExactButton(root,owner,id);
        return IsWindowVisible(c)&&IsWindowEnabled(c)&&ReadText(c)==label+" (выбран)";
    }
    static bool KnownRowLabel(int id,string caption) {
        switch(id) {
            case 20:return caption=="Блокировка рекламы: включена"||caption=="Блокировка рекламы: выключена";
            case 25:return caption=="Исключение для текущего сайта: включено"||caption=="Исключение для текущего сайта: выключено";
            case 21:return caption=="Выгрузить активную вкладку";
            case 22:return caption=="Полноэкранный режим (F11)";
            case 93:return caption=="Показать информацию о защите текущей страницы";
            case 94:return caption=="Удалить файлы cookies этого браузера (с подтверждением)";
            case 95:return caption=="Очистить HTTP-кэш этого браузера (с подтверждением)";
            case 96:return caption=="Открыть средства разработчика текущей страницы";
            default:throw new InvalidOperationException("Only exact relocated resource/privacy fixture controls allowed");
        }
    }
    static IntPtr MovedSettingsControl(IntPtr root,uint owner,int id) {
        bool resources=id==21||id==22;
        if(!resources&&id!=20&&id!=25&&(id<93||id>96))throw new InvalidOperationException("Unexpected fixture settings row");
        if(!SettingsCategory(root,owner,resources?48:51,resources?"Раздел Обновления":"Раздел Защита"))
            throw new InvalidOperationException("Expected exact selected Settings category for row "+id);
        IntPtr child=ExactButton(root,owner,id);
        if(!KnownRowLabel(id,ReadText(child)))throw new InvalidOperationException("Unexpected relocated Settings row label: "+id);
        return child;
    }
    public static void OpenResourceCategory(IntPtr root,uint owner) {
        if(!SettingsPanelOpen(root,owner))throw new InvalidOperationException("Settings panel is not visible");
        IntPtr child=ExactButton(root,owner,48);CheckChild(root,owner,child,"BUTTON");
        string text=ReadText(child);
        if(text=="Раздел Обновления (выбран)")return;
        if(text!="Раздел Обновления")throw new InvalidOperationException("Unexpected resource category label");
        Send(child,BmClick,0,IntPtr.Zero);
    }
    // Called in a bounded polling loop; reveal a known row with the real panel
    // arrow only, never issue BM_CLICK to an offscreen/hidden target.
    public static bool RevealSettingsRow(IntPtr root,uint owner,int id,bool down) {
        IntPtr child=MovedSettingsControl(root,owner,id);
        if(IsWindowVisible(child)&&IsWindowEnabled(child))return true;
        IntPtr arrow=ExactButton(root,owner,down?29:28);
        if(!IsWindowVisible(arrow)||!IsWindowEnabled(arrow))throw new InvalidOperationException("Exact fixture row not reachable through owned panel scroll: "+id);
        CheckChild(root,owner,arrow,"BUTTON");
        if(ReadText(arrow)!=(down?"Прокрутить панель вниз":"Прокрутить панель вверх"))throw new InvalidOperationException("Unexpected Settings scroll control");
        Send(arrow,BmClick,0,IntPtr.Zero);
        return false;
    }
    public static void ClickMovedResource(IntPtr root,uint owner,int id) {
        if(id!=21&&id!=22)throw new InvalidOperationException("Only resource fixture actions allowed");
        IntPtr child=MovedSettingsControl(root,owner,id);
        CheckChild(root,owner,child,"BUTTON");
        Send(child,BmClick,0,IntPtr.Zero);
    }
    public static void AssertCleanToolbar(IntPtr root,uint owner) {
        CheckHost(root,owner);
        if(SettingsPanelOpen(root,owner))throw new InvalidOperationException("Clean toolbar probe requires closed Settings");
        foreach(int id in new int[]{17,18,19,30,41})CheckChild(root,owner,ExactButton(root,owner,id),"BUTTON");
        if(GetDlgItem(root,16)!=IntPtr.Zero)throw new InvalidOperationException("Removed close-active toolbar ID 16 still exists");
        foreach(int id in new int[]{20,21,22,25}){
            IntPtr h=ExactButton(root,owner,id);
            if(IsWindowVisible(h)||!KnownRowLabel(id,ReadText(h)))throw new InvalidOperationException("Relocated toolbar row remains visible or has wrong identity: "+id);
        }
    }
    static IntPtr SettingsControl(IntPtr root,uint owner,int id,string expectedClass) {
        if(id!=34 && id!=35 && id!=36 && id!=38)
            throw new InvalidOperationException("Only local settings QA controls allowed");
        if(!SettingsPanelOpen(root,owner)) throw new InvalidOperationException("Settings panel is not visible");
        IntPtr child=GetDlgItem(root,id);
        if(!Owned(child,owner)||GetParent(child)!=root||
           !ClassName(child).Equals(expectedClass,StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Unexpected settings control ownership/class");
        return child;
    }
    public static string SettingsAutoText(IntPtr root,uint owner) {
        IntPtr child=SettingsControl(root,owner,35,"BUTTON");
        CheckChild(root,owner,child,"BUTTON");
        string text=ReadText(child);
        if(text!="Проверять новые версии браузера при запуске (без скачивания/установки): выключено" &&
           text!="Проверять новые версии браузера при запуске (без скачивания/установки): включено")
            throw new InvalidOperationException("Unexpected startup check caption");
        return text;
    }
    public static string SettingsStatus(IntPtr root,uint owner) {
        return ReadText(SettingsControl(root,owner,38,"STATIC"));
    }
    public static bool SettingsReleaseAvailable(IntPtr root,uint owner) {
        IntPtr child=SettingsControl(root,owner,36,"BUTTON");
        if(ReadText(child)!="Открыть проверенный релиз")
            throw new InvalidOperationException("Unexpected release action caption");
        // Deliberately never click this control: no external page or download.
        return IsWindowEnabled(child);
    }
    public static void PostSettingsAction(IntPtr root,uint owner,string kind) {
        if(kind!="check" && kind!="enable" && kind!="disable")
            throw new InvalidOperationException("Unexpected settings QA action");
        IntPtr child=SettingsControl(root,owner,kind=="check"?34:35,"BUTTON");
        CheckChild(root,owner,child,"BUTTON");
        string caption=ReadText(child);
        if((kind=="check" && caption!="Проверить новую beta браузера")||
           (kind=="enable" && caption!="Проверять новые версии браузера при запуске (без скачивания/установки): выключено")||
           (kind=="disable" && caption!="Проверять новые версии браузера при запуске (без скачивания/установки): включено"))
            throw new InvalidOperationException("Settings action state mismatch");
        if(!PostMessage(child,BmClick,UIntPtr.Zero,IntPtr.Zero))
            throw new InvalidOperationException("Could not post exact settings command");
    }
    // Beta.5 local Settings editor. These helpers address only the named
    // controls of the disposable process, never the active system window.
    static IntPtr Beta5EditorControl(IntPtr root,uint owner,int id,string expectedClass) {
        if(!SettingsPanelOpen(root,owner)) throw new InvalidOperationException("Settings panel is not visible");
        IntPtr child=GetDlgItem(root,id);
        CheckChild(root,owner,child,expectedClass);
        return child;
    }
    public static void ClickBeta5Editor(IntPtr root,uint owner,int id) {
        string expected;
        switch(id) {
            case 49: expected="Раздел Поиск"; break;
            case 50: expected="Раздел Оформление"; break;
            case 54: expected="Google (www.google.com)"; break;
            case 58: expected="Применить свой поисковик (без запроса к сети)"; break;
            case 62: expected="Подготовить светлую тему"; break;
            case 63: expected="Временный предпросмотр темы"; break;
            case 64: expected="Применить и сохранить тему"; break;
            case 65: expected="Отменить изменения и восстановить сохранённую тему"; break;
            default: throw new InvalidOperationException("Only scoped Settings editor actions allowed");
        }
        IntPtr child=Beta5EditorControl(root,owner,id,"BUTTON");
        string caption=ReadText(child);
        if(caption!=expected && !((id==49||id==50||id==54)&&caption==expected+" (выбран)"))
            throw new InvalidOperationException("Unexpected settings editor caption: "+id);
        Send(child,BmClick,0,IntPtr.Zero);
    }
    public static bool Beta5EditorVisible(IntPtr root,uint owner,int id) {
        string cls=id==52?"STATIC":id==57||id==69?"EDIT":"BUTTON";
        if(id!=52 && id!=57 && id!=69 && id!=58 && id!=62 && id!=63 && id!=64 && id!=65)
            throw new InvalidOperationException("Unexpected editor visibility control");
        if(!SettingsPanelOpen(root,owner)) return false;
        IntPtr child=GetDlgItem(root,id);
        if(!Owned(child,owner)||GetParent(child)!=root||!ClassName(child).Equals(cls,StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Unexpected editor visibility ownership/class");
        return IsWindowVisible(child) && IsWindowEnabled(child);
    }
    public static string Beta5EditorText(IntPtr root,uint owner,int id) {
        if(id!=52 && id!=57 && id!=69) throw new InvalidOperationException("Unexpected settings editor text control");
        return ReadText(Beta5EditorControl(root,owner,id,id==52?"STATIC":"EDIT"));
    }
    public static void SetBeta5EditorFixture(IntPtr root,uint owner,int id,string text) {
        // Never send a URL to the address editor. Search configuration here is
        // for an inert example domain and no query will be submitted.
        if(!((id==57&&(text=="http://search.example.org/find?q={query}"||text=="https://search.example.org/find?q={query}")) || (id==69&&text=="#F5F7FA00")))
            throw new InvalidOperationException("Only exact inert settings fixtures allowed");
        IntPtr child=Beta5EditorControl(root,owner,id,"EDIT");
        UIntPtr result;
        if(SetTextMessage(child,WmSetText,UIntPtr.Zero,text,AbortIfHung|Block|ErrorOnExit,TimeoutMs,out result)==IntPtr.Zero || result==UIntPtr.Zero || ReadText(child)!=text)
            throw new InvalidOperationException("Owned Settings edit did not accept exact fixture");
    }
    public static bool ConfirmOwnedUpdateOptIn(IntPtr root,uint owner) {
        const string expected="Разрешить при запуске проверять публичные beta-релизы Chrome-Rust на GitHub? Проверка не входит в аккаунт, не скачивает и не запускает установщик.";
        CheckHost(root,owner);
        IntPtr dialog=GetWindow(root,GwEnabledPopup);
        if(dialog==IntPtr.Zero || dialog==root) return false;
        if(!Owned(dialog,owner)||GetWindow(dialog,GwOwner)!=root||ClassName(dialog)!="#32770"||
           !IsWindowVisible(dialog)||ReadText(dialog)!="Chrome-Rust")
            throw new InvalidOperationException("Unexpected update opt-in modal; not confirmed");
        bool text=false;
        var seen=new HashSet<IntPtr>();
        for(IntPtr child=GetWindow(dialog,GwChild);
            child!=IntPtr.Zero && seen.Add(child) && seen.Count<=64;
            child=GetWindow(child,GwNext)) {
            if(GetParent(child)==dialog && Owned(child,owner) &&
               ClassName(child).Equals("STATIC",StringComparison.OrdinalIgnoreCase) && ReadText(child)==expected) text=true;
        }
        if(!text) throw new InvalidOperationException("Unexpected update consent text; not confirmed");
        IntPtr yes=GetDlgItem(dialog,6);
        if(!Owned(yes,owner)||GetParent(yes)!=dialog||!IsWindowVisible(yes)||!IsWindowEnabled(yes)||
           !ClassName(yes).Equals("BUTTON",StringComparison.OrdinalIgnoreCase)||!Owned(dialog,owner)||GetWindow(dialog,GwOwner)!=root)
            throw new InvalidOperationException("Expected exact owned opt-in confirmation button");
        if(!PostMessage(yes,BmClick,UIntPtr.Zero,IntPtr.Zero))
            throw new InvalidOperationException("Posting update consent failed");
        return true;
    }
    public static bool HistoryPanelOpen(IntPtr root, uint owner)
    {
        CheckHost(root,owner);
        IntPtr child=GetDlgItem(root,31);
        if (!Owned(child,owner) || GetParent(child)!=root ||
            !ClassName(child).Equals("BUTTON",StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Expected exact owned history control");
        return IsWindowVisible(child);
    }
    static IntPtr HistoryControl(IntPtr root, uint owner, int id)
    {
        if(id!=30 && id!=31 && id!=32)
            throw new InvalidOperationException("Only local history controls allowed");
        IntPtr child=GetDlgItem(root,id);
        CheckChild(root,owner,child,"BUTTON");
        string caption=ReadText(child);
        if((id==30 && caption!="История (Ctrl+H)") ||
           (id==31 && caption!="Запись истории включена" && caption!="Запись истории выключена") ||
           (id==32 && caption!="Очистить всю историю"))
            throw new InvalidOperationException("Unexpected history control caption");
        return child;
    }
    public static string HistoryRecordingText(IntPtr root,uint owner) {
        return ReadText(HistoryControl(root,owner,31));
    }
    public static void ToggleHistoryPanel(IntPtr root,uint owner) {
        Send(HistoryControl(root,owner,30),BmClick,0,IntPtr.Zero);
    }
    public static void PostHistoryAction(IntPtr root,uint owner,string kind) {
        if(kind!="enable" && kind!="disable" && kind!="clear")
            throw new InvalidOperationException("Unexpected history action");
        IntPtr child=HistoryControl(root,owner,kind=="clear"?32:31);
        if((kind=="enable" && ReadText(child)!="Запись истории выключена") ||
           (kind=="disable" && ReadText(child)!="Запись истории включена"))
            throw new InvalidOperationException("Recording toggle not in expected state");
        // Confirmation is modal. Only queue one owned click, never block/retry.
        if(!PostMessage(child,BmClick,UIntPtr.Zero,IntPtr.Zero))
            throw new InvalidOperationException("Could not post history command");
    }
    public static bool ConfirmOwnedHistory(IntPtr root,uint owner,string kind) {
        string expected;
        if(kind=="enable") expected="Включить локальную историю? Сохраняются до 500 адресов посещённых HTTP(S)-страниц без параметров запроса и фрагментов. История не отправляется на сервер. Настройку можно отключить и очистить.";
        else if(kind=="disable") expected="Отключить и очистить локальную историю? Текущие вкладки, закладки, cookies и кэш не удаляются.";
        else if(kind=="clear") expected="Очистить локальную историю? Это не удалит вкладки, закладки, cookies или кэш.";
        else throw new InvalidOperationException("Unexpected history confirmation");
        CheckHost(root,owner);
        IntPtr dialog=GetWindow(root,GwEnabledPopup);
        if(dialog==IntPtr.Zero || dialog==root) return false;
        if(!Owned(dialog,owner) || GetWindow(dialog,GwOwner)!=root ||
           ClassName(dialog)!="#32770" || !IsWindowVisible(dialog) || ReadText(dialog)!="Chrome-Rust")
            throw new InvalidOperationException("Unexpected owned history modal; not confirmed");
        bool text=false;
        var seen=new HashSet<IntPtr>();
        for(IntPtr child=GetWindow(dialog,GwChild);
            child!=IntPtr.Zero && seen.Add(child) && seen.Count<=64;
            child=GetWindow(child,GwNext)) {
            if(GetParent(child)==dialog && Owned(child,owner) &&
               ClassName(child).Equals("STATIC",StringComparison.OrdinalIgnoreCase) && ReadText(child)==expected) text=true;
        }
        if(!text) throw new InvalidOperationException("Unexpected history prompt text");
        IntPtr yes=GetDlgItem(dialog,6);
        if(!Owned(yes,owner)||GetParent(yes)!=dialog||!IsWindowVisible(yes)||!IsWindowEnabled(yes)||
           !ClassName(yes).Equals("BUTTON",StringComparison.OrdinalIgnoreCase)||!Owned(dialog,owner)||GetWindow(dialog,GwOwner)!=root)
            throw new InvalidOperationException("Expected exact owned history confirmation button");
        if(!PostMessage(yes,BmClick,UIntPtr.Zero,IntPtr.Zero))
            throw new InvalidOperationException("Posting history confirmation failed");
        return true;
    }
    public static void OpenFixtureHistoryRow(IntPtr root,uint owner,string caption) {
        // Own synthetic loopback fixture only. Never read or click a user's history.
        if(!System.Text.RegularExpressions.Regex.IsMatch(caption,@"^http://127\.0\.0\.1:[0-9]{1,5}/(one|two)$"))
            throw new InvalidOperationException("Only redacted fixture row allowed");
        var matches=new List<IntPtr>();
        foreach(var child in DynamicButtons(root,owner)) {
            if(ReadText(child)==caption) matches.Add(child);
        }
        if(matches.Count!=1) throw new InvalidOperationException("Fixture history row absent/ambiguous");
        CheckChild(root,owner,matches[0],"BUTTON");
        if(ReadText(matches[0])!=caption) throw new InvalidOperationException("Fixture history row changed");
        Send(matches[0],BmClick,0,IntPtr.Zero);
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
        if (caption != "Fixture One" && caption != "Fixture Two" && caption != "Fixture Long A" && caption != "Fixture Long B" && caption != "Fixture VP9 1080p" && caption != "Fixture VP9 2160p" && caption != "Fixture AV1 1080p" && caption != "Fixture AV1 2160p")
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
    public static void CloseFixtureTab(IntPtr root,uint owner,string title) {
        if(title!="Fixture One"&&title!="Fixture Two"&&title!="Fixture Long A"&&title!="Fixture Long B"&&title!="Fixture VP9 1080p"&&title!="Fixture VP9 2160p"&&title!="Fixture AV1 1080p"&&title!="Fixture AV1 2160p")
            throw new InvalidOperationException("Only exact fixture tab titles allowed for close");
        string closeCaption="Закрыть вкладку: "+title;
        List<IntPtr> matches=new List<IntPtr>();int titles=0;
        foreach(IntPtr child in DynamicButtons(root,owner)){
            CheckChild(root,owner,child,"BUTTON");string text=ReadText(child);
            if(text==title)titles++;
            if(text==closeCaption)matches.Add(child);
        }
        if(titles!=1||matches.Count!=1)throw new InvalidOperationException("Exact fixture tab/title close button absent or ambiguous: "+title);
        IntPtr close=matches[0];CheckChild(root,owner,close,"BUTTON");
        if(ReadText(close)!=closeCaption)throw new InvalidOperationException("Fixture close control was recreated before click");
        Send(close,BmClick,0,IntPtr.Zero);
    }
    // Read-only actual CEF Media diagnostic, on the four exact local fixtures.
    // Never use arbitrary modal captions, URLs, keyboard injection or raw logs.
    static void CheckMatrixVideoPage(IntPtr root,uint owner,string url,bool requireAddress=true) {
        CheckHost(root,owner);
        Uri uri;
        if(!Uri.TryCreate(url,UriKind.Absolute,out uri)||uri.Scheme!="http"||uri.Host!="127.0.0.1"||
           !String.IsNullOrEmpty(uri.UserInfo)||!String.IsNullOrEmpty(uri.Query)||!String.IsNullOrEmpty(uri.Fragment)||
           !(uri.AbsolutePath=="/video-proof/vp9-1080p"||uri.AbsolutePath=="/video-proof/vp9-2160p"||
             uri.AbsolutePath=="/video-proof/av1-1080p"||uri.AbsolutePath=="/video-proof/av1-2160p")||(requireAddress&&Address(root,owner)!=url))
            throw new InvalidOperationException("Only the exact active local video fixture is allowed");
    }
    public static void PostVideoDiagnostic(IntPtr root,uint owner,string url) {
        CheckMatrixVideoPage(root,owner,url);
        if(!SettingsCategory(root,owner,48,"Раздел Обновления"))throw new InvalidOperationException("Expected selected Updates section");
        IntPtr child=ExactButton(root,owner,37);CheckChild(root,owner,child,"BUTTON");
        if(ReadText(child)!="Графика и видео (Ctrl+Shift+G)")throw new InvalidOperationException("Unexpected diagnostics control caption");
        if(!PostMessage(child,BmClick,UIntPtr.Zero,IntPtr.Zero))throw new InvalidOperationException("Posting owned diagnostics control failed");
    }
    public sealed class VideoDiagnostic {
        public string Status {get;set;}
        public string Reason {get;set;}
        public int PlayerCount {get;set;}
        public string Decoder {get;set;}
        public string PlatformFlag {get;set;}
        public string ReportedSize {get;set;}
    }
    public static VideoDiagnostic ParseVideoDiagnostic(string text,int width,int height) {
        // Pure parse of the product's bounded privacy-minimal labels only.
        // A missing/unrecognized/ambiguous key is never a hardware-decode PASS.
        if(text==null||text.Length>4095||(width!=1920&&width!=3840)||(height!=1080&&height!=2160)||width*9!=height*16)
            throw new InvalidOperationException("Unexpected diagnostic fixture dimensions or report size");
        var sections=text.Replace("\r\n","\n").Split(new[]{"\n\n"},StringSplitOptions.None);
        if(sections.Length!=3)throw new InvalidOperationException("Unexpected owned GPU diagnostic sections");
        var head=sections[0].Split('\n');
        if(head.Length!=3||
           !(head[0]=="Аппаратное ускорение: Включено (настройка Chromium)"||head[0]=="Аппаратное ускорение: Выключено (настройка Chromium)"||head[0]=="Аппаратное ускорение: Неизвестно (настройка недоступна)")||
           !(head[1]=="Движок: CEF / Chromium 158, архитектура x86_64."||head[1]=="Движок: CEF / Chromium 158, архитектура x86.")||
           head[2]!="Настройка не доказывает аппаратное декодирование текущего видео."||
           sections[2]!="Для проверки физической GPU: Диспетчер задач → Производительность → GPU → Video Decode. Подробности плеера: локальный DevTools (F12) → More tools → Media → Players/Properties и Timeline.\nНи настройки GPU, ни кодеки, ни данные страницы не изменены.")
            throw new InvalidOperationException("Unexpected owned diagnostic header or disclaimer");
        var lines=sections[1].Split('\n');
        var result=new VideoDiagnostic{Status="NOT_PROVEN",Reason="No exact one-player decoder observation",PlayerCount=0,Decoder="unknown",PlatformFlag="unknown",ReportedSize="unknown"};
        const string prefix="CEF Media: ", unknown=" Текущий декодер неизвестен.", limited="Снимок ограничен; возможны дополнительные плееры или свойства.";
        var reasons=new[]{"данные текущих плееров не получены.","снимок недоступен.","CEF не подтвердил локальную подписку/снимок.","текущий документ изменился.",
            "Текущий документ не подтверждён CEF.","Активная вкладка ещё не готова.","Вкладка уже закрыта.","Вкладка уже закрывается.","Вкладка уже изменена.",
            "CEF UI ещё не готов.","Документ ещё не подтверждён CEF; дождитесь загрузки и повторите снимок.","Текущая вкладка ещё меняется; дождитесь стабильного адреса и повторите снимок.","Снимок недоступен для текущего временного адреса.","У текущей вкладки уже открыт DevTools. Используйте его раздел Media или закройте его и повторите снимок.",
            "CEF не зарегистрировал локальное наблюдение Media.","CEF не принял локальное наблюдение Media."};
        foreach(string reason in reasons){if(lines[0]==prefix+reason+unknown){if(lines.Length!=1&&(lines.Length!=2||lines[1]!=limited))throw new InvalidOperationException("Unexpected extra diagnostic text");result.Reason=reason;return result;}}
        var count=System.Text.RegularExpressions.Regex.Match(lines[0],@"^CEF Media: получено сведений о плеерах текущей вкладки: ([1-8])\.$");
        if(!count.Success)throw new InvalidOperationException("Unexpected Media player count");
        result.PlayerCount=int.Parse(count.Groups[1].Value);
        var videoNames=new HashSet<string>{"неизвестно","FFmpegVideoDecoder","VpxVideoDecoder","AomVideoDecoder","Dav1dVideoDecoder","Dav2dVideoDecoder","MojoVideoDecoder","DecryptingVideoDecoder","D3D11VideoDecoder","D3D12VideoDecoder","VideoDecoderBroker","MediaCodecVideoDecoder","VideoToolboxVideoDecoder","VaapiVideoDecoder","OOPVideoDecoder"};
        var audioNames=new HashSet<string>{"неизвестно","FFmpegAudioDecoder","MojoAudioDecoder","DecryptingAudioDecoder","AudioDecoderBroker","MediaFoundationAudioDecoder","OpusAudioDecoder","SymphoniaAudioDecoder"};
        var states=new[]{"нет подтверждённого события воспроизведения","последнее событие: воспроизведение","последнее событие: пауза","последнее событие: окончание","последнее событие: приостановка"};
        int line=1;
        for(int player=1;player<=result.PlayerCount;player++) {
            if(line+2>=lines.Length||!Array.Exists(states,x=>lines[line]=="Плеер "+player+": "+x+"."))throw new InvalidOperationException("Unexpected Media state");
            line++;
            var dec=System.Text.RegularExpressions.Regex.Match(lines[line++],@"^  Видео: ([^;]+); аудио: ([^.]+)\.$");
            var plat=System.Text.RegularExpressions.Regex.Match(lines[line++],@"^  kIsPlatformVideoDecoder: (true|false|неизвестно)\.$");
            if(!dec.Success||!videoNames.Contains(dec.Groups[1].Value)||!audioNames.Contains(dec.Groups[2].Value)||!plat.Success)throw new InvalidOperationException("Unexpected decoder or platform label");
            string size="unknown";
            if(line<lines.Length&&lines[line].StartsWith("  Размер: ",StringComparison.Ordinal)){
                var m=System.Text.RegularExpressions.Regex.Match(lines[line++],@"^  Размер: ([1-9][0-9]{0,4})×([1-9][0-9]{0,4})\.$");
                if(!m.Success||int.Parse(m.Groups[1].Value)>32768||int.Parse(m.Groups[2].Value)>32768)throw new InvalidOperationException("Unexpected Media dimensions");
                size=m.Groups[1].Value+"x"+m.Groups[2].Value;
            }
            // Exactly one player on the exact owned active fixture document.
            if(result.PlayerCount==1){
                result.Decoder=dec.Groups[1].Value=="неизвестно"?"unknown":dec.Groups[1].Value;
                result.PlatformFlag=plat.Groups[1].Value=="неизвестно"?"unknown":plat.Groups[1].Value;
                result.ReportedSize=size;
                if(result.Decoder!="unknown"&&(size=="unknown"||size==width+"x"+height)){result.Status="OBSERVED";result.Reason="Exact active fixture CEF Media player";}
            }
        }
        if(line>=lines.Length||lines[line++]!="Флаг платформенного декодера и имя получены от Chromium, но не измеряют загрузку физической GPU."||
           (line!=lines.Length&&(line+1!=lines.Length||lines[line]!=limited)))throw new InvalidOperationException("Unexpected Media footer");
        if(line<lines.Length&&lines[line]==limited){result.Status="NOT_PROVEN";result.Reason="Bounded snapshot incomplete";}
        return result;
    }
    public static VideoDiagnostic DismissVideoDiagnostic(IntPtr root,uint owner,string url,int width,int height) {
        // The modal may temporarily disable its parent's address edit. Its
        // ownership, URL allowlist and exact text are verified here; after its
        // dismissal the runner rechecks the visible address/document identity.
        CheckMatrixVideoPage(root,owner,url,false);
        const string caption="Chrome-Rust — Графика и видео";
        IntPtr dialog=PrivacyDialog(root,owner,caption);
        if(dialog==IntPtr.Zero)return null;
        var found=new List<string>();var seen=new HashSet<IntPtr>();
        for(IntPtr child=GetWindow(dialog,GwChild);child!=IntPtr.Zero&&seen.Add(child)&&seen.Count<=64;child=GetWindow(child,GwNext)){
            if(GetParent(child)!=dialog||!Owned(child,owner)||!ClassName(child).Equals("STATIC",StringComparison.OrdinalIgnoreCase))continue;
            string text=ReadText(child).Replace("\r\n","\n");
            if(text.StartsWith("Аппаратное ускорение: ",StringComparison.Ordinal))found.Add(text);
        }
        if(found.Count==0)return null;
        if(found.Count!=1)throw new InvalidOperationException("Ambiguous owned diagnostic text");
        VideoDiagnostic result=ParseVideoDiagnostic(found[0],width,height);
        if(!PressVerifiedInformationalOk(root,owner,dialog,new[]{found[0]},caption))return null;
        return result;
    }
    public static string DownloadsPanelState(IntPtr root,uint owner) {
        CheckHost(root,owner);
        IntPtr header=GetDlgItem(root,24);
        if(!Owned(header,owner)||GetParent(header)!=root||GetDlgCtrlID(header)!=24||!ClassName(header).Equals("STATIC",StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Expected exact owned panel header");
        if(!IsWindowVisible(header))return "NONE";
        return ReadText(header)=="Загрузки"?"DOWNLOADS":"OTHER";
    }
    public static string DownloadCaption(IntPtr root, uint owner, string filename, string state)
    {
        if (filename != "fixture-16m.bin" && filename != "fixture-fast-16m.bin" && filename != "fixture-1m.bin")
            throw new InvalidOperationException("Only local fixture names are allowed");
        if (state != "Загружается" && state != "Пауза" && state != "Готово" && state != "Отменена" &&
            !(filename=="fixture-1m.bin"&&(state=="Прервана"||state=="Ошибка загрузки")))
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
