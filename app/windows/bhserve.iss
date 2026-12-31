; BHServe for Windows - the installer. Built by app/scripts/build-windows.ps1:
;   iscc /DMyAppVersion=<ver> /DStage=<dir> app\windows\bhserve.iss
; It UPGRADES every older version in place, also the WinUI app of up to 1.x: same AppId, install folder, GUI exe name (BHServe.App.exe - the
; start-at-login Run key and shortcuts point at it) and output name, so the old in-app updater (win-v* tag,
; first .exe asset) installs it like any other update. Data stays in %LOCALAPPDATA%\BHServe.

#ifndef MyAppVersion
  #error Pass /DMyAppVersion=<version>
#endif
#ifndef Stage
  #error Pass /DStage=<folder with BHServe.App.exe, bhserve.exe, bhserve-admin.exe>
#endif
#define MyAppName "BHServe"
#define MyAppPublisher "BiswasHost"
#define MyAppExe "BHServe.App.exe"
#define MyAppURL "https://www.biswashost.com"

[Setup]
AppId={{8F3A1C2E-9B4D-4E6F-A1B2-C3D4E5F60718}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL=https://github.com/wpexpertinbd/BHServe
AppUpdatesURL=https://github.com/wpexpertinbd/BHServe/releases
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
; Inno 6 hides the Welcome page by default - show it so the branded intro + website link appear.
DisableWelcomePage=no
OutputDir={#Stage}\..\dist-windows
OutputBaseFilename=BHServe-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible arm64
ArchitecturesInstallIn64BitMode=x64compatible arm64
WizardStyle=modern
SetupIconFile=..\..\macos\icon\AppIcon.ico
UninstallDisplayIcon={app}\{#MyAppExe}
; The tray GUI hides-to-tray when asked to close, which fools Windows' Restart Manager (it sees the
; window vanish, assumes the app closed, but the process is still alive and holding BHServe.App.exe /
; Core.dll -> install stalls at "Closing applications..."). So we DON'T use the Restart Manager; instead
; PrepareToInstall (see [Code]) force-kills the processes before the file copy. We relaunch via [Run].
CloseApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Messages]
; Branded intro (mirrors the macOS installer's welcome screen).
WelcomeLabel1=Welcome to BHServe
WelcomeLabel2=Your own free local web server for Windows - a clean alternative to XAMPP, Laragon, WAMP and MAMP.%n%nThis installs BHServe into your Program Files. It includes:%n%n      -   Multiple PHP versions (7.4, 8.1-8.5), per site%n      -   nginx & Apache, MariaDB / MySQL / PostgreSQL%n      -   Redis & Memcached, Node.js (multiple versions)%n      -   phpMyAdmin, Adminer, Mailpit, trusted HTTPS + *.test domains%n      -   One-click WordPress / PHP sites with auto database%n      -   Share any site publicly with one click (Cloudflare tunnel)%n%nCompletely free & open-source - built with love by BiswasHost.

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional icons:"
Name: "addtopath"; Description: "Add the bhserve CLI to PATH"; GroupDescription: "Command line:"

[Files]
; The app (BHServe.App.exe), the commands (bhserve.exe) and bhserve-admin.exe, the only one that runs as administrator;
; plus the WebView2 bootstrapper.
Source: "{#Stage}\*"; DestDir: "{app}"; Excludes: "MicrosoftEdgeWebview2Setup.exe,*.pdb"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#Stage}\MicrosoftEdgeWebview2Setup.exe"; DestDir: "{tmp}"; Flags: deleteafterinstall; Check: NeedsWebView2

[InstallDelete]
; Up to 2.6 this one ran as administrator. bhserve-admin.exe does that now.
Type: files; Name: "{app}\bhserve-elevate.exe"
Type: files; Name: "{app}\bhserve-elevate.dll"
Type: files; Name: "{app}\bhserve-elevate.deps.json"
Type: files; Name: "{app}\bhserve-elevate.runtimeconfig.json"
; Up to 2.7 bhserve.exe was a .NET program that asked bhserve-engine.exe. Now it is that program itself: .NET goes.
; Only where that BHServe is installed, or these can be files of another program. BHServe.Core.dll says so: it goes last.
Type: files; Name: "{app}\bhserve-engine.exe"; Check: HasDotNet
Type: files; Name: "{app}\bhserve.dll"; Check: HasDotNet
Type: files; Name: "{app}\bhserve.deps.json"; Check: HasDotNet
Type: files; Name: "{app}\bhserve.runtimeconfig.json"; Check: HasDotNet
Type: files; Name: "{app}\System.*.dll"; Check: HasDotNet
Type: files; Name: "{app}\Microsoft.CSharp.dll"; Check: HasDotNet
Type: files; Name: "{app}\Microsoft.DiaSymReader.Native.*.dll"; Check: HasDotNet
Type: files; Name: "{app}\Microsoft.VisualBasic*.dll"; Check: HasDotNet
Type: files; Name: "{app}\Microsoft.Win32.*.dll"; Check: HasDotNet
Type: files; Name: "{app}\System.dll"; Check: HasDotNet
Type: files; Name: "{app}\WindowsBase.dll"; Check: HasDotNet
Type: files; Name: "{app}\clr*.dll"; Check: HasDotNet
Type: files; Name: "{app}\coreclr.dll"; Check: HasDotNet
Type: files; Name: "{app}\createdump.exe"; Check: HasDotNet
Type: files; Name: "{app}\hostfxr.dll"; Check: HasDotNet
Type: files; Name: "{app}\hostpolicy.dll"; Check: HasDotNet
Type: files; Name: "{app}\mscor*.dll"; Check: HasDotNet
Type: files; Name: "{app}\msquic.dll"; Check: HasDotNet
Type: files; Name: "{app}\netstandard.dll"; Check: HasDotNet
Type: files; Name: "{app}\BHServe.Core.dll"; Check: HasDotNet

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"; Tasks: desktopicon

[Registry]
; Append the install dir to the system PATH so `bhserve` works from any terminal.
Root: HKLM; Subkey: "SYSTEM\CurrentControlSet\Control\Session Manager\Environment"; \
    ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; \
    Tasks: addtopath; Check: NeedsAddPath('{app}'); AfterInstall: RememberPath

[Run]
; The GUI draws with Microsoft Edge WebView2 (built into Windows 11; most Windows 10 PCs have it too).
Filename: "{tmp}\MicrosoftEdgeWebview2Setup.exe"; Parameters: "/silent /install"; StatusMsg: "Installing Microsoft Edge WebView2..."; Flags: waituntilterminated; Check: NeedsWebView2
; Clean up the old BHServeHeal logon task from 1.0.44–46 (it caused a visible CMD popup at login).
; The reboot-proofing is now done inside the app (warm-delayed PHP start), so no task is needed.
Filename: "{sys}\schtasks.exe"; Parameters: "/Delete /F /TN BHServeHeal"; Flags: runhidden; Check: FileExists(ExpandConstant('{sys}\schtasks.exe'))
Filename: "{app}\{#MyAppExe}"; Description: "Launch BHServe"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{sys}\schtasks.exe"; Parameters: "/Delete /F /TN BHServeHeal"; Flags: runhidden; RunOnceId: DelHealTask
Filename: "{sys}\schtasks.exe"; Parameters: "/Delete /F /TN BHServeIonRestart"; Flags: runhidden; RunOnceId: DelIonTask

[Code]
// Force-close BHServe before installing. The GUI hides-to-tray on close (so the Restart Manager
// can't reliably close it), so we kill it outright here, just before files are copied. The servers
// (nginx/php/mariadb/...) run as separate processes and keep your sites up; the GUI relaunches via [Run].
// A command that is still working (a download, a database backup) gets two minutes to end by itself.
var
  DotNet: Boolean;
  NoList: Boolean;   // Windows' list of programs with their folders does not work on this PC
// Milliseconds; Inno Setup has no clock of its own.
function Ticks: DWORD;
external 'GetTickCount@kernel32.dll stdcall setuponly';

function HasDotNet: Boolean;
begin
  Result := DotNet;
end;

// Does one of these programs run from the folder we install into? Stop: it is ended. A BHServe in another folder (a
// developer's, a second one) has nothing to do with this setup.
function RunsHere(const Names: String; const Stop: Boolean): Boolean;
var
  Locator, Services, All, One: Variant;
  Attempt, i, rc: Integer;
  Name, Path, Words: String;
  Known: Boolean;
begin
  Result := False;
  Known := False;
  for Attempt := 1 to 3 do begin
    if NoList then Break;
    try
      Result := False;
      Locator := CreateOleObject('WbemScripting.SWbemLocator');
      Services := Locator.ConnectServer('.', 'root\CIMV2');
      All := Services.ExecQuery('SELECT Name, ProcessId, ExecutablePath FROM Win32_Process WHERE Name LIKE "bhserve%"');
      for i := 0 to All.Count - 1 do begin
        One := All.ItemIndex(i);
        if not VarIsNull(One.ExecutablePath) then begin
          Name := One.Name;
          Path := One.ExecutablePath;
          if (Pos(' ' + Lowercase(Name) + ' ', ' ' + Lowercase(Names) + ' ') > 0) and
             (CompareText(ExtractFileDir(Path), RemoveBackslashUnlessRoot(ExpandConstant('{app}'))) = 0) then begin
            Result := True;
            if Stop then
              Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /PID ' + IntToStr(One.ProcessId), '', SW_HIDE, ewWaitUntilTerminated, rc);
          end;
        end;
      end;
      Known := True;
    except
      Sleep(300);   // one that ended while the list was read
    end;
    if Known then Break;
  end;
  if Known then exit;
  NoList := True;
  // By their names, as every setup up to 3.0 did it.
  Result := Exec(ExpandConstant('{sys}\cmd.exe'), ExpandConstant('/c {sys}\tasklist.exe /NH /FI "IMAGENAME eq bhserve*" | {sys}\findstr.exe /I /B "') + Names + '"', ExpandConstant('{sys}'), SW_HIDE, ewWaitUntilTerminated, rc) and (rc = 0);
  if Result and Stop then begin
    Words := Names;
    StringChangeEx(Words, ' ', ' /IM ', True);
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM ' + Words, '', SW_HIDE, ewWaitUntilTerminated, rc);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var Start: DWORD;
begin
  Result := '';
  DotNet := FileExists(ExpandConstant('{app}\BHServe.Core.dll'));
  RunsHere('BHServe.App.exe', True);
  Start := Ticks;
  while Ticks - Start < 120000 do begin
    // bhserve-engine.exe is from up to 2.7; bhserve-admin.exe may be installing a part of Windows.
    if not RunsHere('bhserve.exe bhserve-engine.exe bhserve-admin.exe', False) then Break;
    Sleep(500);
  end;
  RunsHere('bhserve.exe bhserve-engine.exe', True);
  Sleep(700);   // let the file handles release before the copy
  // Not stopped by force: it could be in the middle of a part of Windows. Its file can't be replaced while it runs.
  if RunsHere('bhserve-admin.exe', False) then
    Result := 'BHServe is still installing something that needs the administrator. Wait until it is done, then run this setup again.';
end;

procedure OpenWebsite(Sender: TObject);
var ErrorCode: Integer;
begin
  ShellExec('open', '{#MyAppURL}', '', '', SW_SHOWNORMAL, ewNoWait, ErrorCode);
end;

// Add a clickable "www.biswashost.com" link near the bottom of the welcome page.
procedure InitializeWizard;
var Link: TNewStaticText;
begin
  // Free up a strip at the bottom of the welcome text for the link.
  WizardForm.WelcomeLabel2.Height := WizardForm.WelcomePage.Height - WizardForm.WelcomeLabel2.Top - ScaleY(34);
  Link := TNewStaticText.Create(WizardForm);
  Link.Parent := WizardForm.WelcomePage;
  Link.Caption := 'www.biswashost.com';
  Link.Cursor := crHand;
  Link.Font.Style := [fsUnderline];
  Link.Font.Color := clBlue;
  Link.OnClick := @OpenWebsite;
  Link.Left := WizardForm.WelcomeLabel2.Left;
  Link.Top := WizardForm.WelcomePage.Height - ScaleY(26);
end;

// WebView2 Evergreen runtime present? (per-machine 64/32-bit keys, then per-user)
function NeedsWebView2: Boolean;
var v: string;
begin
  Result := not (
    (RegQueryStringValue(HKLM, 'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', v) and (v <> '') and (v <> '0.0.0.0')) or
    (RegQueryStringValue(HKLM, 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', v) and (v <> '') and (v <> '0.0.0.0')) or
    (RegQueryStringValue(HKCU, 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', v) and (v <> '') and (v <> '0.0.0.0')));
end;

const
  EnvKey = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';
  OurKey = 'SOFTWARE\BiswasHost\BHServe';
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

// Written only when this installer put {app} on PATH, so that uninstalling takes out nothing the user added.
procedure RememberPath;
begin
  RegWriteStringValue(HKLM, OurKey, 'PathAdded', ExpandConstant('{app}'));
end;

procedure RemoveFromPath(Dir: string);
var
  Old, Rest, Part, Kept: string;
  P: Integer;
  Found: Boolean;
begin
  if not RegQueryStringValue(HKLM, EnvKey, 'Path', Old) then exit;
  Rest := Old + ';';
  Kept := '';
  Found := False;
  while Rest <> '' do
  begin
    P := Pos(';', Rest);
    Part := Copy(Rest, 1, P - 1);
    Rest := Copy(Rest, P + 1, Length(Rest));
    if CompareText(RemoveBackslashUnlessRoot(Trim(Part)), RemoveBackslashUnlessRoot(Dir)) = 0 then
      Found := True
    else
      Kept := Kept + Part + ';';
  end;
  // Everything else on PATH stays exactly as it was (Kept ends with the one ";" added above).
  if Found then RegWriteExpandStringValue(HKLM, EnvKey, 'Path', Copy(Kept, 1, Length(Kept) - 1));
end;

// One Windows user's "start at login", when it is this BHServe: "C:\...\BHServe.App.exe" --tray
procedure ForgetLogin(Root: Integer; Key: string);
var V: string;
begin
  if RegQueryStringValue(Root, Key, 'BHServe', V) and
     (Pos('"' + Lowercase(AddBackslash(ExpandConstant('{app}')) + '{#MyAppExe}') + '"', Lowercase(V)) = 1) then
    RegDeleteValue(Root, Key, 'BHServe');
end;

// Uninstall: the start-at-login entry and our PATH entry pointed at files that are gone now.
// The user's sites and data (%LOCALAPPDATA%\BHServe) stay.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  App, V: string;
  Users: TArrayOfString;
  i: Integer;
begin
  // The app of any user: Windows does not delete the file of a program that runs.
  if CurUninstallStep = usUninstall then
    if RunsHere('{#MyAppExe}', True) then Sleep(700);
  if CurUninstallStep <> usPostUninstall then exit;
  App := ExpandConstant('{app}');
  ForgetLogin(HKCU, RunKey);
  // The administrator who uninstalls can be another user than the one who works here. Windows has the settings of those
  // who are signed in; the entry of others does nothing, the program is gone.
  if RegGetSubkeyNames(HKU, '', Users) then
    for i := 0 to GetArrayLength(Users) - 1 do
      ForgetLogin(HKU, Users[i] + '\' + RunKey);
  if RegQueryStringValue(HKLM, OurKey, 'PathAdded', V) and (CompareText(V, App) = 0) then
  begin
    RemoveFromPath(App);
    RegDeleteValue(HKLM, OurKey, 'PathAdded');
    RegDeleteKeyIfEmpty(HKLM, OurKey);
    RegDeleteKeyIfEmpty(HKLM, 'SOFTWARE\BiswasHost');
  end;
end;

function NeedsAddPath(Param: string): Boolean;
var
  OrigPath: string;
begin
  if not RegQueryStringValue(HKLM,
    'SYSTEM\CurrentControlSet\Control\Session Manager\Environment',
    'Path', OrigPath) then
  begin
    Result := True;
    exit;
  end;
  // Only add if our dir isn't already on PATH (case-insensitive, delimited match).
  // Somebody may have added it by hand with a backslash at the end.
  Param := ';' + Uppercase(ExpandConstant(Param));
  OrigPath := ';' + Uppercase(OrigPath) + ';';
  Result := (Pos(Param + ';', OrigPath) = 0) and (Pos(Param + '\;', OrigPath) = 0);
end;
