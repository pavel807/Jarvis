[Setup]
AppId={{CD164073-0C55-4CA5-A262-A4256FBC67A9}
AppName=Jarvis
AppVersion=7.0.6
DefaultDirName={localappdata}\Programs\Jarvis
DefaultGroupName=Jarvis
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\..\crates\jarvis-ui\assets\app\Jarvis.ico
UninstallDisplayIcon={app}\Jarvis.exe
WizardStyle=modern
OutputDir=..\..\release-files
OutputBaseFilename=Jarvis-Windows-x64-Setup
Compression=lzma2
SolidCompression=yes
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[Files]
Source: "..\..\dist\Jarvis\*"; Excludes: "commands.toml,settings.toml"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\..\dist\Jarvis\commands.toml"; DestDir: "{app}"; Flags: onlyifdoesntexist uninsneveruninstall

[Icons]
Name: "{autoprograms}\Jarvis"; Filename: "{app}\Jarvis.exe"; WorkingDir: "{app}"

[Run]
Filename: "{app}\Jarvis.exe"; WorkingDir: "{app}"; Description: "{cm:LaunchProgram,Jarvis}"; Flags: nowait postinstall skipifsilent
