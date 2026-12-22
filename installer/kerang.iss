; Kerang Windows installer (Inno Setup 6). Built by scripts/make-installer.ps1.
; Per-user install, no administrator rights needed.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{7B0E4C1A-5F2D-4E8B-9C36-2A1D8F4B6E90}
AppName=Kerang
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\Kerang
DefaultGroupName=Kerang
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir=..\dist
OutputBaseFilename=Kerang-{#AppVersion}-windows-x64-setup
SetupIconFile=kerang.ico
UninstallDisplayIcon={app}\kerang.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"

[Files]
Source: "..\dist\windows\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

; WorkingDir is the agent's workspace: the user's home, not the install folder.
[Icons]
Name: "{group}\Kerang"; Filename: "{app}\kerang.exe"; WorkingDir: "{%USERPROFILE}"
Name: "{autodesktop}\Kerang"; Filename: "{app}\kerang.exe"; WorkingDir: "{%USERPROFILE}"; Tasks: desktopicon

[Run]
Filename: "{app}\kerang.exe"; WorkingDir: "{%USERPROFILE}"; Description: "{cm:LaunchProgram,Kerang}"; Flags: nowait postinstall skipifsilent

[Code]
// The model (1.8 GB) and chat sessions live outside the install folder.
// Keep them unless the user says otherwise.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if (CurUninstallStep = usPostUninstall) and not UninstallSilent then
    if MsgBox('Also delete the downloaded model (1.8 GB) and chat history?',
              mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DelTree(ExpandConstant('{userappdata}\Kerang'), True, True, True);
end;
