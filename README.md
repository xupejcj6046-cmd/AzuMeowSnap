阿梓系列：[阿梓相簿](https://github.com/xupejcj6046-cmd/azu-gallery)・[阿梓音樂](https://github.com/xupejcj6046-cmd/azu-music)・[阿梓喵圖](https://github.com/xupejcj6046-cmd/oculante)・阿梓喵截・[梓喵圖床](https://azu-cat.com/)・[全部作品](https://azu-cat.com/apps)

# 阿梓喵截 AzuMeowSnap

**阿梓喵截是從 Kiri 改來的**（MIT 授權，原作者 © 2026 yuxino，授權全文見 [LICENSE](LICENSE)）。

這是 [yuxino/Kiri](https://github.com/yuxino/kiri) 的非官方分支，以 Kiri v1.7.3 之後的 `main`（commit `cf85305`）為底，加上繁體中文預設介面和「截圖、標註、一鍵上傳到梓喵圖床」。跟原作者沒有關係，問題請回報在這個倉庫，不要找原作者。

**下載**：到本倉庫的 [Releases](https://github.com/xupejcj6046-cmd/AzuMeowSnap/releases/latest) 下載 `AzuMeowSnap.exe`（Windows 64 位元），免安裝，直接執行。

## 第一次開啟跳出「Windows 已保護您的電腦」？

程式碼簽章憑證一年要好幾千塊，作者沒錢買，所以第一次開啟時，Windows 的 SmartScreen 會跳出藍色視窗擋一下。這不代表有毒：阿梓系列都是開源、免費使用，原始碼全部公開在這個倉庫。

1. 在藍色視窗按「其他資訊」
2. 按「仍要執行」

也可以事先在下載的檔案（或解壓前的 zip）上按右鍵 →「內容」→ 勾選「解除封鎖」→「確定」，就不會跳出來。

不放心的話，可以把檔案上傳到 [VirusTotal](https://www.virustotal.com/) 檢查。

## 改了什麼

- **一鍵上傳到梓喵圖床**：截圖工具列多一個「上傳」鈕，也可以按 `Ctrl+U`；框好還沒標註也能直接上傳。傳完自動複製網址，跳「已上傳，網址已複製」；失敗會用中文說原因（例如金鑰 15 分鐘內傳太多張）。
  - 複製哪一種網址可以選：圖片直連（預設）、檔案頁面網址、巴哈姆特 BBCode。
  - 保存時間可以選 1 小時到 365 天，預設永久保存。
  - 超過 20 MB 的圖會先轉成 JPEG 再傳。連線 10 秒、整體 30 秒逾時，失敗不會自動重傳，免得重複上傳。
- **上傳金鑰**：在「設定 → 上傳」貼上梓喵圖床的上傳金鑰，存在 Windows 認證管理員，不寫進設定檔；畫面和紀錄檔只顯示前 8 碼。
- **開機啟動並使用 Print Screen 鍵**：「設定 → 一般 → 進階」按「兩個都開啟」，可以一次設好開機啟動和 Print Screen 鍵叫出阿梓喵截。開啟前先把原本的開機啟動、Windows「Print Screen 開剪取工具」設定和截圖快捷鍵存成備份，「改回原本的樣子」照備份改回去。Print Screen 被別的程式（例如 ShareX）佔用時，會自動退回原本設定並提示，不會跟別的程式搶。
- **從 ShareX 接手快捷鍵**：同一張卡片下面按「接手快捷鍵」，一次把 ShareX 常用的 4 組鍵交給阿梓喵截：Ctrl+Print Screen 框選後直接完成（放開滑鼠就存進素材庫並複製，不用再按 Enter）、Alt+Print Screen 截最前面的視窗（不出選範圍畫面，直接存檔並複製；前面沒有視窗時改開選範圍畫面）、Shift+Print Screen 錄 MP4、Ctrl+Shift+Print Screen 錄 GIF。錄 MP4 和錄 GIF 這兩組在錄影中再按一次，就會停止並存檔；原本的 Ctrl+Alt+Shift+R 照樣能用。每一組都會說結果：交給阿梓喵截了，或被別的程式佔用（多半是 ShareX）。接手前的設定存進同一份備份，「改回原本的樣子」和解除安裝都會一起改回去；之後自己改過的鍵不會被改掉。這 4 個動作也列在「設定 → 快捷鍵」，預設沒有綁鍵，可以自己改。
- **選範圍畫面的單鍵**：F 直接截整個螢幕（有多個螢幕時，是出現選範圍畫面的那一個，也就是按下截圖鍵時滑鼠所在的螢幕），存進素材庫並複製；E 跟 Enter 一樣存好、複製好，再開完整的編輯器；框好範圍後按 S 開始捲動截圖，跟工具列的「捲動截圖」一樣。工具列上的按鈕說明也標了 E 和 S。已經畫了標註時 F 不會動作，免得畫好的東西不見。
- **設定匯出匯入**：「設定 → 一般」可以把語言、快捷鍵、標註樣式、上傳選項和錄影選項（含 GIF 畫質、長度上限）匯出成一個 JSON 檔，換電腦時再匯入。上傳金鑰不會放進檔案，匯入後要到「上傳」分頁重新貼上。匯入前會先檢查檔案，壞掉的檔案或別的程式的檔案會用中文說明，不會改到設定；舊版檔案缺的項目用預設值補上。匯入前自動備份目前的設定，可以按「還原匯入前的設定」改回來。
- **繁體中文預設**：介面預設繁中，大陸用語改成台灣用語（貼上、資料夾、載入、QR Code 等）；圓角改小。其他 17 種語言還在，可以在設定切換。
- **名字、圖示和資料夾**：視窗標題、系統匣都顯示「阿梓喵截」；圖示換成阿梓系列的角色圖，16～48 像素的小圖示只裁眼睛。素材庫放在 `%APPDATA%\AzuMeowSnap`，紀錄檔在 `%LOCALAPPDATA%\io.azutools.azumeowsnap\logs`，不會跟原版 Kiri 共用。
- **一鍵更新**：查這個倉庫的 Releases，有新版時先顯示更新內容，你按「下載更新」才會下載；下載的檔案跟簽過名的更新清單核對過才換，新版開起來後才刪舊版。不會自己下載或安裝。
- **截圖含滑鼠游標**：「設定 → 一般」打開後，截圖會把游標一起截進去，適合做教學圖。選範圍時按 `C` 切換並記住，`Shift+C` 只改這一張。
- **錄 GIF 與短影片**（12/25 開回來）：主視窗「錄影」鈕、系統匣「錄影」或 `Ctrl+Alt+Shift+R`，拖出範圍後按「開始錄製」，倒數 3 秒開錄；錄影中再按一次同一個鍵就停止並存檔。
  - 錄過一次後，系統匣或主視窗「錄影」鈕旁小箭頭裡的「照上次的範圍錄」不用重框，直接倒數開錄。第一次錄影時，選範圍畫面上方會寫「拖出要錄的範圍，再按「開始錄製」」。螢幕拔掉、換解析度或縮放時，會請你重新選範圍。
  - 錄影面板一定看得到現在會不會錄到麥克風、系統聲音（電腦播放的聲音），開著的會用紅色寫出來，點一下就關掉；錄影中的控制列也有小圖示。
  - 長度上限：GIF 預設 30 秒（可選 15／30／60 秒），MP4 預設 10 分鐘（可選 5／10／30 分鐘）。剩 10 秒時控制列的時間變紅倒數，時間到自動停止並存檔。
  - 開始前檢查暫存資料夾和素材庫所在的磁碟，剩不到 2 GB 先提醒，不到 500 MB 不開始；錄影中低於 500 MB 自動停止存檔。
  - 錄 GIF 時會留一份沒有聲音的原始 MP4，跟 GIF 放在同一張卡片（角落標「附原始影片」），可以另存 MP4，或用別的畫質重轉 GIF（重轉的 GIF 是另一張新卡片）；刪卡片時兩個檔一起刪。GIF 超過 20 MB 會提醒可以用低一點的畫質重轉。
  - GIF 大小參考（12/25 實錄，15 秒、396×236 的桌布海面）：高 10.9 MB、中 9.1 MB、低 6.1 MB（低畫質會縮到 360×214）。畫面越複雜、範圍越大，檔案越大；1080p 的動畫片段請先錄幾秒試試大小。
  - 「點擊特效」會在每次點滑鼠的位置閃紅圈，直接錄進影片；「按鍵顯示」每次都要重開，打密碼前請關掉。
- **文字辨識**（12/29 開回來）：截圖時切到「文字辨識」或按 `Ctrl+Shift+Alt+O`，框出範圍就會認出裡面的字，按「複製文字」就能貼到別的地方；素材庫的圖按右鍵「辨識文字」也行。用的是 Windows 內建的文字辨識，不用另外下載，圖也不會傳出去。英文的小寫 l 偶爾會被認成大寫 I。
- **橢圓框**：標註工具多了橢圓（按 `O`），按住 Shift 畫正圓。
- **重截上次的範圍**：按 `Ctrl+Shift+Alt+A`（系統匣選單也有），不出選範圍畫面，直接截上次框的那一塊，存檔、複製跟按 Enter 一樣。還沒框過，或螢幕解析度、縮放、排列變了，會改開選範圍畫面並說明原因。

**隱私**：截圖和素材庫只存在你的電腦。只有你按「上傳」或 `Ctrl+U` 時，那一張圖才會傳到 azu-cat.com，附上你的上傳金鑰。查新版只連 GitHub，不送出任何截圖、檔名或設定；GitHub 會看到一般連線都有的 IP 位址。

每項修改的原因和放棄的做法寫在 [決策紀錄.md](決策紀錄.md)。

## 怎麼用

1. 到「設定 → 上傳」貼上梓喵圖床的上傳金鑰。
2. 按 `Shift+Ctrl+A` 截圖，拖出一個區域，用框、箭頭、文字、馬賽克標註。
3. 按 `Ctrl+U`（或工具列的上傳鈕）上傳，網址已經在剪貼簿，直接貼上就好。只想存在本機就按 `Enter`。

## 測試狀況

- 前端測試 `npm run test:release-tools`（2026-12-28，第一版）：1182 項，1179 項通過、3 項略過、0 項失敗。原版的自動更新測試改成測阿梓系列的一鍵更新（下載、安裝、換回舊版後的提示）。
- `cargo test`（同上）：753 項，748 項通過、4 項略過、1 項失敗。失敗的是 Windows 影片匯出測試，原版在同一台電腦也一樣失敗。
- 上傳只在本機的假伺服器測過（成功、額度用完兩種情況）；送出的格式跟梓喵圖床正式站的程式逐項核對過，還沒用正式金鑰實際傳過。
- 設定匯出匯入實際操作過：匯出的檔案沒有金鑰；匯入壞掉的檔案、別的程式的檔案都跳中文說明，設定沒被改；匯入缺欄位的舊版檔案成功；按「還原匯入前的設定」改回原本的設定。
- 「開機啟動並使用 Print Screen 鍵」的開啟／還原在實際帳戶上測過開機啟動；Print Screen 因為被 ShareX 佔著，只測到「被佔用時自動退回」。
- 只在 Windows 上編譯和使用過；macOS、Linux 沒測。目前仍是測試版。

## 發版打包

編好以後執行 `scripts\azu-package-windows.ps1`。它會先檢查這是阿梓版、版本跟 `tauri.conf.json` 寫的一樣、程式沒有比原始碼舊、exe 裡沒有建置電腦的路徑，都過了才把 `AzuMeowSnap.exe` 和 `SHA256SUMS.txt` 放進發版資料夾。原版的 `package-windows-portable.ps1` 是上游 CI 用的（`kiri.exe` 加文字辨識引擎），阿梓版不用。

## 授權

跟原版一樣是 MIT 授權（見 [LICENSE](LICENSE)），原作者著作權 © 2026 yuxino。

---

以下是原版說明（簡體中文）：

<div align="center">
  <img src="src-tauri/icons/128x128.png" width="96" alt="Kiri">
  <h1>Kiri</h1>
  <p>截图、文字识别和录屏，素材保存在本机。</p>
  <p>
    <a href="https://github.com/yuxino/kiri/releases/latest"><img src="https://img.shields.io/github/v/release/yuxino/kiri?style=flat&amp;logo=github&amp;logoColor=white" alt="Release"></a>
    <a href="https://github.com/yuxino/kiri/releases"><img src="https://img.shields.io/github/downloads/yuxino/kiri/total?style=flat&amp;labelColor=6d4cb5&amp;color=9f7aea" alt="总下载量"></a>
    <a href="https://github.com/yuxino/kiri/actions/workflows/build.yml?query=branch%3Amain"><img src="https://img.shields.io/github/actions/workflow/status/yuxino/kiri/build.yml?style=flat&amp;logo=githubactions&amp;logoColor=white&amp;branch=main&amp;event=push&amp;label=CI" alt="CI"></a>
    <a href="LICENSE"><img src="https://img.shields.io/github/license/yuxino/kiri?style=flat&amp;logo=opensourceinitiative&amp;logoColor=white" alt="MIT"></a>
  </p>
  <p>
    <a href="https://github.com/yuxino/kiri/releases/latest"><img src="https://img.shields.io/badge/macOS-14%2B-555?style=flat&amp;logo=apple&amp;logoColor=white" alt="macOS 14+"></a>
    <a href="https://github.com/yuxino/kiri/releases/latest"><img src="https://img.shields.io/badge/Windows-x64-0078D4?style=flat&amp;logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCI%2BPHBhdGggZmlsbD0id2hpdGUiIGQ9Ik0wIDBoMTF2MTFIMHptMTMgMGgxMXYxMUgxM3pNMCAxM2gxMXYxMUgwem0xMyAwaDExdjExSDEzeiIvPjwvc3ZnPg%3D%3D&amp;logoColor=white" alt="Windows x64"></a>
    <a href="https://github.com/yuxino/kiri/releases/latest"><img src="https://img.shields.io/badge/Linux-x86__64-FCC624?style=flat&amp;logo=linux&amp;logoColor=white" alt="Linux x86_64"></a>
  </p>
  <p><a href="https://github.com/yuxino/kiri/releases/latest"><strong>下载最新版本</strong></a> · <a href="https://kiri.yuxino.cn">官网</a> · <a href="docs/usage.zh-CN.md">使用指南</a></p>
  <p><strong>简体中文</strong> · <a href="docs/readme/en.md">English</a> · <a href="docs/readme/zh-TW.md">繁體中文</a> · <a href="docs/readme/ja.md">日本語</a> · <a href="docs/readme/de.md">Deutsch</a> · <a href="docs/readme/ko.md">한국어</a> · <a href="docs/readme/fr.md">Français</a> · <a href="docs/readme/ru.md">Русский</a></p>
</div>

![Kiri](docs/assets/readme-preview.png)

## 功能

- 截取窗口或区域，添加文字、箭头和马赛克，也能把截图置顶作参考。保存后可放大查看并继续编辑。
- 上下自由滚动并拼成长截图，返回已截内容不会重复拼接（macOS、Windows、Linux X11）。
- 用内置离线 OCR 提取图片里的文字，支持文字历史、可选截图文字搜索和二维码识别。
- 录制 MP4，可选系统声音和麦克风；也可保存为无声 GIF。
- 裁切、重排同一视频的片段，导出新的 MP4。
- 搜索、打标签、收藏和导出本地素材，误删可从回收站恢复。
- 在设置中直接录入、停用或恢复全局快捷键，Windows 上 Print Screen（单独或组合）可直接录入；录屏控制按键仅在录制时生效（[Wayland 由桌面管理](docs/linux.md)）。
- 可在「设置 → 通用」手动开启登录时启动，默认关闭；登录后在后台运行，不弹出素材库。

界面支持 18 种语言，默认跟随系统，也可在设置中切换：English、简体中文、繁體中文、日本語、Deutsch、한국어、Français、Русский、Español、Português (Brasil)、Italiano、ไทย、Tiếng Việt、Bahasa Indonesia、Türkçe、Polski、Nederlands、Українська。

## 开始使用

1. 按 `⇧⌘A`（macOS）或 `Shift+Ctrl+A`（Windows / Linux X11）打开捕获面板。
2. 选择截图、录屏或 OCR，点击窗口或拖出一个区域。
3. 截图按 `Enter` 完成，`Esc` 取消；完成后会复制到剪贴板并保存在素材库。

[使用与常见问题](docs/usage.zh-CN.md) · [视频剪辑](docs/video-editing.zh-CN.md) · [Linux](docs/linux.md) · [反馈问题](https://github.com/yuxino/kiri/issues)

## 参与贡献

欢迎提交 PR，也欢迎使用 AI 辅助贡献。请理解并验证提交的改动，详见[贡献指南](CONTRIBUTING.md)。

## 感谢

感谢每一位写代码、提问题、试用和分享的朋友 (๑•̀ㅂ•́)و✧

特别感谢 [@kerwin2046](https://github.com/kerwin2046) 提供 [Linux 初始支持](https://github.com/yuxino/kiri/pull/20)，[@LLLin000](https://github.com/LLLin000) 修复 [Windows 文字缩放下的截图对齐](https://github.com/yuxino/kiri/pull/61)，[@AlexZander85](https://github.com/AlexZander85) 提供 [俄语界面支持](https://github.com/yuxino/kiri/pull/204)，以及 [@tiger8888](https://github.com/tiger8888) 反馈 [Windows Print Screen 快捷键问题](https://github.com/yuxino/kiri/issues/209)；还有 [@SealinRepo](https://github.com/SealinRepo) 反馈 [管理员窗口下的全局快捷键](https://github.com/yuxino/kiri/issues/255)、[按键显示与 GIF 画质](https://github.com/yuxino/kiri/issues/256) 和 [大尺寸图片复制](https://github.com/yuxino/kiri/issues/257) 问题。

也感谢 [V2EX](https://www.v2ex.com/)、[Appinn](https://www.appinn.com/)、[NodeLoc](https://www.nodeloc.com/) 社区朋友的反馈与分享。

[所有贡献者](https://github.com/yuxino/kiri/graphs/contributors) · [贡献指南](CONTRIBUTING.md) · [隐私说明](docs/privacy/zh-CN.md) · [MIT](LICENSE) © 2026 yuxino
