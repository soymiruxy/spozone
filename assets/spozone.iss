[Setup]
AppId={{7B6F1B51-9E12-4A43-B44D-5A3B7D92C101}
AppName=Spozone
AppVersion=0.1.0
AppPublisher=soymiruxy
AppPublisherURL=https://github.com/soymiruxy/spozone
DefaultDirName={autopf}\Spozone
DefaultGroupName=Spozone
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\dist
OutputBaseFilename=Spozone-Setup-x86_64
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
DisableProgramGroupPage=yes

[Languages]
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[Tasks]
Name: "desktopicon"; Description: "Crear acceso directo en el escritorio"; GroupDescription: "Accesos directos:"; Flags: unchecked

[Files]
Source: "..\dist\spozone\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Spozone"; Filename: "{app}\spozone.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\Spozone"; Filename: "{app}\spozone.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\spozone.exe"; Description: "Abrir Spozone"; Flags: nowait postinstall skipifsilent
