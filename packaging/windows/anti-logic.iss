; Anti-Logic Windows Installer (Inno Setup 6)
; Builds a per-user (no Admin required unless overridden) Setup EXE with portable assets,
; Start Menu/Desktop shortcuts, `.alo` file association, and clean uninstall support.

#ifndef AppVersion
  #define AppVersion "2.9.0-rc.5"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\dist\anti-logic-windows-x86_64"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
AppId={{8D6E8F64-2B8D-4D9A-9D5E-8B53E9C2A741}
AppName=Anti-Logic
AppVersion={#AppVersion}
AppPublisher=PatchTrail
AppPublisherURL=https://github.com/PatchTrail/Anti-Logic
AppSupportURL=https://github.com/PatchTrail/Anti-Logic/issues
DefaultDirName={autopf}\Anti-Logic
DefaultGroupName=Anti-Logic
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\..\assets\branding\anti-logic.ico
UninstallDisplayIcon={app}\anti-logic.exe
OutputDir={#OutputDir}
OutputBaseFilename=anti-logic-v{#AppVersion}-windows-x86_64-setup
ChangesAssociations=yes
LicenseFile=..\..\LICENSE

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "associatealo"; Description: "Associate .alo project files with Anti-Logic"; GroupDescription: "File associations:"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Anti-Logic"; Filename: "{app}\anti-logic.exe"
Name: "{group}\User Manual"; Filename: "{app}\USER_MANUAL.md"
Name: "{group}\Uninstall Anti-Logic"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Anti-Logic"; Filename: "{app}\anti-logic.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\.alo"; ValueType: string; ValueName: ""; ValueData: "AntiLogic.Project"; Flags: uninsdeletevalue; Tasks: associatealo
Root: HKA; Subkey: "Software\Classes\.alo\OpenWithProgids"; ValueType: string; ValueName: "AntiLogic.Project"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associatealo
Root: HKA; Subkey: "Software\Classes\AntiLogic.Project"; ValueType: string; ValueName: ""; ValueData: "Anti-Logic Project"; Flags: uninsdeletekey; Tasks: associatealo
Root: HKA; Subkey: "Software\Classes\AntiLogic.Project\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\anti-logic.exe,0"; Tasks: associatealo
Root: HKA; Subkey: "Software\Classes\AntiLogic.Project\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\anti-logic.exe"" --open ""%1"""; Tasks: associatealo

[Run]
Filename: "{app}\anti-logic.exe"; Description: "{cm:LaunchProgram,Anti-Logic}"; Flags: nowait postinstall skipifsilent
