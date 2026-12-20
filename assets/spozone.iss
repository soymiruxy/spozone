[Setup]
AppId={{7B6F1B51-9E12-4A43-B44D-5A3B7D92C101}
AppName=Spozone
AppVersion=0.1.2
AppPublisher=soymiruxy
AppPublisherURL=https://github.com/soymiruxy/spozone
DefaultDirName={autopf}\Spozone
DefaultGroupName=Spozone
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\dist
OutputBaseFilename=Spozone-Setup-x86_64
SetupIconFile=spozone.ico
UninstallDisplayIcon={app}\spozone.exe
VersionInfoVersion=0.1.2.0
VersionInfoCompany=soymiruxy
VersionInfoDescription=Instalador de Spozone
VersionInfoProductName=Spozone
VersionInfoProductVersion=0.1.2
VersionInfoCopyright=soymiruxy
Compression=lzma2/normal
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
Name: "{autoprograms}\Spozone"; Filename: "{app}\spozone.exe"; WorkingDir: "{app}"; IconFilename: "{app}\spozone.exe"
Name: "{autodesktop}\Spozone"; Filename: "{app}\spozone.exe"; WorkingDir: "{app}"; IconFilename: "{app}\spozone.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\spozone.exe"; Description: "Abrir Spozone"; Flags: nowait postinstall skipifsilent

#define BundledTools FileExists("..\dist\spozone\tools\mpv.exe") && FileExists("..\dist\spozone\tools\ffmpeg.exe") && FileExists("..\dist\spozone\tools\yt-dlp.exe") && FileExists("..\dist\spozone\tools\python\python.exe")

#if !BundledTools
[Code]
var
  DepsPage: TInputOptionWizardPage;
  DepHasMpv: Boolean;
  DepHasFfmpeg: Boolean;
  DepHasYtdlp: Boolean;
  DepHasPython: Boolean;

function IsUsablePythonPath(const P: String): Boolean;
begin
  Result := (P <> '') and (Pos('windowsapps', LowerCase(P)) = 0);
end;

function FindInTree(const RootDir, ExeName: String; Depth: Integer): Boolean;
var
  FindRec: TFindRec;
  Candidate: String;
begin
  Result := False;
  if (Depth <= 0) or (not DirExists(RootDir)) then
    Exit;
  Candidate := AddBackslash(RootDir) + ExeName;
  if FileExists(Candidate) and ((LowerCase(ExeName) <> 'python.exe') or IsUsablePythonPath(Candidate)) then
  begin
    Result := True;
    Exit;
  end;
  if FindFirst(AddBackslash(RootDir) + '*', FindRec) then
  begin
    try
      repeat
        if (FindRec.Attributes and FILE_ATTRIBUTE_DIRECTORY) <> 0 then
        begin
          if (FindRec.Name <> '.') and (FindRec.Name <> '..') then
          begin
            if FindInTree(AddBackslash(RootDir) + FindRec.Name, ExeName, Depth - 1) then
            begin
              Result := True;
              Exit;
            end;
          end;
        end;
      until not FindNext(FindRec);
    finally
      FindClose(FindRec);
    end;
  end;
end;

function HasInKnownDirs(const RootDir, ExeName: String; IsPython: Boolean): Boolean;
begin
  Result := False;
  if not DirExists(RootDir) then
    Exit;
  if LowerCase(ExeName) = 'mpv.exe' then
  begin
    Result := FileExists(AddBackslash(RootDir) + 'MPV Player\mpv.exe')
      or FileExists(AddBackslash(RootDir) + 'mpv\mpv.exe')
      or FileExists(AddBackslash(RootDir) + 'mpv\bin\mpv.exe');
    Exit;
  end;
  if LowerCase(ExeName) = 'ffmpeg.exe' then
  begin
    Result := FileExists(AddBackslash(RootDir) + 'ffmpeg\bin\ffmpeg.exe')
      or FileExists(AddBackslash(RootDir) + 'ffmpeg\ffmpeg.exe')
      or FileExists(AddBackslash(RootDir) + 'Gyan\FFmpeg\bin\ffmpeg.exe');
    Exit;
  end;
  if IsPython then
    Result := FindInTree(AddBackslash(RootDir) + 'Python', 'python.exe', 2);
end;

function HasExe(const ExeName: String; IsPython: Boolean): Boolean;
var
  Found: String;
  LocalDir: String;
  PfDir: String;
begin
  Result := False;
  LocalDir := ExpandConstant('{localappdata}');
  if IsWin64 then
    PfDir := ExpandConstant('{commonpf64}')
  else
    PfDir := ExpandConstant('{commonpf}');
  if HasInKnownDirs(PfDir, ExeName, IsPython) then
  begin
    Result := True;
    Exit;
  end;
  if IsWin64 and HasInKnownDirs(ExpandConstant('{commonpf32}'), ExeName, IsPython) then
  begin
    Result := True;
    Exit;
  end;
  if HasInKnownDirs(AddBackslash(LocalDir) + 'Programs', ExeName, IsPython) then
  begin
    Result := True;
    Exit;
  end;
  Found := FileSearch(ExeName, GetEnv('PATH'));
  if (Found <> '') and ((not IsPython) or IsUsablePythonPath(Found)) then
  begin
    Result := True;
    Exit;
  end;
  if FileExists(AddBackslash(LocalDir) + 'Microsoft\WinGet\Links\' + ExeName) then
  begin
    Result := True;
    Exit;
  end;
  if FindInTree(AddBackslash(LocalDir) + 'Microsoft\WinGet\Packages', ExeName, 4) then
  begin
    Result := True;
    Exit;
  end;
end;

function DepLabel(const Name, Purpose: String; AlreadyInstalled: Boolean): String;
begin
  if AlreadyInstalled then
    Result := Name + ' — ' + Purpose + ' (ya instalado)'
  else
    Result := Name + ' — ' + Purpose + ' (faltante: se instalara la ultima version)';
end;

procedure InitializeWizard;
begin
  DepHasMpv := HasExe('mpv.exe', False);
  DepHasFfmpeg := HasExe('ffmpeg.exe', False);
  DepHasYtdlp := HasExe('yt-dlp.exe', False);
  DepHasPython := HasExe('python.exe', True) or HasExe('python3.exe', True);

  DepsPage := CreateInputOptionPage(
    wpSelectTasks,
    'Dependencias del sistema',
    'Spozone detecto automaticamente que herramientas faltan en tu equipo.',
    'Las opciones marcadas se instalaran con su version mas reciente al terminar de copiar Spozone. Windows puede pedir permisos de administrador si WinGet los requiere.',
    False,
    False
  );
  DepsPage.Add(DepLabel('mpv', 'reproduccion de audio', DepHasMpv));
  DepsPage.Add(DepLabel('FFmpeg', 'descargas MP3/M4A/OPUS/FLAC', DepHasFfmpeg));
  DepsPage.Add(DepLabel('yt-dlp', 'busqueda y extraccion de audio', DepHasYtdlp));
  DepsPage.Add(DepLabel('Python 3', 'importacion de playlists y carga rapida', DepHasPython));

  DepsPage.Values[0] := not DepHasMpv;
  DepsPage.Values[1] := not DepHasFfmpeg;
  DepsPage.Values[2] := not DepHasYtdlp;
  DepsPage.Values[3] := not DepHasPython;
end;

function BuildDepsArg: String;
begin
  Result := '';
  if DepsPage.Values[0] then
    Result := Result + 'mpv,';
  if DepsPage.Values[1] then
    Result := Result + 'ffmpeg,';
  if DepsPage.Values[2] then
    Result := Result + 'yt-dlp,';
  if DepsPage.Values[3] then
    Result := Result + 'python,';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  DepsArg: String;
  PsExe: String;
  ScriptPath: String;
  ToolsPath: String;
  Params: String;
  ResultCode: Integer;
begin
  if CurStep = ssPostInstall then
  begin
    DepsArg := BuildDepsArg;
    if DepsArg <> '' then
    begin
      PsExe := ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe');
      ScriptPath := ExpandConstant('{app}\assets\install-deps.ps1');
      ToolsPath := ExpandConstant('{app}\tools');
      if FileExists(ScriptPath) then
      begin
        Params := '-NoProfile -ExecutionPolicy Bypass -File "' + ScriptPath + '" -ToolsDir "' + ToolsPath + '" -Deps "' + DepsArg + '"';
        if not Exec(PsExe, Params, '', SW_SHOW, ewWaitUntilTerminated, ResultCode) then
          MsgBox('No se pudo abrir el asistente de dependencias. Puedes ejecutarlo luego desde ' + ScriptPath, mbInformation, MB_OK)
        else if ResultCode <> 0 then
          MsgBox('Spozone se instalo correctamente, pero alguna dependencia no pudo descargarse automaticamente. Revisa la consola o ejecuta Spozone para comprobar que falta.', mbInformation, MB_OK);
      end;
    end;
  end;
end;
#endif
