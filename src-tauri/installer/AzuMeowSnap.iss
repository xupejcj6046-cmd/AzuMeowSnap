; 阿梓喵截安裝檔（Inno Setup 6.7 以上）：只裝給目前的使用者，不用系統管理員。
; 編譯：ISCC /DAppVersion=1.7.3 /DNumericVersion=1.7.3.0 /DExe=<AzuMeowSnap.exe> /DOutputDir=<輸出資料夾> AzuMeowSnap.iss
; 安裝檔本身不登記任何東西：開機啟動和 Print Screen 由程式裡「設定 → 一般 → 進階」的「開機啟動並使用 Print Screen 鍵」自己做。
; 解除安裝時，刪檔前叫程式 --azu-uninstall 把那份登記還原（只在登記是這一份做的時候）。

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef NumericVersion
  #define NumericVersion "0.0.0.0"
#endif
#ifndef Exe
  #define Exe "..\..\..\build\azusnap\release\AzuMeowSnap.exe"
#endif
#ifndef OutputDir
  #define OutputDir "Output"
#endif

[Setup]
; 每一版都一樣，新版才會蓋過舊版
AppId={{1E363F2C-2306-4E77-9CAB-710DB86891EB}
AppName=阿梓喵截
AppVersion={#AppVersion}
AppVerName=阿梓喵截 {#AppVersion}
AppPublisher=阿梓系列
AppPublisherURL=https://github.com/xupejcj6046-cmd/AzuMeowSnap
AppSupportURL=https://github.com/xupejcj6046-cmd/AzuMeowSnap/issues
AppUpdatesURL=https://github.com/xupejcj6046-cmd/AzuMeowSnap/releases
VersionInfoVersion={#NumericVersion}
VersionInfoDescription=阿梓喵截 安裝檔
DefaultDirName={localappdata}\Programs\AzuMeowSnap
DisableDirPage=yes
; 一律裝在上面的位置（命令列的 /DIR 也不行，見 [Code]），免得蓋到別處的免安裝版
UsePreviousAppDir=no
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; 喵截只能開一份（tauri-plugin-single-instance 的 mutex）：開著的話請使用者先關掉
AppMutex=io.azutools.azumeowsnap-sim
CloseApplications=yes
RestartApplications=no
UninstallDisplayName=阿梓喵截
UninstallDisplayIcon={app}\AzuMeowSnap.exe
SetupIconFile=..\icons\icon.ico
WizardStyle=modern
ShowLanguageDialog=no
Compression=lzma2/max
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=AzuMeowSnap-Setup

[Languages]
; 照 Windows 的顯示語言選；繁中放在簡中前面；都不是就用英文
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "zhtw"; MessagesFile: "compiler:Default.isl,lang\zh-TW.isl"
Name: "zhcn"; MessagesFile: "compiler:Default.isl,lang\zh-CN.isl"

[CustomMessages]
en.FixedDir=AzuMeowSnap is always installed to:%n%n%1%n%nTo keep a copy somewhere else, use the portable AzuMeowSnap.exe instead.
zhtw.FixedDir=阿梓喵截固定裝在：%n%n%1%n%n想放在別的地方，請改用免安裝版 AzuMeowSnap.exe。
zhcn.FixedDir=阿梓喵截固定安装在：%n%n%1%n%n想放在别的地方，请改用免安装版 AzuMeowSnap.exe。
en.ResetFailed=AzuMeowSnap could not undo everything "Start at login and use the Print Screen key" changed. After uninstalling, check the Print Screen key setting in Windows Settings → Accessibility → Keyboard, and Settings → Apps → Startup.
zhtw.ResetFailed=沒能把「開機啟動並使用 Print Screen 鍵」改過的設定全部還原。解除安裝後，請到 Windows「設定 → 協助工具 → 鍵盤」檢查 Print Screen 鍵的設定，以及「設定 → 應用程式 → 啟動」。
zhcn.ResetFailed=没能把“开机启动并使用 Print Screen 键”改过的设置全部还原。卸载后，请到 Windows“设置 → 辅助功能 → 键盘”检查 Print Screen 键的设置，以及“设置 → 应用 → 启动”。

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Exe}"; DestDir: "{app}"; DestName: "AzuMeowSnap.exe"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\阿梓喵截"; Filename: "{app}\AzuMeowSnap.exe"
Name: "{userdesktop}\阿梓喵截"; Filename: "{app}\AzuMeowSnap.exe"; Tasks: desktopicon

[UninstallDelete]
Type: filesandordirs; Name: "{app}\.azu-update"

[Code]
// 只裝在固定的位置：命令列給了 /DIR 也不行
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Wanted: String;
begin
  Wanted := ExpandConstant('{localappdata}\Programs\AzuMeowSnap');
  if CompareText(RemoveBackslashUnlessRoot(ExpandConstant('{app}')), Wanted) <> 0 then
    Result := FmtMessage(CustomMessage('FixedDir'), [Wanted])
  else
    Result := '';
end;

// 一鍵更新沒做完的暫存（紀錄和舊版備份）：新版已經裝好，留著的話下次開啟會照舊紀錄
// 把舊版換回來。裝好才刪：安裝失敗或取消時，一鍵更新還能自己復原
procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    DelTree(ExpandConstant('{app}\.azu-update'), True, True, True);
end;

// 刪檔前叫程式還原「開機啟動並使用 Print Screen 鍵」：開機啟動指著這裡就拿掉；登記是這一份做的，
// Print Screen 和截圖快捷鍵也還原（各自只在還是喵截寫的值時）。別的一份（免安裝版）的登記不動。
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Exe: String;
  Code: Integer;
begin
  if CurUninstallStep <> usUninstall then
    Exit;
  Exe := ExpandConstant('{app}\AzuMeowSnap.exe');
  if not FileExists(Exe) then
    Exit;
  if not Exec(Exe, '--azu-uninstall', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
  begin
    Log('--azu-uninstall failed: ' + IntToStr(Code));
    if not UninstallSilent then
      MsgBox(CustomMessage('ResetFailed'), mbInformation, MB_OK);
  end;
end;

[Run]
Filename: "{app}\AzuMeowSnap.exe"; Description: "{cm:LaunchProgram,阿梓喵截}"; Flags: nowait postinstall skipifsilent
