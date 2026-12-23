; Installateur Windows : iscc /DVersion=x.y.z installer\rustique.iss
; Installation par utilisateur, sans droits administrateur : Rustique doit
; pouvoir remplacer son propre exécutable pour se mettre à jour.
#ifndef Version
  #error Version manquante : iscc /DVersion=x.y.z
#endif

[Setup]
AppId={{6E0B7C52-3A0F-4B7E-9C64-5B1D2F8A9E31}
AppName=Rustique
AppVersion={#Version}
AppVerName=Rustique
AppPublisher=mathisadv-cpu
AppPublisherURL=https://github.com/mathisadv-cpu/rustique
VersionInfoVersion={#Version}
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\Rustique
DisableProgramGroupPage=yes
DisableDirPage=auto
MinVersion=10.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\assets\rustique.ico
UninstallDisplayIcon={app}\rustique.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir=..\target\installer
OutputBaseFilename=rustique-setup

[Languages]
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
fr.NeedWebView2=Rustique a besoin de Microsoft WebView2, absent de ce PC. Ouvrir la page de téléchargement de Microsoft ?
en.NeedWebView2=Rustique needs Microsoft WebView2, which is missing from this PC. Open Microsoft's download page?
fr.DeleteData=Supprimer aussi vos favoris, votre historique et vos données de navigation ?
en.DeleteData=Also delete your favorites, history and browsing data?

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"

[Files]
Source: "..\target\release\rustique.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Rustique"; Filename: "{app}\rustique.exe"
Name: "{userdesktop}\Rustique"; Filename: "{app}\rustique.exe"; Tasks: desktopicon

; Clés créées par « Choisir Rustique… » dans les paramètres, retirées à la désinstallation.
[Registry]
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Rustique"; Flags: dontcreatekey uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\RustiqueURL"; Flags: dontcreatekey uninsdeletekey
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: none; ValueName: "Rustique"; Flags: dontcreatekey uninsdeletevalue

[Run]
Filename: "{app}\rustique.exe"; Description: "{cm:LaunchProgram,Rustique}"; Flags: nowait postinstall skipifsilent

[Code]
const
  Client = 'Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

function HasWebView2: Boolean;
var
  V: String;
begin
  Result :=
    (RegQueryStringValue(HKLM32, 'SOFTWARE\' + Client, 'pv', V) or
     RegQueryStringValue(HKCU, 'Software\' + Client, 'pv', V)) and (V <> '') and (V <> '0.0.0.0');
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Code: Integer;
begin
  if (CurStep = ssPostInstall) and not HasWebView2 then
    if SuppressibleMsgBox(CustomMessage('NeedWebView2'), mbConfirmation, MB_YESNO, IDNO) = IDYES then
      ShellExec('open', 'https://developer.microsoft.com/microsoft-edge/webview2/', '', '', SW_SHOW, ewNoWait, Code);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    if SuppressibleMsgBox(CustomMessage('DeleteData'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
      DelTree(ExpandConstant('{localappdata}\Rustique'), True, True, True);
end;
