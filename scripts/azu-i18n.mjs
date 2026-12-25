#!/usr/bin/env node
// AzuMeowSnap: add the fork's UI strings to every dictionary (same keys, same
// order, as scripts/i18n.test.mjs requires) and show the product name in the
// Chinese and English dictionaries. Safe to run more than once.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const dir = join(dirname(fileURLToPath(import.meta.url)), "..", "src", "i18n");
const languages = ["en", "zh-Hans", "zh-Hant", "ja", "de", "ko", "fr", "ru", "es", "pt-BR",
  "it", "th", "vi", "id", "tr", "pl", "nl", "uk"];

// [key (English), Traditional Chinese, Simplified Chinese]
const strings = [
  ["Upload to azu-cat and copy link", "上傳到 azu-cat 並複製網址", "上传到 azu-cat 并复制链接"],
  ["Uploaded, Link Copied", "已上傳，網址已複製", "已上传，链接已复制"],
  ["Upload", "上傳", "上传"],
  ["Upload to azu-cat", "上傳到 azu-cat", "上传到 azu-cat"],
  ["Upload key", "上傳金鑰", "上传密钥"],
  ["Set", "已設定", "已设置"],
  ["Not set. Create an upload key on azu-cat.com under My Files, then paste it here.",
    "還沒設定。到 azu-cat.com 的「我的檔案」產生上傳金鑰，再貼到這裡。",
    "还没设置。到 azu-cat.com 的“我的文件”生成上传密钥，再粘贴到这里。"],
  ["Remove Key", "刪除金鑰", "删除密钥"],
  ["Replace upload key", "換一把上傳金鑰", "更换上传密钥"],
  ["Paste upload key", "貼上上傳金鑰", "粘贴上传密钥"],
  ["Save Key", "儲存", "保存"],
  ["Keep for", "保存時間", "保存时间"],
  ["How long azu-cat keeps each upload.", "azu-cat 每張圖保存多久。", "azu-cat 每张图保存多久。"],
  ["1 hour", "1 小時", "1 小时"],
  ["6 hours", "6 小時", "6 小时"],
  ["1 day", "1 天", "1 天"],
  ["3 days", "3 天", "3 天"],
  ["7 days", "7 天", "7 天"],
  ["14 days", "14 天", "14 天"],
  ["30 days", "30 天", "30 天"],
  ["90 days", "90 天", "90 天"],
  ["180 days", "180 天", "180 天"],
  ["365 days", "365 天", "365 天"],
  ["Keep forever", "永久保存", "永久保存"],
  ["Copy after upload", "上傳後複製", "上传后复制"],
  ["Press Ctrl+U or the upload button while capturing.", "截圖時按 Ctrl+U 或上傳按鈕。", "截图时按 Ctrl+U 或上传按钮。"],
  ["Direct image link", "圖片網址（直接開圖片）", "图片网址（直接打开图片）"],
  ["Bahamut BBCode", "巴哈代碼", "巴哈代码"],
  ["File page link", "azu-cat 檔案頁網址", "azu-cat 文件页链接"],
  ["Start at login and use the Print Screen key", "開機啟動並使用 Print Screen 鍵", "开机启动并使用 Print Screen 键"],
  ["Turned On", "開", "开"],
  ["Turned Off", "關", "关"],
  ["AzuMeowSnap", "阿梓喵截", "阿梓喵截"],
  ["Not used", "沒交給阿梓喵截", "没交给阿梓喵截"],
  ["Reset puts everything back the way it was before setup.",
    "按「改回原本的樣子」，開機啟動、Print Screen 和截圖快捷鍵都會改回開啟前的樣子。",
    "按“改回原来的样子”，开机启动、Print Screen 和截图快捷键都会改回开启前的样子。"],
  ["Turn On Both", "兩個都開啟", "两个都开启"],
  ["Restore Previous Setup", "改回原本的樣子", "改回原来的样子"],
  ["Upload key saved to Windows Credential Manager.", "上傳金鑰已存進 Windows 認證管理員。", "上传密钥已存入 Windows 凭据管理器。"],
  ["Upload key removed from this computer.", "已從這台電腦刪除上傳金鑰。", "已从这台电脑删除上传密钥。"],
  ["Export and import settings", "設定匯出匯入", "设置导出导入"],
  ["Settings file", "設定檔", "设置文件"],
  ["Language, shortcuts, annotation styles and upload options. The upload key is never included.",
    "語言、快捷鍵、標註樣式和上傳選項。上傳金鑰不會放進設定檔。",
    "语言、快捷键、标注样式和上传选项。上传密钥不会放进设置文件。"],
  ["Export Settings…", "匯出設定…", "导出设置…"],
  ["Import Settings…", "匯入設定…", "导入设置…"],
  ["Settings before the last import", "上次匯入前的設定", "上次导入前的设置"],
  ["Restore Settings Before Import", "還原匯入前的設定", "还原导入前的设置"],
];

const rename = { en: "AzuMeowSnap", "zh-Hant": "阿梓喵截", "zh-Hans": "阿梓喵截" };

for (const language of languages) {
  const file = join(dir, `${language}.json`);
  const dictionary = JSON.parse(readFileSync(file, "utf8"));
  if (rename[language]) {
    for (const [key, value] of Object.entries(dictionary)) {
      if (typeof value !== "string") continue;
      dictionary[key] = language === "en"
        ? value.replace(/\bKiri\b/g, rename[language])
        // Chinese text: drop the spaces Kiri needed next to CJK characters.
        : value.replace(/( ?)\bKiri\b( ?)/g, (_match, before, after, offset, text) => {
          const left = text[offset - 1 - before.length + (before ? 0 : 1)] ?? "";
          const right = text[offset + _match.length] ?? "";
          const keepBefore = before && /[A-Za-z0-9%]/.test(text[offset - 1] ?? "");
          const keepAfter = after && /[A-Za-z0-9%]/.test(right);
          void left;
          return (keepBefore ? " " : "") + rename[language] + (keepAfter ? " " : "");
        });
    }
  }
  for (const [key, hant, hans] of strings) {
    if (key in dictionary) continue;
    dictionary[key] = language === "zh-Hant" ? hant : language === "zh-Hans" ? hans : key;
  }
  const eol = readFileSync(file, "utf8").includes("\r\n") ? "\r\n" : "\n";
  writeFileSync(file, JSON.stringify(dictionary, null, 2).replace(/\n/g, eol) + eol);
}
console.log(`updated ${languages.length} dictionaries`);
