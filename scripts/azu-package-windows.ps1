# 阿梓喵截發版打包：把已經編好的 AzuMeowSnap.exe 驗過、放進發版資料夾，附 SHA-256。
# 不重新編譯。先用 D:\build\azusnap-build.ps1（或 npx tauri build --no-bundle，RUSTFLAGS 照 azu-report 的 remap-flags.ps1）編好。
# 原版的 package-windows-portable.ps1 是上游 CI 用的（kiri.exe＋OCR 引擎），阿梓版不用它。
param(
  [string]$Executable = 'D:\build\azusnap\release\AzuMeowSnap.exe',
  [string]$OutRoot = 'D:\build\azusnap-release',
  # azu-report 倉庫的建置路徑檢查；找不到就停，不跳過
  [string]$PathCheck = 'D:\專案\阿梓閃退回報\azu-report\scripts\check-build-paths.ps1'
)
$ErrorActionPreference = 'Stop'
# 相對路徑一律照 PowerShell 目前的位置轉成完整路徑（.NET 的寫檔用的是另一個「目前資料夾」）
$full = { param($p) $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($p) }
$Executable = & $full $Executable
$OutRoot = & $full $OutRoot
$PathCheck = & $full $PathCheck
$repo = Split-Path $PSScriptRoot
$conf = Get-Content -Raw -Encoding UTF8 (Join-Path $repo 'src-tauri\tauri.conf.json') | ConvertFrom-Json
$version = $conf.version
$name = 'AzuMeowSnap.exe'

if (-not (Test-Path -LiteralPath $Executable)) { throw "找不到編好的程式：$Executable" }
if (-not (Test-Path -LiteralPath $PathCheck)) { throw "找不到建置路徑檢查：$PathCheck" }
# exe 不能比會影響編譯結果的檔案舊（改了東西卻忘了重編）
$exeTime = (Get-Item -LiteralPath $Executable).LastWriteTimeUtc
$inputs = @(Get-ChildItem (Join-Path $repo 'src-tauri\src'), (Join-Path $repo 'src'), (Join-Path $repo 'src-tauri\icons') -Recurse -File)
$inputs += @('src-tauri\build.rs', 'src-tauri\Cargo.toml', 'src-tauri\Cargo.lock', 'src-tauri\tauri.conf.json', 'src-tauri\tauri.windows.conf.json',
  'index.html', 'vite.config.ts', 'package.json', 'package-lock.json') |
  ForEach-Object { Join-Path $repo $_ } | Where-Object { Test-Path -LiteralPath $_ } | ForEach-Object { Get-Item -LiteralPath $_ }
$newest = $inputs | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
if ($newest.LastWriteTimeUtc -gt $exeTime) { throw "$($newest.FullName) 比 exe 新：先重新編譯" }

# 先放進同一顆磁碟的暫存資料夾，檢查的就是要發的那一份；全部過了才改名成正式資料夾
New-Item -ItemType Directory -Force -Path $OutRoot | Out-Null
$out = Join-Path $OutRoot $version
if (Test-Path -LiteralPath $out) { throw "$out 已經有東西了；要重打包先把它移走（不會自動覆蓋）" }
$stage = Join-Path $OutRoot (".打包中-$version-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage | Out-Null
try {
  $target = Join-Path $stage $name
  Copy-Item -LiteralPath $Executable -Destination $target
  $info = (Get-Item -LiteralPath $target).VersionInfo
  # 編出來的是阿梓版，不是原版 Kiri
  if ($info.ProductName -ne $conf.productName) { throw "產品名稱是「$($info.ProductName)」，不是 $($conf.productName)：這不是阿梓版的編譯" }
  if ($info.ProductVersion -ne $version) { throw "exe 的版本是 $($info.ProductVersion)，tauri.conf.json 是 $version：先重新編譯" }
  # 檢查程式會用 exe 所在位置推算建置資料夾，所以拿原位置的檔案查；查完確認內容跟副本一樣
  & $PathCheck -Exe $Executable
  if ($LASTEXITCODE -ne 0) { throw 'exe 裡還有建置電腦的路徑，不打包' }
  $hash = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($hash -ne (Get-FileHash -LiteralPath $Executable -Algorithm SHA256).Hash.ToLowerInvariant()) { throw '檢查途中原檔被換掉了，不打包' }
  # 跟 sha256sum 相容的格式：<雜湊>  <檔名>
  [IO.File]::WriteAllText((Join-Path $stage 'SHA256SUMS.txt'), "$hash  $name`n", [Text.UTF8Encoding]::new($false))
  $contents = @(Get-ChildItem -LiteralPath $stage | ForEach-Object Name | Sort-Object) -join ','
  if ($contents -ne "$name,SHA256SUMS.txt") { throw "發版資料夾內容不對：$contents" }
  # 改名不會覆蓋已經存在的資料夾：兩個打包同時跑，後到的會失敗
  [IO.Directory]::Move($stage, $out)
} catch {
  if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
  throw
}
"打包好了：$out"
"  $name  $([math]::Round((Get-Item -LiteralPath (Join-Path $out $name)).Length / 1MB, 1)) MB"
"  SHA-256 $hash"
