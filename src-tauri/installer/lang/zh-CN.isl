; 阿梓系列安装程序的简体中文文字。只覆盖安装和卸载时看得到的句子，
; 没列在这里的（例如密码页、组件页）沿用 Inno 内置的英文。用法：
;   MessagesFile: "compiler:Default.isl,lang\zh-CN.isl"

[LangOptions]
LanguageName=简体中文
LanguageID=$0804
LanguageCodePage=936
DialogFontName=Microsoft YaHei UI
WelcomeFontName=Microsoft YaHei UI

[Messages]
SetupAppTitle=安装
SetupWindowTitle=安装 %1
UninstallAppTitle=卸载
UninstallAppFullTitle=卸载 %1

InformationTitle=信息
ConfirmTitle=确认
ErrorTitle=错误

SetupLdrStartupMessage=要安装 %1 吗？
LdrCannotCreateTemp=无法创建临时文件，安装已中止
LdrCannotExecTemp=无法运行临时文件夹里的文件，安装已中止

LastErrorMessage=%1。%n%n错误 %2：%3
SetupFileMissing=安装目录里缺少 %1。请重新下载安装程序。
SetupFileCorrupt=安装程序已损坏。请重新下载。
SetupFileCorruptOrWrongVer=安装程序已损坏，或与这个版本的安装程序不兼容。请重新下载。
InvalidParameter=命令行里有无效的参数：%n%n%1
SetupAlreadyRunning=安装程序已经在运行。
WindowsVersionNotSupported=这个程序不支持你电脑上的 Windows 版本。
OnlyOnTheseArchitectures=这个程序只能安装在以下处理器架构的 Windows 上：%n%n%1
WinVersionTooLowError=这个程序需要 %1 %2 或更高版本。
WinVersionTooHighError=这个程序不能安装在 %1 %2 或更高版本上。
SetupAppRunningError=%1 还在运行。%n%n请先全部关闭，再点“确定”继续；点“取消”退出安装。
UninstallAppRunningError=%1 还在运行。%n%n请先全部关闭，再点“确定”继续；点“取消”退出卸载。

ErrorCreatingDir=无法创建文件夹“%1”
ErrorTooManyFilesInDir=文件夹“%1”里的文件太多，无法再创建文件

ExitSetupTitle=退出安装
ExitSetupMessage=还没装好。现在退出的话，程序不会被安装。%n%n以后可以再运行一次安装程序。%n%n要退出安装吗？
AboutSetupMenuItem=关于安装程序(&A)…
AboutSetupTitle=关于安装程序
AboutSetupMessage=%1 版本 %2%n%3%n%n%1 网站：%n%4

ButtonBack=< 上一步(&B)
ButtonNext=下一步(&N) >
ButtonInstall=安装(&I)
ButtonOK=确定
ButtonCancel=取消
ButtonYes=是(&Y)
ButtonYesToAll=全部是(&A)
ButtonNo=否(&N)
ButtonNoToAll=全部否(&O)
ButtonFinish=完成(&F)
ButtonBrowse=浏览(&B)…
ButtonWizardBrowse=浏览(&R)…
ButtonNewFolder=新建文件夹(&M)

SelectLanguageTitle=选择安装语言
SelectLanguageLabel=选择安装时使用的语言。

ClickNext=点“下一步”继续，或点“取消”退出安装。
BrowseDialogTitle=选择文件夹
BrowseDialogLabel=在下面的列表里选一个文件夹，再点“确定”。
NewFolderName=新建文件夹

WelcomeLabel1=欢迎安装 [name]
WelcomeLabel2=接下来会把 [name/ver] 安装到你的电脑。%n%n建议先关闭其他程序再继续。

WizardSelectDir=选择安装位置
SelectDirDesc=要把 [name] 安装在哪里？
SelectDirLabel3=安装程序会把 [name] 安装到下面的文件夹。
SelectDirBrowseLabel=点“下一步”继续。想换文件夹就点“浏览”。
DiskSpaceGBLabel=至少需要 [gb] GB 的可用空间。
DiskSpaceMBLabel=至少需要 [mb] MB 的可用空间。
CannotInstallToNetworkDrive=不能安装到网络驱动器。
CannotInstallToUNCPath=不能安装到网络路径（UNC）。
InvalidPath=请输入带盘符的完整路径，例如：%n%nC:\APP
InvalidDrive=选择的驱动器不存在或无法访问，请换一个。
DiskSpaceWarningTitle=磁盘空间不足
DiskSpaceWarning=安装需要至少 %1 KB 的可用空间，但所选驱动器只剩 %2 KB。%n%n仍要继续吗？
DirNameTooLong=文件夹名称或路径太长。
InvalidDirName=文件夹名称无效。
BadDirName32=文件夹名称不能包含以下字符：%n%n%1
DirExistsTitle=文件夹已存在
DirExists=文件夹：%n%n%1%n%n已经存在。仍要安装到这个文件夹吗？
DirDoesntExistTitle=文件夹不存在
DirDoesntExist=文件夹：%n%n%1%n%n不存在。要创建这个文件夹吗？

WizardSelectTasks=选择附加任务
SelectTasksDesc=还要做哪些事？
SelectTasksLabel2=勾选安装 [name] 时要额外做的事，再点“下一步”。

WizardReady=准备安装
ReadyLabel1=已准备好把 [name] 安装到你的电脑。
ReadyLabel2a=点“安装”开始；想检查或修改设置就点“上一步”。
ReadyLabel2b=点“安装”开始。
ReadyMemoDir=安装位置：
ReadyMemoGroup=开始菜单文件夹：
ReadyMemoTasks=附加任务：

WizardPreparing=正在准备
PreparingDesc=正在准备把 [name] 安装到你的电脑。
PreviousInstallNotCompleted=上一个程序的安装或卸载还没完成，需要重启电脑才能完成。%n%n重启后，再运行一次安装程序来安装 [name]。
CannotContinue=无法继续安装。请点“取消”退出。
ApplicationsFound=以下程序正在使用需要更新的文件。建议让安装程序自动关闭它们。
ApplicationsFound2=以下程序正在使用需要更新的文件。建议让安装程序自动关闭它们。安装完成后，安装程序会重新打开它们。
CloseApplications=自动关闭这些程序(&A)
DontCloseApplications=不要关闭(&D)
ErrorCloseApplications=安装程序无法自动关闭所有程序。建议先手动关闭正在使用这些文件的程序，再继续。
PrepareToInstallNeedsRestart=需要重启电脑才能继续。重启后，再运行一次安装程序来安装 [name]。%n%n要现在重启吗？

WizardInstalling=正在安装
InstallingLabel=正在把 [name] 安装到你的电脑，请稍候。

FinishedHeadingLabel=[name] 安装完成
FinishedLabelNoIcons=[name] 已经安装到你的电脑。
FinishedLabel=[name] 已经安装到你的电脑。可以从开始菜单打开它。
ClickFinish=点“完成”退出安装。
FinishedRestartLabel=需要重启电脑才能完成 [name] 的安装。要现在重启吗？
FinishedRestartMessage=需要重启电脑才能完成 [name] 的安装。%n%n要现在重启吗？
YesRadio=是，现在重启(&Y)
NoRadio=否，稍后自己重启(&N)
RunEntryExec=打开 %1
RunEntryShellExec=查看 %1

SetupAborted=没有安装完成。%n%n请解决问题后再运行一次安装程序。
AbortRetryIgnoreSelectAction=选择操作
AbortRetryIgnoreRetry=重试(&T)
AbortRetryIgnoreIgnore=忽略这个错误并继续(&I)
AbortRetryIgnoreCancel=取消安装
RetryCancelSelectAction=选择操作
RetryCancelRetry=重试(&T)
RetryCancelCancel=取消

StatusClosingApplications=正在关闭程序…
StatusCreateDirs=正在创建文件夹…
StatusExtractFiles=正在解压文件…
StatusCreateIcons=正在创建快捷方式…
StatusCreateRegistryEntries=正在写入注册表…
StatusSavingUninstall=正在保存卸载信息…
StatusRunProgram=正在完成安装…
StatusRestartingApplications=正在重新打开程序…
StatusRollback=正在撤销更改…

ErrorInternal2=内部错误：%1
ErrorFunctionFailedNoCode=%1 失败
ErrorFunctionFailed=%1 失败，代码 %2
ErrorFunctionFailedWithMessage=%1 失败，代码 %2。%n%3
ErrorExecutingProgram=无法运行文件：%n%1
ErrorRegOpenKey=无法打开注册表项：%n%1\%2
ErrorRegCreateKey=无法创建注册表项：%n%1\%2
ErrorRegWriteKey=无法写入注册表项：%n%1\%2

FileAbortRetryIgnoreSkipNotRecommended=跳过这个文件（不推荐）(&S)
FileAbortRetryIgnoreIgnoreNotRecommended=忽略这个错误并继续（不推荐）(&I)
SourceIsCorrupted=源文件已损坏
SourceDoesntExist=源文件“%1”不存在
ExistingFileReadOnly2=原有文件是只读的，无法替换。
ExistingFileReadOnlyRetry=取消只读后重试(&R)
ExistingFileReadOnlyKeepExisting=保留原有文件(&K)
ErrorReadingExistingDest=读取原有文件时出错：
FileExistsSelectAction=选择操作
FileExists2=文件已存在。
FileExistsOverwriteExisting=覆盖原有文件(&O)
FileExistsKeepExisting=保留原有文件(&K)
FileExistsOverwriteOrKeepAll=之后的冲突都这样处理(&D)
ExistingFileNewerSelectAction=选择操作
ExistingFileNewer2=原有文件比要安装的更新。
ExistingFileNewerOverwriteExisting=覆盖原有文件(&O)
ExistingFileNewerKeepExisting=保留原有文件（推荐）(&K)
ExistingFileNewerOverwriteOrKeepAll=之后的冲突都这样处理(&D)
ErrorChangingAttr=更改原有文件的属性时出错：
ErrorCreatingTemp=在安装文件夹里创建文件时出错：
ErrorReadingSource=读取源文件时出错：
ErrorCopying=复制文件时出错：
ErrorReplacingExistingFile=替换原有文件时出错：
ErrorRestartReplace=重启后替换文件失败：
ErrorRenamingTemp=在安装文件夹里重命名文件时出错：

UninstallDisplayNameMark=%1（%2）
UninstallDisplayNameMarks=%1（%2，%3）
UninstallDisplayNameMark32Bit=32 位
UninstallDisplayNameMark64Bit=64 位
UninstallDisplayNameMarkAllUsers=所有用户
UninstallDisplayNameMarkCurrentUser=当前用户

ErrorRestartingComputer=安装程序无法重启电脑，请手动重启。

UninstallNotFound=文件“%1”不存在，无法卸载。
UninstallOpenError=无法打开文件“%1”，无法卸载
UninstallUnsupportedVer=这个版本的卸载程序无法识别卸载记录“%1”，无法卸载
UninstallUnknownEntry=卸载记录里有无法识别的项目（%1）
ConfirmUninstall=确定要从电脑上移除 %1 吗？%n%n你的设置和文件都会保留。
UninstallOnlyOnWin64=这个安装只能在 64 位 Windows 上卸载。
UninstallStatusLabel=正在从电脑上移除 %1，请稍候。
UninstalledAll=%1 已经从电脑上移除。
UninstalledMost=%1 卸载完成。%n%n有些项目无法移除，可以手动删除。
UninstalledAndNeedsRestart=需要重启电脑才能彻底移除 %1。%n%n要现在重启吗？
UninstallDataCorrupted=文件“%1”已损坏，无法卸载

WizardUninstalling=卸载进度
StatusUninstalling=正在卸载 %1…

ShutdownBlockReasonInstallingApp=正在安装 %1。
ShutdownBlockReasonUninstallingApp=正在卸载 %1。

[CustomMessages]
NameAndVersion=%1 版本 %2
AdditionalIcons=附加快捷方式：
CreateDesktopIcon=创建桌面快捷方式(&D)
UninstallProgram=卸载 %1
LaunchProgram=打开 %1
