; TREM-Go Windows 安裝程式（Inno Setup 6）
; 由 release.yml 呼叫：ISCC /DAppVersion=<version> packaging\windows\trem-go.iss
; 每位使用者安裝（不需管理員）：預設裝到 %LOCALAPPDATA%\Programs\TREM-Go，
; 自動更新才能替換執行檔。

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{8F0E4B1C-6D2A-4C3E-9B7F-2A5D1C8E3F90}
AppName=TREM-Go
AppVersion={#AppVersion}
AppVerName=TREM-Go {#AppVersion}
AppPublisher=TREM-Go
AppPublisherURL=https://github.com/walbcglgh/TREM-Go
AppSupportURL=https://github.com/walbcglgh/TREM-Go/issues
AppUpdatesURL=https://github.com/walbcglgh/TREM-Go/releases
DefaultDirName={autopf}\TREM-Go
DefaultGroupName=TREM-Go
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\..\dist
OutputBaseFilename=TREM-Go-{#AppVersion}-windows-x86_64-setup
Compression=lzma2
SolidCompression=yes
SetupIconFile=..\..\crates\trem-go\assets\logo.ico
WizardStyle=modern
UninstallDisplayName=TREM-Go
UninstallDisplayIcon={app}\trem-go.exe

[Files]
Source: "..\..\target\release\trem-go.exe"; DestDir: "{app}"; Flags: ignoreversion

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Icons]
Name: "{group}\TREM-Go"; Filename: "{app}\trem-go.exe"
Name: "{autodesktop}\TREM-Go"; Filename: "{app}\trem-go.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\trem-go.exe"; Description: "{cm:LaunchProgram,TREM-Go}"; Flags: nowait postinstall skipifsilent
