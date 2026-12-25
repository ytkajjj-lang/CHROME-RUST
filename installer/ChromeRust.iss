#if Ver < 0x06070100 || Ver >= 0x06070200
  #error Only preinstalled Inno Setup 6.7.1 compiler supported.
#endif
#ifndef PayloadDir
  #error "PayloadDir must point to the exact verified Chrome-Rust beta.2 bundle."
#endif
#ifndef OutputFolder
  #error "OutputFolder must be specified."
#endif

[Setup]
AppId={{F05EA3CE-1973-42DD-9919-49D40BD08F2B}
AppName=Chrome-Rust
AppVersion=0.1.0-beta.2
AppVerName=Chrome-Rust 0.1.0-beta.2
AppPublisher=Chrome-Rust
AppPublisherURL=https://github.com/ytkajjj-lang/CHROME-RUST
DefaultDirName={localappdata}\Programs\Chrome-Rust\beta.2
DefaultGroupName=Chrome-Rust beta.2
UninstallDisplayName=Chrome-Rust 0.1.0-beta.2
UninstallDisplayIcon={app}\browser\chrome-rust.exe
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
UsePreviousAppDir=no
UsePreviousGroup=no
DisableProgramGroupPage=yes
DisableWelcomePage=no
DisableStartupPrompt=yes
DisableDirPage=no
AllowRootDirectory=no
CreateAppDir=yes
CloseApplications=no
RestartApplications=no
WizardStyle=modern
Compression=lzma2/normal
LZMADictionarySize=16384
SolidCompression=yes
OutputDir={#OutputFolder}
OutputBaseFilename=Chrome-Rust-CEF-0.1.0-beta.2-Setup-x64
VersionInfoVersion=0.1.0.2
VersionInfoProductVersion=0.1.0.2
VersionInfoDescription=Chrome-Rust CEF Windows x64 beta.2 installer
SetupLogging=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#PayloadDir}\*"; DestDir: "{app}\browser"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{userprograms}\Chrome-Rust beta.2"; Filename: "{app}\browser\chrome-rust.exe"; WorkingDir: "{app}\browser"; Check: StartMenuAvailable
Name: "{userdesktop}\Chrome-Rust beta.2"; Filename: "{app}\browser\chrome-rust.exe"; WorkingDir: "{app}\browser"; Tasks: desktopicon; Check: DesktopAvailable

[Code]
function IsSameOrUnder(const Child, Parent: String): Boolean;
begin
  Result := Pos(AddBackslash(Lowercase(ExpandFileName(Parent))),
                AddBackslash(Lowercase(ExpandFileName(Child)))) = 1;
end;

function DirectoryHasContents(const Dir: String): Boolean;
var
  Item: TFindRec;
begin
  Result := False;
  if FindFirst(AddBackslash(Dir) + '*', Item) then
  begin
    try
      repeat
        if (Item.Name <> '.') and (Item.Name <> '..') then
        begin
          Result := True;
          Exit;
        end;
      until not FindNext(Item);
    finally
      FindClose(Item);
    end;
  end;
end;

function StartMenuAvailable: Boolean;
begin
  Result := not FileExists(ExpandConstant('{userprograms}\Chrome-Rust beta.2.lnk'));
end;

function DesktopAvailable: Boolean;
begin
  Result := not FileExists(ExpandConstant('{userdesktop}\Chrome-Rust beta.2.lnk'));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Dir, ProfileDir, DownloadsDir: String;
begin
  Result := '';
  Dir := ExpandConstant('{app}');
  ProfileDir := ExpandConstant('{localappdata}\ChromeRust');
  DownloadsDir := AddBackslash(GetEnv('USERPROFILE')) + 'Downloads';

  { Never install in, above, or underneath the actual user data directories. }
  if IsSameOrUnder(Dir, ProfileDir) or IsSameOrUnder(ProfileDir, Dir) or
     IsSameOrUnder(Dir, DownloadsDir) or IsSameOrUnder(DownloadsDir, Dir) or
     IsSameOrUnder(Dir, ExpandConstant('{win}')) or
     IsSameOrUnder(Dir, ExpandConstant('{commonpf}')) then
  begin
    Result := 'Choose a new empty per-user application folder, outside browser data, Downloads and system folders.';
    Exit;
  end;

  { No overwrite or in-place mixing of another CEF version. }
  if DirExists(Dir) and DirectoryHasContents(Dir) then
  begin
    Result := 'The installation folder is not empty. Uninstall this version first or choose a new empty folder.';
    Exit;
  end;
  if not StartMenuAvailable then
  begin
    Result := 'A shortcut called Chrome-Rust beta.2 already exists. This setup will not replace another shortcut.';
    Exit;
  end;
  if WizardIsTaskSelected('desktopicon') and not DesktopAvailable then
  begin
    Result := 'A desktop shortcut called Chrome-Rust beta.2 already exists. Uncheck the desktop shortcut task.';
    Exit;
  end;
end;

{ Default Inno uninstaller tracks only installed files/shortcuts. No
  UninstallDelete rules, no app profile directory or Downloads references. }
