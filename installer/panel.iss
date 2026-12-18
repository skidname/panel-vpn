#ifndef Version
  #define Version "1.7.1"
#endif
#ifndef Payload
  #define Payload "..\dist\payload"
#endif
[Setup]
AppId={{4D53B28E-C97D-409C-85A9-F1A1F622369F}
AppName=Panel
AppVersion={#Version}
AppVerName=Panel {#Version}
AppPublisher=skidname
AppPublisherURL=https://github.com/skidname/panel-vpn
AppSupportURL=https://github.com/skidname/panel-vpn/issues
AppUpdatesURL=https://github.com/skidname/panel-vpn/releases
AppMutex=Local\LocalPanelSingle_3bc19c20
SetupMutex=Local\PanelVpnSetup_4D53B28E
DefaultDirName={code:ProgramFolder}
UsePreviousAppDir=yes
DisableDirPage=no
DisableProgramGroupPage=yes
AllowNoIcons=yes
DefaultGroupName=Panel
PrivilegesRequired=lowest
SetupArchitecture=x64
ArchitecturesAllowed=x64compatible
MinVersion=10.0.17763
OutputDir=..\dist
OutputBaseFilename=Panel-{#Version}-setup-x64
VersionInfoVersion={#Version}.0
VersionInfoProductName=Panel
VersionInfoDescription=Установка Panel для Windows x64
VersionInfoCompany=skidname
SetupIconFile=..\panel.ico
UninstallDisplayIcon={app}\Panel.exe
UninstallDisplayName=Panel
WizardStyle=modern dark hidebevels includetitlebar
WizardSizePercent=115
WizardImageFile=map.png
WizardSmallImageFile=header.png
LicenseFile=TERMS.txt
Compression=lzma2/fast
SolidCompression=yes
DiskSpanning=no
AllowRootDirectory=no
AllowUNCPath=no
CloseApplications=no
RestartApplications=no
DisableReadyPage=no
DisableWelcomePage=yes
ShowLanguageDialog=no

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Messages]
WizardLicense=Условия использования
LicenseLabel=Ознакомьтесь с условиями перед установкой.
LicenseAccepted=Я принимаю условия использования
LicenseNotAccepted=Я не принимаю условия
WizardSelectDir=Папка программы
SelectDirDesc=Куда установить приложение?
SelectDirLabel3=В эту папку будут установлены Panel и компоненты для подключения.
SelectDirBrowseLabel=Оставьте предложенный путь или нажмите «Обзор», чтобы выбрать другую папку.
FinishedHeadingLabel=Panel установлен
FinishedLabelNoIcons=Приложение готово к запуску.
FinishedLabel=Откройте приложение и добавьте свою подписку. Для подключения через TUN требуется запуск от имени администратора.

[Tasks]
Name: "desktopicon"; Description: "Создать ярлык на рабочем столе"; Flags: unchecked

[Files]
Source: "{#Payload}\Panel.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Payload}\zapret\*"; DestDir: "{app}\zapret"; Flags: ignoreversion recursesubdirs
Source: "{#Payload}\xray.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Payload}\sing-box.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Payload}\libcronet.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Payload}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Payload}\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "TERMS.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "storage.template"; DestDir: "{app}"; DestName: "Panel.storage"; Flags: ignoreversion; AfterInstall: WriteLocation

[Icons]
Name: "{userprograms}\Panel"; Filename: "{app}\Panel.exe"; WorkingDir: "{app}"; IconFilename: "{app}\Panel.exe"; Check: (not WizardNoIcons) and CanCreateLink('{userprograms}')
Name: "{userdesktop}\Panel"; Filename: "{app}\Panel.exe"; WorkingDir: "{app}"; Tasks: desktopicon; Check: CanCreateLink('{userdesktop}')

[Run]
Filename: "{app}\Panel.exe"; Description: "Запустить Panel"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent

[Code]
var
  Storage: TInputDirWizardPage;
  Suggested: String;

function ReserveProbe(Folder, Prefix: String; Unique: Cardinal; FileName: String): Cardinal;
  external 'GetTempFileNameW@kernel32.dll stdcall';

function DriveKind(Root: String): Cardinal;
  external 'GetDriveTypeW@kernel32.dll stdcall';

function IsPanelLink(Path: String): Boolean;
var
  Shell, Link: Variant;
  Target: String;
begin
  Result := False;
  if not FileExists(Path) then Exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    Link := Shell.CreateShortcut(Path);
    Target := Link.TargetPath;
    Result := CompareText(Target, ExpandConstant('{app}\Panel.exe')) = 0;
  except
    Log('Could not read shortcut: ' + Path);
  end;
end;

function CanCreateLink(Folder: String): Boolean;
var
  Path: String;
begin
  Path := ExpandConstant(Folder + '\Panel.lnk');
  Result := (not FileExists(Path)) or IsPanelLink(Path);
end;

procedure RemovePreviousLink(Folder: String);
var
  Path: String;
begin
  Path := Folder + '\Подключение VPN.lnk';
  if IsPanelLink(Path) and IsPanelLink(Folder + '\Panel.lnk') then
    DeleteFile(Path);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then begin
    RemovePreviousLink(ExpandConstant('{userprograms}'));
    RemovePreviousLink(ExpandConstant('{userdesktop}'));
  end;
end;

function ProgramFolder(Param: String): String;
begin
  if (DriveKind('D:\') = 3) and FileExists('D:\LocalPanel\app\Panel.exe') then
    Result := 'D:\LocalPanel\app'
  else if DriveKind('D:\') = 3 then
    Result := 'D:\Panel'
  else
    Result := ExpandConstant('{localappdata}\Programs\Panel');
end;

function DefaultStorage: String;
var
  Previous, Existing: String;
begin
  Result := ExpandConstant('{param:DATADIR|}');
  if Result <> '' then Exit;
  Previous := GetPreviousData('ProfilePath', '');
  if Previous <> '' then begin
    Result := Previous;
    Exit;
  end;
  Existing := ExpandConstant('{localappdata}\LocalPanel');
  if FileExists(Existing + '\profiles.dat') or FileExists(Existing + '\preferences.dat') or
     FileExists(Existing + '\proxy-backup.dat') then
    Result := Existing
  else
    Result := AddBackslash(WizardDirValue) + 'PanelData';
end;

procedure InitializeWizard;
begin
  Storage := CreateInputDirPage(wpSelectDir, 'Профили и настройки',
    'Где хранить личные данные?',
    'Выберите папку для зашифрованных профилей и настроек. Чтобы сохранить доступ к прежним серверам, оставьте папку с вашими данными. При выборе новой папки старые файлы не переносятся.' + #13#10#13#10 +
    'После удаления приложения личные данные останутся в выбранной папке.',
    False, 'PanelData');
  Storage.Add('Папка данных');
  Suggested := DefaultStorage;
  Storage.Values[0] := Suggested;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if (CurPageID = Storage.ID) and (Storage.Values[0] = Suggested) then begin
    Suggested := DefaultStorage;
    Storage.Values[0] := Suggested;
  end;
end;

function DataPath: String;
begin
  Result := RemoveBackslashUnlessRoot(Trim(Storage.Values[0]));
  if (Result = '') or (WizardSilent and (Result = Suggested)) then Result := DefaultStorage;
end;

function ValidateStorage(Path: String): String;
begin
  Result := '';
  if (Length(Path) < 4) or (Length(Path) > 225) or (Copy(Path, 2, 2) <> ':\') or
     (Pos('\..\', AddBackslash(Path)) > 0) or (Pos('/', Path) > 0) or
     (DriveKind(Copy(Path, 1, 3)) <> 3) then
    Result := 'Укажите папку на локальном диске. Сетевые папки и корень диска не поддерживаются.'
  else if FileExists(Path) then
    Result := 'Это путь к файлу. Выберите папку.';
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Error: String;
begin
  Result := True;
  if CurPageID = Storage.ID then begin
    Error := ValidateStorage(DataPath);
    if Error <> '' then begin
      MsgBox(Error, mbError, MB_OK);
      Result := False;
    end;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Folder, Probe: String;
begin
  Folder := DataPath;
  Result := ValidateStorage(Folder);
  if Result <> '' then Exit;
  if not ForceDirectories(Folder) then begin
    Result := 'Не удалось создать папку данных. Выберите другую папку.';
    Exit;
  end;
  SetLength(Probe, 261);
  if ReserveProbe(Folder, 'pnl', 0, Probe) = 0 then
    Result := 'Нет прав на запись в папку данных. Выберите другую папку.'
  else begin
    SetLength(Probe, Pos(#0, Probe) - 1);
    DeleteFile(Probe);
  end;
end;

function UpdateReadyMemo(Space, NewLine, UserInfo, DirectoryInfo, TypeInfo, Components,
                         GroupInfo, TasksInfo: String): String;
begin
  Result := 'Папка программы' + NewLine + Space + WizardDirValue + NewLine + NewLine +
    'Папка данных' + NewLine + Space + DataPath;
  if TasksInfo <> '' then Result := Result + NewLine + NewLine + TasksInfo;
end;

procedure WriteLocation;
begin
  if not SaveStringToFile(ExpandConstant('{app}\Panel.storage'), Utf8Encode(DataPath), False) then
    RaiseException('Не удалось сохранить путь к данным.');
end;

procedure RegisterPreviousData(PreviousDataKey: Integer);
begin
  SetPreviousData(PreviousDataKey, 'ProfilePath', DataPath);
end;
