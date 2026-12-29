#define Version "7.1.1"
#define Reactor "..\..\crates\jarvis-ui\assets\jarvis-reactor.png"
[Setup]
AppId={{CD164073-0C55-4CA5-A262-A4256FBC67A9}
AppName=Jarvis
AppVersion={#Version}
AppPublisher=pavel807
AppPublisherURL=https://github.com/pavel807/Jarvis
VersionInfoVersion={#Version}.0
DefaultDirName={localappdata}\Programs\Jarvis
DefaultGroupName=Jarvis
DisableProgramGroupPage=yes
DisableWelcomePage=no
DisableDirPage=no
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\..\crates\jarvis-ui\assets\app\Jarvis.ico
UninstallDisplayIcon={app}\Jarvis.exe
WizardStyle=modern dark hidebevels
WizardSizePercent=132,120
WizardSmallImageFile={#Reactor}
WizardImageFile={#Reactor}
WizardImageBackColor=#101820
OutputDir=..\..\release-files
OutputBaseFilename=Jarvis-Windows-x64-Setup
Compression=lzma2
SolidCompression=yes
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
english.Intro=Start with text or add voice in Jarvis Voice after setup. You choose when to grant screen access in Dive.
russian.Intro=Начните с текста или подключите голос в Jarvis Voice после установки. Доступ к экрану включается отдельно в Dive.
english.Shortcuts=Create shortcuts
russian.Shortcuts=Создать ярлыки
english.Menu=In the Start menu
russian.Menu=В меню «Пуск»
english.Desktop=On the desktop
russian.Desktop=На рабочем столе
english.Location=Folder…
russian.Location=Папка…
english.Update=Update Jarvis
russian.Update=Обновить Jarvis
english.Keep=Your settings, commands and voice models will be kept.
russian.Keep=Настройки, команды и голосовые модели сохранятся.
english.Ready=Jarvis is ready
russian.Ready=Jarvis готов к работе
english.First=Try typing “What time is it?” or set up your microphone in Jarvis Voice.
russian.First=Напишите «Который час?» или настройте микрофон в разделе Jarvis Voice.

[Files]
Source: "..\..\dist\Jarvis\*.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\Jarvis\*.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\Jarvis\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\Jarvis\commands.toml"; DestDir: "{app}"; Flags: onlyifdoesntexist uninsneveruninstall

[Icons]
Name: "{autoprograms}\Jarvis"; Filename: "{app}\Jarvis.exe"; WorkingDir: "{app}"; Check: WantMenu
Name: "{autodesktop}\Jarvis"; Filename: "{app}\Jarvis.exe"; WorkingDir: "{app}"; Check: WantDesktop

[Run]
Filename: "{app}\Jarvis.exe"; WorkingDir: "{app}"; Description: "{cm:LaunchProgram,Jarvis}"; Flags: nowait postinstall skipifsilent

[Code]
var
  MenuBox, DesktopBox: TNewCheckBox;
  Status: TNewStaticText;

function WantMenu: Boolean;
begin
  Result := MenuBox.Checked;
end;

function WantDesktop: Boolean;
begin
  Result := DesktopBox.Checked;
end;

procedure RegisterPreviousData(PreviousDataKey: Integer);
begin
  SetPreviousData(PreviousDataKey, 'Menu', IntToStr(Ord(WantMenu)));
  SetPreviousData(PreviousDataKey, 'Desktop', IntToStr(Ord(WantDesktop)));
end;

function Shortcut(const Key, Initial: String; Y: Integer): TNewCheckBox;
begin
  Result := TNewCheckBox.Create(WizardForm);
  Result.Parent := WizardForm.WelcomePage;
  Result.Caption := CustomMessage(Key);
  Result.Checked := GetPreviousData(Key, Initial) = '1';
  Result.SetBounds(WizardForm.WelcomeLabel1.Left, Y, WizardForm.WelcomeLabel1.Width, ScaleY(22));
end;

procedure InitializeWizard;
var
  Heading: TNewStaticText;
  Size, X, Y, W: Integer;
begin
  WizardForm.Caption := 'Jarvis  {#Version}';
  Size := WizardForm.WelcomePage.Width div 3;
  X := Size + ScaleX(46);
  W := WizardForm.WelcomePage.Width - X - ScaleX(24);
  Y := (WizardForm.WelcomePage.Height - ScaleY(250)) div 2;
  WizardForm.WizardBitmapImage.SetBounds(ScaleX(22), (WizardForm.WelcomePage.Height - Size) div 2, Size, Size);
  WizardForm.WizardBitmapImage.BackColor := clNone;
  WizardForm.WizardBitmapImage2.SetBounds(WizardForm.WizardBitmapImage.Left, WizardForm.WizardBitmapImage.Top, Size, Size);
  WizardForm.WizardBitmapImage2.BackColor := clNone;
  with WizardForm.WelcomeLabel1 do begin
    AutoSize := False;
    Font.Name := 'Segoe UI';
    Font.Size := 25;
    Caption := 'Jarvis';
    SetBounds(X, Y, W, ScaleY(50));
  end;
  with WizardForm.WelcomeLabel2 do begin
    AutoSize := False;
    WordWrap := True;
    Caption := CustomMessage('Intro');
    SetBounds(X, Y + ScaleY(54), W, ScaleY(88));
  end;
  Heading := TNewStaticText.Create(WizardForm);
  Heading.Parent := WizardForm.WelcomePage;
  Heading.Font.Style := [fsBold];
  Heading.Font.Color := $00F4DA86;
  Heading.Caption := CustomMessage('Shortcuts');
  Heading.Left := X;
  Heading.Top := Y + ScaleY(150);
  MenuBox := Shortcut('Menu', '1', Y + ScaleY(177));
  DesktopBox := Shortcut('Desktop', '0', Y + ScaleY(204));
  Status := TNewStaticText.Create(WizardForm);
  Status.Parent := WizardForm.InstallingPage;
  Status.Font.Size := 21;
  Status.Font.Color := $00F4DA86;
  Status.Left := WizardForm.ProgressGauge.Left;
  Status.Top := WizardForm.ProgressGauge.Top + WizardForm.ProgressGauge.Height + ScaleY(14);
  Status.Caption := '0 %';
end;

procedure CurInstallProgressChanged(CurProgress, MaxProgress: Integer);
begin
  if MaxProgress > 0 then
    Status.Caption := IntToStr(Round(100.0 * CurProgress / MaxProgress)) + ' %';
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpWelcome then
    WizardForm.NextButton.Caption := CustomMessage('Location');
  if CurPageID = wpSelectDir then begin
    if FileExists(AddBackslash(WizardDirValue) + 'Jarvis.exe') then begin
      WizardForm.PageNameLabel.Caption := CustomMessage('Update');
      WizardForm.PageDescriptionLabel.Caption := CustomMessage('Keep');
    end;
  end;
  if CurPageID = wpFinished then begin
    WizardForm.FinishedHeadingLabel.Caption := CustomMessage('Ready');
    WizardForm.FinishedLabel.Caption := CustomMessage('First');
  end;
end;
