; 阿梓系列安裝檔的繁體中文（台灣）文字。只蓋過安裝和解除安裝時看得到的句子，
; 沒列在這裡的（例如密碼頁、元件頁）照 Inno 內建的英文。用法：
;   MessagesFile: "compiler:Default.isl,lang\zh-TW.isl"

[LangOptions]
LanguageName=繁體中文
LanguageID=$0404
LanguageCodePage=950
DialogFontName=Microsoft JhengHei UI
WelcomeFontName=Microsoft JhengHei UI

[Messages]
SetupAppTitle=安裝
SetupWindowTitle=安裝 %1
UninstallAppTitle=解除安裝
UninstallAppFullTitle=解除安裝 %1

InformationTitle=說明
ConfirmTitle=確認
ErrorTitle=錯誤

SetupLdrStartupMessage=要安裝 %1 嗎？
LdrCannotCreateTemp=無法建立暫存檔，安裝已停止
LdrCannotExecTemp=無法執行暫存資料夾裡的檔案，安裝已停止

LastErrorMessage=%1。%n%n錯誤 %2：%3
SetupFileMissing=安裝資料夾裡少了 %1。請重新下載安裝檔。
SetupFileCorrupt=安裝檔損壞了。請重新下載。
SetupFileCorruptOrWrongVer=安裝檔損壞了，或跟這個版本的安裝程式不相容。請重新下載。
InvalidParameter=命令列有無效的參數：%n%n%1
SetupAlreadyRunning=安裝程式已經在執行了。
WindowsVersionNotSupported=這個程式不支援你電腦上的 Windows 版本。
OnlyOnTheseArchitectures=這個程式只能裝在下列處理器架構的 Windows：%n%n%1
WinVersionTooLowError=這個程式需要 %1 %2 或更新的版本。
WinVersionTooHighError=這個程式不能裝在 %1 %2 或更新的版本。
SetupAppRunningError=%1 還開著。%n%n請先把它全部關掉，再按「確定」繼續；按「取消」結束安裝。
UninstallAppRunningError=%1 還開著。%n%n請先把它全部關掉，再按「確定」繼續；按「取消」結束解除安裝。

ErrorCreatingDir=無法建立資料夾「%1」
ErrorTooManyFilesInDir=資料夾「%1」裡的檔案太多，無法再建立檔案

ExitSetupTitle=結束安裝
ExitSetupMessage=還沒裝好。現在結束的話，程式不會裝上。%n%n之後可以再執行一次安裝檔。%n%n要結束安裝嗎？
AboutSetupMenuItem=關於安裝程式(&A)…
AboutSetupTitle=關於安裝程式
AboutSetupMessage=%1 版本 %2%n%3%n%n%1 網站：%n%4

ButtonBack=< 上一步(&B)
ButtonNext=下一步(&N) >
ButtonInstall=安裝(&I)
ButtonOK=確定
ButtonCancel=取消
ButtonYes=是(&Y)
ButtonYesToAll=全部都是(&A)
ButtonNo=否(&N)
ButtonNoToAll=全部都否(&O)
ButtonFinish=完成(&F)
ButtonBrowse=瀏覽(&B)…
ButtonWizardBrowse=瀏覽(&R)…
ButtonNewFolder=新增資料夾(&M)

SelectLanguageTitle=選擇安裝語言
SelectLanguageLabel=選擇安裝時要用的語言。

ClickNext=按「下一步」繼續，或按「取消」結束安裝。
BrowseDialogTitle=選擇資料夾
BrowseDialogLabel=在下面的清單選一個資料夾，再按「確定」。
NewFolderName=新資料夾

WelcomeLabel1=歡迎安裝 [name]
WelcomeLabel2=接下來會把 [name/ver] 裝到你的電腦。%n%n建議先關掉其他程式再繼續。

WizardSelectDir=選擇安裝位置
SelectDirDesc=要把 [name] 裝在哪裡？
SelectDirLabel3=安裝程式會把 [name] 裝到下面的資料夾。
SelectDirBrowseLabel=按「下一步」繼續。想換資料夾就按「瀏覽」。
DiskSpaceGBLabel=至少需要 [gb] GB 的可用空間。
DiskSpaceMBLabel=至少需要 [mb] MB 的可用空間。
CannotInstallToNetworkDrive=不能裝在網路磁碟機。
CannotInstallToUNCPath=不能裝在網路路徑（UNC）。
InvalidPath=請輸入含磁碟機代號的完整路徑，例如：%n%nC:\APP
InvalidDrive=選的磁碟機不存在或無法使用，請換一個。
DiskSpaceWarningTitle=磁碟空間不夠
DiskSpaceWarning=安裝需要至少 %1 KB 的可用空間，但選的磁碟機只剩 %2 KB。%n%n還是要繼續嗎？
DirNameTooLong=資料夾名稱或路徑太長。
InvalidDirName=資料夾名稱無效。
BadDirName32=資料夾名稱不能有下列字元：%n%n%1
DirExistsTitle=資料夾已經存在
DirExists=資料夾：%n%n%1%n%n已經存在。還是要裝在這個資料夾嗎？
DirDoesntExistTitle=資料夾不存在
DirDoesntExist=資料夾：%n%n%1%n%n不存在。要建立這個資料夾嗎？

WizardSelectTasks=選擇其他項目
SelectTasksDesc=還要做哪些事？
SelectTasksLabel2=勾選安裝 [name] 時還要做的事，再按「下一步」。

WizardReady=準備安裝
ReadyLabel1=準備好把 [name] 裝到你的電腦了。
ReadyLabel2a=按「安裝」開始；想檢查或修改設定就按「上一步」。
ReadyLabel2b=按「安裝」開始。
ReadyMemoDir=安裝位置：
ReadyMemoGroup=開始功能表資料夾：
ReadyMemoTasks=其他項目：

WizardPreparing=準備中
PreparingDesc=正在準備把 [name] 裝到你的電腦。
PreviousInstallNotCompleted=上一個程式的安裝或解除安裝還沒做完，要重新開機才能完成。%n%n重新開機後，再執行一次安裝檔來安裝 [name]。
CannotContinue=無法繼續安裝。請按「取消」結束。
ApplicationsFound=下列程式正在使用要更新的檔案。建議讓安裝程式自動把它們關掉。
ApplicationsFound2=下列程式正在使用要更新的檔案。建議讓安裝程式自動把它們關掉。裝好後，安裝程式會再把它們打開。
CloseApplications=自動關掉這些程式(&A)
DontCloseApplications=不要關掉(&D)
ErrorCloseApplications=安裝程式沒辦法自動關掉全部的程式。建議先手動關掉使用這些檔案的程式，再繼續。
PrepareToInstallNeedsRestart=要重新開機才能繼續。重新開機後，再執行一次安裝檔來安裝 [name]。%n%n要現在重新開機嗎？

WizardInstalling=安裝中
InstallingLabel=正在把 [name] 裝到你的電腦，請稍候。

FinishedHeadingLabel=[name] 裝好了
FinishedLabelNoIcons=[name] 已經裝到你的電腦。
FinishedLabel=[name] 已經裝到你的電腦。可以從開始功能表打開它。
ClickFinish=按「完成」結束安裝。
FinishedRestartLabel=要重新開機才能裝好 [name]。要現在重新開機嗎？
FinishedRestartMessage=要重新開機才能裝好 [name]。%n%n要現在重新開機嗎？
YesRadio=是，現在重新開機(&Y)
NoRadio=否，等一下自己重新開機(&N)
RunEntryExec=開啟 %1
RunEntryShellExec=檢視 %1

SetupAborted=沒有裝好。%n%n請排除問題後再執行一次安裝檔。
AbortRetryIgnoreSelectAction=選擇要怎麼做
AbortRetryIgnoreRetry=再試一次(&T)
AbortRetryIgnoreIgnore=略過這個錯誤，繼續(&I)
AbortRetryIgnoreCancel=取消安裝
RetryCancelSelectAction=選擇要怎麼做
RetryCancelRetry=再試一次(&T)
RetryCancelCancel=取消

StatusClosingApplications=正在關閉程式…
StatusCreateDirs=正在建立資料夾…
StatusExtractFiles=正在解開檔案…
StatusCreateIcons=正在建立捷徑…
StatusCreateRegistryEntries=正在寫入登錄…
StatusSavingUninstall=正在儲存解除安裝資訊…
StatusRunProgram=正在完成安裝…
StatusRestartingApplications=正在重新開啟程式…
StatusRollback=正在復原變更…

ErrorInternal2=內部錯誤：%1
ErrorFunctionFailedNoCode=%1 失敗
ErrorFunctionFailed=%1 失敗，代碼 %2
ErrorFunctionFailedWithMessage=%1 失敗，代碼 %2。%n%3
ErrorExecutingProgram=無法執行檔案：%n%1
ErrorRegOpenKey=無法開啟登錄機碼：%n%1\%2
ErrorRegCreateKey=無法建立登錄機碼：%n%1\%2
ErrorRegWriteKey=無法寫入登錄機碼：%n%1\%2

FileAbortRetryIgnoreSkipNotRecommended=略過這個檔案（不建議）(&S)
FileAbortRetryIgnoreIgnoreNotRecommended=略過這個錯誤，繼續（不建議）(&I)
SourceIsCorrupted=來源檔案損壞了
SourceDoesntExist=來源檔案「%1」不存在
ExistingFileReadOnly2=原本的檔案設成唯讀，無法取代。
ExistingFileReadOnlyRetry=取消唯讀再試一次(&R)
ExistingFileReadOnlyKeepExisting=保留原本的檔案(&K)
ErrorReadingExistingDest=讀取原本的檔案時發生錯誤：
FileExistsSelectAction=選擇要怎麼做
FileExists2=檔案已經存在。
FileExistsOverwriteExisting=覆蓋原本的檔案(&O)
FileExistsKeepExisting=保留原本的檔案(&K)
FileExistsOverwriteOrKeepAll=之後的衝突都這樣處理(&D)
ExistingFileNewerSelectAction=選擇要怎麼做
ExistingFileNewer2=原本的檔案比要裝的還新。
ExistingFileNewerOverwriteExisting=覆蓋原本的檔案(&O)
ExistingFileNewerKeepExisting=保留原本的檔案（建議）(&K)
ExistingFileNewerOverwriteOrKeepAll=之後的衝突都這樣處理(&D)
ErrorChangingAttr=變更原本檔案的屬性時發生錯誤：
ErrorCreatingTemp=在安裝資料夾建立檔案時發生錯誤：
ErrorReadingSource=讀取來源檔案時發生錯誤：
ErrorCopying=複製檔案時發生錯誤：
ErrorReplacingExistingFile=取代原本的檔案時發生錯誤：
ErrorRestartReplace=重新開機後取代檔案失敗：
ErrorRenamingTemp=在安裝資料夾重新命名檔案時發生錯誤：

UninstallDisplayNameMark=%1（%2）
UninstallDisplayNameMarks=%1（%2，%3）
UninstallDisplayNameMark32Bit=32 位元
UninstallDisplayNameMark64Bit=64 位元
UninstallDisplayNameMarkAllUsers=所有使用者
UninstallDisplayNameMarkCurrentUser=目前使用者

ErrorRestartingComputer=安裝程式沒辦法重新開機，請自己重新開機。

UninstallNotFound=檔案「%1」不存在，無法解除安裝。
UninstallOpenError=無法開啟檔案「%1」，無法解除安裝
UninstallUnsupportedVer=這個版本的解除安裝程式看不懂解除安裝紀錄「%1」，無法解除安裝
UninstallUnknownEntry=解除安裝紀錄裡有看不懂的項目（%1）
ConfirmUninstall=確定要把 %1 從電腦移除嗎？%n%n你的設定和檔案都會留著。
UninstallOnlyOnWin64=這份安裝只能在 64 位元 Windows 解除安裝。
UninstallStatusLabel=正在把 %1 從電腦移除，請稍候。
UninstalledAll=%1 已經從電腦移除。
UninstalledMost=%1 解除安裝完成。%n%n有些項目沒辦法移除，可以自己刪掉。
UninstalledAndNeedsRestart=要重新開機才能把 %1 移除乾淨。%n%n要現在重新開機嗎？
UninstallDataCorrupted=檔案「%1」損壞了，無法解除安裝

WizardUninstalling=解除安裝進度
StatusUninstalling=正在解除安裝 %1…

ShutdownBlockReasonInstallingApp=正在安裝 %1。
ShutdownBlockReasonUninstallingApp=正在解除安裝 %1。

[CustomMessages]
NameAndVersion=%1 版本 %2
AdditionalIcons=其他捷徑：
CreateDesktopIcon=在桌面建立捷徑(&D)
UninstallProgram=解除安裝 %1
LaunchProgram=開啟 %1
