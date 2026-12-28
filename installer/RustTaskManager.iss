; Build: ISCC.exe /DVersion=0.1.0 installer\RustTaskManager.iss   (after `cargo build --release`)
#ifndef Version
  #define Version "0.1.0"
#endif
; Numeric part for the file version: 1.2.3-beta.4 -> 1.2.3
#define Dash Pos("-", Version)
#define NumericVersion (Dash > 0 ? Copy(Version, 1, Dash - 1) : Version)

[Setup]
AppId={{6C1C1D53-6F0B-4B0E-9C3B-52A4B1C7F2D8}
AppName=RustTaskManager
AppVersion={#Version}
AppPublisher=TheGalitube
AppPublisherURL=https://github.com/TheGalitube/RustTaskManager
VersionInfoVersion={#NumericVersion}
VersionInfoCompany=TheGalitube
VersionInfoDescription=RustTaskManager Setup
VersionInfoProductName=RustTaskManager
AppSupportURL=https://github.com/TheGalitube/RustTaskManager/issues
; Program Files is writable for administrators only. The Task Manager replacement
; requires that, because every user's Ctrl+Shift+Esc would start this file.
DefaultDirName={autopf}\RustTaskManager
DisableDirPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19045
DefaultGroupName=RustTaskManager
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
OutputDir=..\target\installer
OutputBaseFilename=RustTaskManager-{#Version}-setup-x64
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\RustTaskManager.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; Held by the running program, also while it waits in the notification area. Setup and the
; uninstaller ask to exit it first, otherwise the EXE could not be replaced or removed.
AppMutex=RustTaskManager.Running
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"

[CustomMessages]
en.DesktopIcon=Create a desktop shortcut
de.DesktopIcon=Desktopverknüpfung erstellen
en.Launch=Start RustTaskManager
de.Launch=RustTaskManager starten
en.RestoreFailed=The Windows Task Manager could not be restored, so nothing was removed.%n%nRun "Restore-TaskManager.cmd" in the recovery folder as administrator, then uninstall again.
de.RestoreFailed=Der Windows Task-Manager konnte nicht wiederhergestellt werden. Es wurde nichts entfernt.%n%nFühren Sie "Restore-TaskManager.cmd" im Ordner "recovery" als Administrator aus und deinstallieren Sie danach erneut.
en.Recover=Restore Windows Task Manager
en.DeleteSettings=Also delete the settings and the app history of this user?
de.Recover=Windows-Task-Manager wiederherstellen
de.DeleteSettings=Auch die Einstellungen und den App-Verlauf dieses Benutzers löschen?

[Tasks]
Name: "desktopicon"; Description: "{cm:DesktopIcon}"; Flags: unchecked

[Files]
Source: "..\target\release\RustTaskManager.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\recovery\Restore-TaskManager.cmd"; DestDir: "{app}\recovery"; Flags: ignoreversion
Source: "..\docs\RECOVERY.md"; DestDir: "{app}\recovery"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\RustTaskManager"; Filename: "{app}\RustTaskManager.exe"
; Works without our EXE, for the case that a virus scanner has removed it.
Name: "{autoprograms}\{cm:Recover}"; Filename: "{app}\recovery\Restore-TaskManager.cmd"
Name: "{autodesktop}\RustTaskManager"; Filename: "{app}\RustTaskManager.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\RustTaskManager.exe"; Description: "{cm:Launch}"; Flags: nowait postinstall skipifsilent runasoriginaluser
; After an update from within the program.
Filename: "{app}\RustTaskManager.exe"; Flags: nowait runasoriginaluser; Check: Updating

[Code]
const
  Ifeo = 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe';
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

{ Started by the program itself, see src/integration/updates.rs. }
function Updating: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

{ Runs with administrator rights. The mutex tells the program that it may exit now. }
function InitializeSetup: Boolean;
var
  I: Integer;
begin
  Result := True;
  if Updating then
  begin
    CreateMutex('RustTaskManager.Updating');
    I := 0;
    while CheckForMutexes('RustTaskManager.Running') and (I < 100) do
    begin
      Sleep(100);
      I := I + 1;
    end;
  end;
end;

function Replaced: Boolean;
var
  Command: String;
begin
  Result := RegQueryStringValue(HKLM64, Ifeo, 'Debugger', Command)
    and (Pos('\rusttaskmanager.exe', Lowercase(Command)) > 0);
end;

{ Without this, Ctrl+Shift+Esc would start a program that no longer exists. }
function InitializeUninstall: Boolean;
var
  Code: Integer;
begin
  Result := True;
  if Replaced then
  begin
    Exec(ExpandConstant('{app}\RustTaskManager.exe'), '--restore-taskmgr', '', SW_HIDE, ewWaitUntilTerminated, Code);
    if Replaced then
    begin
      SuppressibleMsgBox(CustomMessage('RestoreFailed'), mbCriticalError, MB_OK, IDOK);
      Result := False;
    end;
  end;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Command, Data: String;
begin
  if Step = usUninstall then
  begin
    if RegQueryStringValue(HKCU, RunKey, 'RustTaskManager', Command)
      and (Pos(Lowercase(ExpandConstant('{app}\')), Lowercase(Command)) > 0) then
      RegDeleteValue(HKCU, RunKey, 'RustTaskManager');
  end;
  if Step = usPostUninstall then
  begin
    Data := ExpandConstant('{localappdata}\RustTaskManager');
    if DirExists(Data)
      and (SuppressibleMsgBox(CustomMessage('DeleteSettings'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES) then
    begin
      DeleteFile(Data + '\config.json');
      DeleteFile(Data + '\config.json.bad');
      DeleteFile(Data + '\history.json');
      RemoveDir(Data);
    end;
  end;
end;
