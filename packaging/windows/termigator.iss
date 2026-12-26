; Inno Setup script of the Windows installer. Built by scripts/make-windows-installer.ps1, which
; stages the app (bin\termigator.exe with its Qt/KF6 DLLs, QML and plugins; share\ with the Breeze
; colour schemes and fonts) and passes:
;   /DAppVersion=<x.y.z>  /DStage=<staged folder>  /DOutDir=<where the setup .exe goes>
;   /DLicense=<text of the licence page: LICENSE and MICROSOFT-RUNTIME.txt>
; The wizard asks whether to install for this user only (no administrator rights,
; %LOCALAPPDATA%\Programs) or for all users (Program Files).
;
; Termigator updates itself with this installer (Help -> Check for Updates; termigator-core
; update_install::installer_args): /SILENT /CURRENTUSER|/ALLUSERS /DIR=<its folder> /LOG=<file>
; plus two parameters of its own, see [Code]: /WAITPID=<pid> and /RELAUNCH=1. /SILENT skips the
; licence page, so such an update shows the terms of Microsoft's runtime itself (RuntimeTermsAccepted).

#ifndef AppVersion
  #error AppVersion is not set (/DAppVersion=...)
#endif
#ifndef Stage
  #error Stage is not set (/DStage=...)
#endif
#ifndef OutDir
  #define OutDir "."
#endif
#ifndef License
  #error License is not set (/DLicense=...)
#endif

[Setup]
AppId={{8F0C2B6E-5A0B-4E7E-9C1D-6B9E1F2A7C31}
AppName=Termigator
AppVersion={#AppVersion}
AppVerName=Termigator {#AppVersion}
AppPublisher=Termigator
AppPublisherURL=https://github.com/Ernold11/Termigator
AppSupportURL=https://github.com/Ernold11/Termigator/issues
AppUpdatesURL=https://github.com/Ernold11/Termigator/releases
DefaultDirName={autopf}\Termigator
DefaultGroupName=Termigator
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
; commandline: /CURRENTUSER or /ALLUSERS from an update keeps the install mode without the dialog.
PrivilegesRequiredOverridesAllowed=commandline dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutDir}
OutputBaseFilename=termigator-{#AppVersion}-setup
SetupIconFile=..\..\assets\termigator.ico
LicenseFile={#License}
UninstallDisplayIcon={app}\bin\termigator.exe
UninstallDisplayName=Termigator
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "polish"; MessagesFile: "compiler:Languages\Polish.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; First: InitializeSetup reads it before anything else is unpacked.
Source: "{#Stage}\share\licenses\MICROSOFT-RUNTIME.txt"; Flags: dontcopy
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Termigator"; Filename: "{app}\bin\termigator.exe"; WorkingDir: "{userdocs}"
Name: "{autodesktop}\Termigator"; Filename: "{app}\bin\termigator.exe"; WorkingDir: "{userdocs}"; Tasks: desktopicon

[Run]
; One start without a window that quits at the first frame: the antivirus scans the DLLs and Qt
; builds its QML cache now, not at the user's first start.
Filename: "{app}\bin\termigator.exe"; Parameters: "--warm-up"; StatusMsg: "Preparing the first start..."; Flags: runhidden waituntilterminated
Filename: "{app}\bin\termigator.exe"; Description: "{cm:LaunchProgram,Termigator}"; Flags: nowait postinstall skipifsilent
; An update from inside the app: the new version, with the tabs the old one left open.
Filename: "{app}\bin\termigator.exe"; Parameters: "--restore-session"; Flags: nowait runasoriginaluser; Check: RelaunchRequested

; The user's settings (%APPDATA%\termigator) stay on uninstall and on update, like on Linux.

[Code]
// An update replaces the whole app tree: DLLs, plugins or QML (bin\qml) dropped by a newer Qt/KF6
// must not linger next to the new ones. The old bin\ and share\ are moved aside (*.update-old) and
// deleted once the new ones are in place; when the installation fails or is cancelled they are put
// back, so the installed version keeps working. The uninstaller and the user's settings live
// elsewhere and are never touched.
//
// /WAITPID=<pid>: Termigator started this update and quits now; nothing is touched before it is gone.
// /RELAUNCH=1: start Termigator afterwards ([Run]), the old version too when the update failed.

const
  SYNCHRONIZE = $00100000;
  WAIT_TIMEOUT = $00000102;
  OldSuffix = '.update-old';

function OpenProcess(dwDesiredAccess: Cardinal; bInheritHandle: BOOL; dwProcessId: Cardinal): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function WaitForSingleObject(hHandle: THandle; dwMilliseconds: Cardinal): Cardinal;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function CloseHandle(hObject: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';

var
  AppDir: String;
  MovedBin, MovedShare, Installed: Boolean;

function RelaunchRequested: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

// An update from inside the app has no licence page. It asks here, once: when the installed version
// came without these terms (0.12.1 and older) or with other ones. In the installer, not in the app:
// the app that starts the update may be older than the terms.
function RuntimeTermsAccepted: Boolean;
var
  Terms, Known: AnsiString;
begin
  Result := True;
  if not RelaunchRequested then
    exit;
  ExtractTemporaryFile('MICROSOFT-RUNTIME.txt');
  if not LoadStringFromFile(ExpandConstant('{tmp}\MICROSOFT-RUNTIME.txt'), Terms) then
    RaiseException('Cannot read MICROSOFT-RUNTIME.txt');
  if LoadStringFromFile(AddBackslash(ExpandConstant('{param:DIR|}')) + 'share\licenses\MICROSOFT-RUNTIME.txt', Known)
    and (Known = Terms) then
    exit;
  Result := TaskDialogMsgBox('This update contains Microsoft libraries with their own terms', String(Terms),
    mbInformation, MB_OKCANCEL, ['I &accept the terms', 'Cancel the update'], 0) = IDOK;
  Log(Format('Terms of the Microsoft runtime accepted: %d', [Ord(Result)]));
end;

function InitializeSetup: Boolean;
begin
  Result := RuntimeTermsAccepted;
end;

// Before the Restart Manager looks for running copies: the copy that started the update quits by
// itself (it exits right after starting this installer).
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Pid: Integer;
  Process: THandle;
begin
  Result := '';
  Pid := StrToIntDef(ExpandConstant('{param:WAITPID|0}'), 0);
  if Pid <= 0 then
    exit;
  Process := OpenProcess(SYNCHRONIZE, False, Pid);
  if Process = 0 then
    exit; // already gone
  try
    Log(Format('Waiting for Termigator (process %d) to quit', [Pid]));
    if WaitForSingleObject(Process, 60000) = WAIT_TIMEOUT then
      Result := 'Termigator is still running. Close it and start the update again.';
  finally
    CloseHandle(Process);
  end;
end;

// Moves <app>\<name> aside; retried for a while (an antivirus scan may hold a file). False when it
// is not there or cannot be moved: then the old files are deleted instead, as before rollback
// existed (the update still works, it just cannot be undone).
function MoveAside(Name: String): Boolean;
var
  Dir: String;
  I: Integer;
begin
  Result := False;
  Dir := AddBackslash(AppDir) + Name;
  if DirExists(Dir + OldSuffix) then
    DelTree(Dir + OldSuffix, True, True, True);
  if not DirExists(Dir) then
    exit;
  for I := 1 to 20 do begin
    if RenameFile(Dir, Dir + OldSuffix) then begin
      Log('Moved aside: ' + Dir);
      Result := True;
      exit;
    end;
    Sleep(500);
  end;
  Log('Cannot move aside, deleting instead: ' + Dir);
  DelTree(Dir, True, True, True);
end;

procedure PutBack(Name: String);
var
  Dir: String;
begin
  Dir := AddBackslash(AppDir) + Name;
  if DirExists(Dir) then
    DelTree(Dir, True, True, True);
  if RenameFile(Dir + OldSuffix, Dir) then
    Log('Put back: ' + Dir)
  else
    Log('Cannot put back: ' + Dir);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then begin
    AppDir := ExpandConstant('{app}');
    // A previous update that died half-way: its old tree is the last working one.
    if not DirExists(AddBackslash(AppDir) + 'bin') and DirExists(AddBackslash(AppDir) + 'bin' + OldSuffix) then
      PutBack('bin');
    MovedBin := MoveAside('bin');
    MovedShare := MoveAside('share');
  end else if CurStep = ssPostInstall then begin
    Installed := True;
    DelTree(AddBackslash(AppDir) + 'bin' + OldSuffix, True, True, True);
    DelTree(AddBackslash(AppDir) + 'share' + OldSuffix, True, True, True);
  end;
end;

procedure DeinitializeSetup;
var
  Dir: String;
  ResultCode: Integer;
begin
  if Installed then
    exit;
  if MovedBin then
    PutBack('bin');
  if MovedShare then
    PutBack('share');
  // The update failed or was cancelled: the old version comes back, as the user left it.
  if RelaunchRequested then begin
    Dir := AppDir;
    if Dir = '' then
      Dir := ExpandConstant('{param:DIR|}');
    if FileExists(AddBackslash(Dir) + 'bin\termigator.exe') then
      ExecAsOriginalUser(AddBackslash(Dir) + 'bin\termigator.exe', '--restore-session', '', SW_SHOWNORMAL, ewNoWait, ResultCode);
  end;
end;
