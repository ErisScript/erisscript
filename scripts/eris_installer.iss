; ErisScript Windows Installer (Inno Setup 6)
; Installs to %LOCALAPPDATA%\ErisScript (no admin rights required),
; adds bin\ to User PATH, and sets User ERIS_RUNTIME.

#ifndef MyAppVersion
  #define MyAppVersion "1.2.0"
#endif
#ifndef SourceDir
  #define SourceDir "erisscript-windows-x64"
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif

[Setup]
AppId={{8E3C6F5A-4B2D-4C19-9E7A-2D5B8F0A1C3E}
AppName=ErisScript
AppVersion={#MyAppVersion}
AppPublisher=ErisScript
DefaultDirName={localappdata}\ErisScript
DefaultGroupName=ErisScript
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir={#OutputDir}
OutputBaseFilename=erisscript-windows-x64-setup
Compression=lzma2/max
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesEnvironment=yes
WizardStyle=modern

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Registry]
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}\bin"; Check: NeedsAddPath('{app}\bin')
Root: HKCU; Subkey: "Environment"; ValueType: string; ValueName: "ERIS_RUNTIME"; ValueData: "{app}\lib\eris_rt_self.lib"

[Code]
function NeedsAddPath(Param: string): Boolean;
var
  OrigPath: string;
  Expanded: string;
begin
  Expanded := ExpandConstant(Param);
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
  begin
    Result := True;
    exit;
  end;
  Result := Pos(';' + UpperCase(Expanded) + ';', ';' + UpperCase(OrigPath) + ';') = 0;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  PathValue: string;
  TargetDir: string;
  P: Integer;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    TargetDir := ExpandConstant('{app}\bin');
    if RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', PathValue) then
    begin
      P := Pos(';' + TargetDir, PathValue);
      if P > 0 then
      begin
        Delete(PathValue, P, Length(TargetDir) + 1);
        RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', PathValue);
      end;
    end;
  end;
end;
