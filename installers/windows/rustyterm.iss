; RustyTerm - Windows x64 per-user installer (Inno Setup 6 or newer).
;
; Built by scripts/package-windows.ps1 or the Release workflow:
;   ISCC.exe /DAppVersion=0.2.1 installers\windows\rustyterm.iss
; Output: ..\..\dist\rustyterm-<version>-windows-x64-setup.exe
;
; Design notes:
; - Per-user install under %LOCALAPPDATA%\Programs\RustyTerm
;   (PrivilegesRequired=lowest), so the executable directory is writable by the
;   user and the in-app updater can stage and rename rustyterm.exe without
;   administrator rights.
; - Uninstall removes only the installed files and shortcuts. It never touches
;   user data in %LOCALAPPDATA%\RustyTerm (vault, settings, logs): this script
;   deliberately does not reference that directory.
; - Silent install: /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
;   (no elevation prompt, does not launch the app).

#ifndef AppVersion
  #define AppVersion "0.2.1"
#endif

#define AppName "RustyTerm"
#define AppExeName "rustyterm.exe"
#define AppPublisher "RustyTerm contributors"
#define AppURL "https://github.com/systemEDOM/rustyterm"

[Setup]
; Stable installer identity for upgrades and uninstall entries.
AppId={{8C4B2A7E-5D31-4F6A-9B0E-2F7D1A6C9E84}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
VersionInfoVersion={#AppVersion}
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} Setup
VersionInfoProductName={#AppName}
VersionInfoProductVersion={#AppVersion}

; Per-user install: no admin rights, writable application directory for the updater.
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableWelcomePage=no
AllowNoIcons=yes

; x64 Windows only (x64compatible also covers x64 emulation on Windows on Arm).
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

SetupIconFile=..\..\branding\favicon.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName} {#AppVersion}

OutputDir=..\..\dist
OutputBaseFilename=rustyterm-{#AppVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
ChangesAssociations=no
ShowLanguageDialog=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\release\rustyterm.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\CHANGELOG.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\LICENSE-MIT"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\..\LICENSE-APACHE"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\..\SECURITY.md"; DestDir: "{app}\licenses"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\apps\desktop\assets\fonts\OFL-*.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\branding\fonts\OFL-*.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{group}\{cm:UninstallProgram,{#AppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

; No [UninstallDelete] entry: user data under %LOCALAPPDATA%\RustyTerm is never
; removed by the uninstaller.
