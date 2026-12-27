; Russet (Photato on Rust) Windows Native Installer (Inno Setup 6)
; Build in CI or locally via:
;   iscc /DAppVersion=1.0.0-rc1 /DAppArch=x64 /DBinaryPath=dist\russet-windows-x64.exe packaging\windows\russet.iss

#ifndef AppVersion
  #define AppVersion "1.0.0-rc1"
#endif
#ifndef AppArch
  #define AppArch "x64"
#endif
#ifndef BinaryPath
  #define BinaryPath "..\..\dist\russet-windows-x64.exe"
#endif
#ifndef IconPath
  #define IconPath "..\..\crates\russet-app\assets\russet.ico"
#endif

[Setup]
AppId={{7E84A29C-59F2-4D4B-A10E-2C3B7E8A1042}
AppName=Russet
AppVersion={#AppVersion}
AppVerName=Russet {#AppVersion} (Photato on Rust)
AppPublisher=FI Forensic Intelligence, Ltd.
AppPublisherURL=https://github.com/FI-Forensic-Intelligence/Russet
DefaultDirName={autopf}\Russet
DefaultGroupName=Russet
DisableProgramGroupPage=yes
LicenseFile=..\..\LICENSE-MIT
OutputDir=..\..\dist
OutputBaseFilename=Russet-{#AppVersion}-windows-{#AppArch}-setup
SetupIconFile={#IconPath}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
PrivilegesRequiredOverridesAllowed=dialog
ChangesAssociations=yes
#if AppArch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "assocpsd"; Description: "Register Russet as an editor for PSD, PSB, PNG, JPEG, and TIFF files"; GroupDescription: "File associations:"

[Files]
Source: "{#BinaryPath}"; DestDir: "{app}"; DestName: "Russet.exe"; Flags: ignoreversion
Source: "{#IconPath}"; DestDir: "{app}"; DestName: "russet.ico"; Flags: ignoreversion
Source: "..\..\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Russet"; Filename: "{app}\Russet.exe"; IconFilename: "{app}\russet.ico"
Name: "{group}\{cm:UninstallProgram,Russet}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Russet"; Filename: "{app}\Russet.exe"; IconFilename: "{app}\russet.ico"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\Russet.Document"; ValueType: string; ValueName: ""; ValueData: "Russet Image Document"; Flags: uninsdeletekey; Tasks: assocpsd
Root: HKA; Subkey: "Software\Classes\Russet.Document\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\russet.ico,0"; Tasks: assocpsd
Root: HKA; Subkey: "Software\Classes\Russet.Document\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Russet.exe"" ""%1"""; Tasks: assocpsd
Root: HKA; Subkey: "Software\Classes\.russet\OpenWithProgids"; ValueType: string; ValueName: "Russet.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assocpsd
Root: HKA; Subkey: "Software\Classes\.photato\OpenWithProgids"; ValueType: string; ValueName: "Russet.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assocpsd
Root: HKA; Subkey: "Software\Classes\.psd\OpenWithProgids"; ValueType: string; ValueName: "Russet.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assocpsd
Root: HKA; Subkey: "Software\Classes\.psb\OpenWithProgids"; ValueType: string; ValueName: "Russet.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assocpsd
Root: HKA; Subkey: "Software\Classes\.png\OpenWithProgids"; ValueType: string; ValueName: "Russet.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assocpsd
Root: HKA; Subkey: "Software\Classes\.jpg\OpenWithProgids"; ValueType: string; ValueName: "Russet.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assocpsd
Root: HKA; Subkey: "Software\Classes\.tif\OpenWithProgids"; ValueType: string; ValueName: "Russet.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assocpsd

[Run]
Filename: "{app}\Russet.exe"; Description: "{cm:LaunchProgram,Russet}"; Flags: nowait postinstall skipifsilent
