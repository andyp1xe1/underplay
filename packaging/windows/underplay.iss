; Built by build.ps1, which passes Version, Stage (the installed files) and Output.

#define Name "Underplay"
#define Program "underplay.exe"
#define Netsh "{sys}\netsh.exe"

[Setup]
; Identifies the application to later versions and must never change.
AppId={{A4E0F2B7-6E0C-4D53-9B1F-3C5B7D2C8E61}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name}
VersionInfoVersion={#Version}
DefaultDirName={autopf}\{#Name}
PrivilegesRequired=admin
; The drivers exist only for x64. Virtual screens need Windows 10 2004.
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.19041
DisableDirPage=yes
DisableProgramGroupPage=yes
; `Close` below also reaches the application in the sessions of other users.
CloseApplications=no
WizardStyle=modern dynamic
WizardImageFile=side-light.png
WizardImageFileDynamicDark=side-dark.png
WizardSmallImageFile=corner.png
WizardSmallImageFileDynamicDark=corner.png
SetupIconFile=..\..\apps\desktop\icon\underplay.ico
UninstallDisplayIcon={app}\{#Program}
UninstallDisplayName={#Name}
Compression=lzma2/ultra64
SolidCompression=yes
OutputDir={#Output}
; The application downloads its updates by this name.
OutputBaseFilename={#Name}-setup

[Messages]
SetupWindowTitle=%1
WizardReady=Install {#Name}
ReadyLabel1=Shows this computer on a TV.
ReadyLabel2b=This also installs a screen and a speaker driver.
WizardInstalling=Installing
InstallingLabel=This takes a few seconds.
FinishedHeadingLabel={#Name} is installed
FinishedLabel=You can also find it in the Start menu.
FinishedLabelNoIcons=You can also find it in the Start menu.
ClickFinish=
ConfirmUninstall=Remove %1 from this computer?
UninstalledAll=%1 is removed.

[InstallDelete]
Type: files; Name: "{app}\*.dll"
Type: filesandordirs; Name: "{app}\qml"
Type: filesandordirs; Name: "{app}\platforms"
Type: filesandordirs; Name: "{app}\drivers"

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\{#Program}"

[Run]
Filename: "{app}\{#Program}"; Parameters: "--install-drivers"; StatusMsg: "Installing the drivers..."
Filename: "{#Netsh}"; Parameters: "advfirewall firewall delete rule name=""{#Name}"""; Flags: runhidden; StatusMsg: "Allowing {#Name} in the network..."
Filename: "{#Netsh}"; Parameters: "advfirewall firewall add rule name=""{#Name}"" dir=in action=allow program=""{app}\{#Program}"" profile=any remoteip=localsubnet"; Flags: runhidden
Filename: "{app}\{#Program}"; Description: "Open {#Name}"; Flags: nowait postinstall skipifsilent runasoriginaluser
Filename: "{app}\{#Program}"; Check: IsUpdate; Flags: nowait runasoriginaluser

[UninstallRun]
Filename: "{#Netsh}"; Parameters: "advfirewall firewall delete rule name=""{#Name}"""; Flags: runhidden; RunOnceId: "Firewall"

[Code]
var
  RemovesDrivers: Boolean;

procedure Close;
var
  Code: Integer;
begin
  if Exec(ExpandConstant('{sys}\taskkill.exe'), '/f /im {#Program}', '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0) then
    Sleep(500);
end;

function IsUpdate: Boolean;
begin
  Result := Pos('/UPDATE', Uppercase(GetCmdTail)) > 0;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Close;
  Result := '';
end;

function InitializeUninstall: Boolean;
begin
  RemovesDrivers := Pos('/REMOVEDRIVERS', Uppercase(GetCmdTail)) > 0;
  Result := True;
end;

procedure InitializeUninstallProgressForm;
var
  Form: TSetupForm;
  Box: TNewCheckBox;
  Note: TNewStaticText;
  Button: TNewButton;
begin
  if UninstallSilent then
    Exit;
  Form := CreateCustomForm(ScaleX(330), ScaleY(118), True, True);
  try
    Form.Caption := '{#Name}';
    Box := TNewCheckBox.Create(Form);
    Box.Parent := Form;
    Box.SetBounds(ScaleX(16), ScaleY(16), ScaleX(298), ScaleY(20));
    Box.Caption := 'Also remove the drivers';
    Note := TNewStaticText.Create(Form);
    Note.Parent := Form;
    Note.Left := ScaleX(34);
    Note.Top := ScaleY(40);
    Note.Caption := 'Other apps, like Apollo, may use them.';
    Button := TNewButton.Create(Form);
    Button.Parent := Form;
    Button.SetBounds(ScaleX(224), ScaleY(78), ScaleX(90), ScaleY(26));
    Button.Caption := 'Remove';
    Button.ModalResult := mrOk;
    Button.Default := True;
    Form.ActiveControl := Button;
    Form.FlipAndCenterIfNeeded(False, nil, False);
    if Form.ShowModal <> mrOk then
      Abort;
    RemovesDrivers := Box.Checked;
  finally
    Form.Free;
  end;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Code: Integer;
begin
  if Step <> usUninstall then
    Exit;
  Close;
  if RemovesDrivers then
    Exec(ExpandConstant('{app}\{#Program}'), '--remove-drivers', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;
