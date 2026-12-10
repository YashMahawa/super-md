; Reze for Windows installer (Inno Setup 6). Built by the release workflow:
;   ISCC /DVersion=0.8.0-beta.1 /DSource=<folder with Reze.exe, smd-engine.exe, LICENSE.txt> /O<out> reze.iss
; Per-user by default (no administrator prompt); "Install for all users" is
; offered when the person can elevate.

#ifndef Version
  #define Version "0.0.0"
#endif
#ifndef Source
  #define Source "."
#endif

[Setup]
AppId={{6B1E3D52-8F0A-4C1B-9E57-5A2D7C4F9E31}
AppName=Reze
AppVersion={#Version}
AppVerName=Reze {#Version}
AppPublisher=Reze
AppPublisherURL=https://reze.agichaos.dev
AppSupportURL=https://github.com/YashMahawa/reze/issues
DefaultDirName={autopf}\Reze
DefaultGroupName=Reze
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
LicenseFile={#Source}\LICENSE.txt
OutputBaseFilename=Reze-{#Version}-windows-x64-setup
SetupIconFile=..\..\desktop\windows-native\reze.ico
UninstallDisplayIcon={app}\Reze.exe
UninstallDisplayName=Reze
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes
CloseApplications=yes

[Tasks]
Name: desktopicon; Description: "Create a &desktop shortcut"; Flags: unchecked
Name: smdassoc; Description: "Open .reze and .smd notes with Reze"
Name: mdassoc; Description: "Add Reze to ""Open with"" for .md files"

[Files]
Source: "{#Source}\Reze.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Source}\smd-engine.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Source}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Source}\super-md-cli.exe"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#Source}\_internal\*"; DestDir: "{app}\_internal"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\Reze"; Filename: "{app}\Reze.exe"
Name: "{autodesktop}\Reze"; Filename: "{app}\Reze.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\Reze.Note"; ValueType: string; ValueName: ""; ValueData: "Reze note"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Reze.Note\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\Reze.exe,0"
Root: HKA; Subkey: "Software\Classes\Reze.Note\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Reze.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.reze"; ValueType: string; ValueName: ""; ValueData: "Reze.Note"; Flags: uninsdeletevalue; Tasks: smdassoc
Root: HKA; Subkey: "Software\Classes\.smd"; ValueType: string; ValueName: ""; ValueData: "Reze.Note"; Flags: uninsdeletevalue; Tasks: smdassoc
Root: HKA; Subkey: "Software\Classes\.reze\OpenWithProgids"; ValueType: string; ValueName: "Reze.Note"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.smd\OpenWithProgids"; ValueType: string; ValueName: "Reze.Note"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: string; ValueName: "Reze.Note"; ValueData: ""; Flags: uninsdeletevalue; Tasks: mdassoc
Root: HKA; Subkey: "Software\Classes\Applications\Reze.exe\SupportedTypes"; ValueType: string; ValueName: ".reze"; ValueData: ""; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\Reze.exe\SupportedTypes"; ValueType: string; ValueName: ".smd"; ValueData: ""; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\Reze.exe\SupportedTypes"; ValueType: string; ValueName: ".md"; ValueData: ""

[Run]
Filename: "{app}\Reze.exe"; Description: "Open Reze"; Flags: nowait postinstall skipifsilent
