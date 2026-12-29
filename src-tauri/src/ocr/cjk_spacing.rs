//! 阿梓喵截：Windows 內建辨識把每個中文字當成一個「字」，用空格隔開
//! （「今 天 晚 上」）。這裡把中文、日文假名和漢字之間的空格拿掉，英文單字
//! 之間照樣留一個空格。韓文用空格分詞，不動。
//!
//! 半形標點（, . ( ) 等）跟著旁邊最近的字走：旁邊是中日文就黏起來，
//! 是英文就照原本留空格。自己一段的收尾標點（, . : ) 等）左邊是中日文時
//! 黏到左邊（「價格: 100」）。全形英文字母和數字當成英數字，空格照留。
//! 整行只看一次，不會因為行很長變慢。

/// 中文、日文假名、注音、全形標點和全形字母。
fn is_cjk(character: char) -> bool {
    matches!(character as u32,
        0x2E80..=0x2FDF      // 部首
        | 0x3000..=0x303F    // 中日文標點（、。「」）
        | 0x3040..=0x30FF    // 平假名、片假名
        | 0x3100..=0x312F    // 注音
        | 0x31A0..=0x31FF    // 注音擴充、筆畫、片假名擴充
        | 0x3200..=0x33FF    // 圈起來的字、單位
        | 0x3400..=0x4DBF    // 漢字擴充 A
        | 0x4E00..=0x9FFF    // 常用漢字
        | 0xF900..=0xFAFF    // 相容漢字
        | 0xFE10..=0xFE1F    // 直排標點
        | 0xFE30..=0xFE4F    // 相容標點
        | 0xFF00..=0xFFEF    // 全形標點、半形片假名（全形英數字在下面排除）
        | 0x20000..=0x3FFFF  // 漢字擴充 B 以後
    ) && !is_fullwidth_alphanumeric(character)
}

/// 全形數字和英文字母（「３」「ＡＢＣ」）：跟半形英數字一樣，之間的空格照留。
fn is_fullwidth_alphanumeric(character: char) -> bool {
    matches!(character, '\u{FF10}'..='\u{FF19}' | '\u{FF21}'..='\u{FF3A}' | '\u{FF41}'..='\u{FF5A}')
}

/// 韓文字母和音節。韓文用空格分詞，英文辨識也讀不了，不重讀。
fn is_hangul(character: char) -> bool {
    matches!(character as u32, 0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF)
}

/// 自己一段時要黏到左邊中日文的收尾標點（「價 格 : 100」→「價格: 100」）。
/// `$`、`(` 這類放在前面的符號不算。
fn closes_to_the_left(character: char) -> bool {
    matches!(character, ',' | '.' | ':' | ';' | '!' | '?' | ')' | ']' | '}' | '%'
        | '\u{2019}' | '\u{201D}' | '\u{2026}')
}

/// 會跟著旁邊的字走的標點：半形標點和中文常用的引號、省略號、破折號。
fn is_punctuation(character: char) -> bool {
    character.is_ascii_punctuation()
        || matches!(character, '\u{2018}'..='\u{201F}' | '\u{2014}' | '\u{2026}' | '\u{00B7}')
}

/// 一行辨識結果：中日文之間的空格拿掉，其他空格收成一個。
pub(crate) fn tidy_line(line: &str) -> String {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let Some((first, rest)) = tokens.split_first() else {
        return String::new();
    };
    // 每一段之前最後一個「字」（不是標點）是不是中日文；之後第一個也是。
    // 兩次掃描就好，不用每個空格都往前往後找。
    let word_script = |token: &str, from_end: bool| -> Option<bool> {
        let mut characters: Box<dyn Iterator<Item = char>> =
            if from_end { Box::new(token.chars().rev()) } else { Box::new(token.chars()) };
        characters.find(|character| !is_punctuation(*character)).map(is_cjk)
    };
    let mut last_word_before = Vec::with_capacity(tokens.len() + 1);
    last_word_before.push(None);
    for token in &tokens {
        let previous = *last_word_before.last().unwrap_or(&None);
        last_word_before.push(word_script(token, true).or(previous));
    }
    let mut first_word_from = vec![None; tokens.len() + 1];
    for index in (0..tokens.len()).rev() {
        first_word_from[index] = word_script(tokens[index], false).or(first_word_from[index + 1]);
    }

    let mut output = String::with_capacity(line.len());
    output.push_str(first);
    for (offset, token) in rest.iter().enumerate() {
        let index = offset + 1;
        let left = tokens[index - 1].chars().next_back().unwrap_or(' ');
        let right = token.chars().next().unwrap_or(' ');
        // 標點往外找最近的字；整行找不到字時，標點就黏過去。
        let left_is_cjk = if is_punctuation(left) {
            last_word_before[index].unwrap_or(true)
        } else {
            is_cjk(left)
        };
        let right_is_cjk = if is_punctuation(right) {
            first_word_from[index].unwrap_or(true)
        } else {
            is_cjk(right)
        };
        // 整段都是標點、而且是收尾的那種：左邊是中日文就黏過去。
        let closing_after_cjk = token.chars().all(is_punctuation)
            && closes_to_the_left(right)
            && last_word_before[index] == Some(true);
        if !(left_is_cjk && right_is_cjk) && !closing_after_cjk {
            output.push(' ');
        }
        output.push_str(token);
    }
    output
}

/// 一行辨識結果和它在圖上的上下位置（像素）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadLine {
    pub text: String,
    pub top: f32,
    pub bottom: f32,
}

/// 這麼多個英文字母連在一起沒有空格，才當成「被黏住」（「Capturethesame」）。
/// 「OK」「NT$ 120」這種短的不用為了它多辨識一次。
const GLUED_LETTERS: usize = 8;

/// 用中文、日文辨識時，整行都是英文的那幾行，Windows 會把單字黏在一起
/// （「Capture the same area」變成「Capturethesamearea」）。
/// 這種行（沒有中日韓文字、有一長串連在一起的英文字母）要再用英文辨識讀一次。
pub(crate) fn needs_english_reading(line: &str) -> bool {
    if line.chars().any(|character| is_cjk(character) || is_hangul(character)) {
        return false;
    }
    let mut run = 0;
    for character in line.chars() {
        run = if character.is_ascii_alphabetic() { run + 1 } else { 0 };
        if run >= GLUED_LETTERS {
            return true;
        }
    }
    false
}

/// 拿掉空白、不分大小寫後的字。英文重讀只是補回空格，字要一模一樣才換。
fn same_text_key(text: &str) -> String {
    text.chars().filter(|character| !character.is_whitespace()).flat_map(char::to_lowercase).collect()
}

/// 把中文辨識的結果整理成每行的文字。需要重讀的行，換成英文辨識讀到的那一行，
/// 條件是：去掉空白後的字一樣（不分大小寫）、上下至少重疊一半，同一行英文只用一次。
/// 不合條件就照原本的（別欄的字、英文辨識讀中文的亂碼都不會被換進來）。
pub(crate) fn merge_english_lines(lines: &[ReadLine], english: &[ReadLine]) -> Vec<String> {
    let mut candidates: std::collections::HashMap<String, Vec<(usize, &ReadLine)>> =
        std::collections::HashMap::new();
    for (index, candidate) in english.iter().enumerate() {
        candidates.entry(same_text_key(&candidate.text)).or_default().push((index, candidate));
    }
    let mut used = vec![false; english.len()];
    lines
        .iter()
        .map(|line| {
            let mut text = line.text.as_str();
            if needs_english_reading(&line.text) {
                let best = candidates
                    .get(&same_text_key(&line.text))
                    .into_iter()
                    .flatten()
                    .filter(|(index, _)| !used[*index])
                    .map(|(index, candidate)| (vertical_overlap(line, candidate), *index, *candidate))
                    .filter(|(overlap, _, _)| *overlap >= 0.5)
                    // 同樣重疊時取前面那個，結果固定。
                    .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
                if let Some((_, index, candidate)) = best {
                    used[index] = true;
                    text = &candidate.text;
                }
            }
            tidy_line(text)
        })
        .collect()
}

/// 上下重疊的長度除以兩行裡比較矮的那一行的高度（0～1）。
fn vertical_overlap(a: &ReadLine, b: &ReadLine) -> f32 {
    let shorter = (a.bottom - a.top).min(b.bottom - b.top);
    if shorter.is_nan() || shorter <= 0.0 {
        return 0.0;
    }
    ((a.bottom.min(b.bottom) - a.top.max(b.top)) / shorter).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::tidy_line;

    fn read(text: &str, top: f32, bottom: f32) -> super::ReadLine {
        super::ReadLine { text: text.into(), top, bottom }
    }

    #[test]
    fn only_lines_without_chinese_are_read_again_in_english() {
        use super::needs_english_reading;
        assert!(needs_english_reading("Capturethesameareaagain"));
        assert!(needs_english_reading("Clickhere."));
        assert!(!needs_english_reading("用 Windows 辨 識"));
        assert!(!needs_english_reading("第 3 集"));
        assert!(!needs_english_reading("120 / 300"));
        assert!(!needs_english_reading(""));
        // 短的不值得多辨識一次（審查 B4）。
        assert!(!needs_english_reading("NT$ 120"));
        assert!(!needs_english_reading("OK"));
    }

    /// 審查 A2：韓文夾英文的行不能被英文辨識整行換掉。
    #[test]
    fn korean_lines_are_never_read_again_in_english() {
        use super::needs_english_reading;
        assert!(!needs_english_reading("안녕 Windowssettings"));
        assert!(!needs_english_reading("Windowssettings 설정"));
        assert!(!needs_english_reading("ㅎㅎ Downloadnow"));
        let korean = [read("안녕 Windowssettings", 0.0, 40.0)];
        let english = [read("Windows settings", 0.0, 40.0)];
        assert_eq!(super::merge_english_lines(&korean, &english), ["안녕 Windowssettings"]);
    }

    /// 審查 A1：同一高度左邊英文、右邊中文（兩欄），英文辨識把中文讀成亂碼。
    /// 只換字一樣的那一行，亂碼和別欄的字都不能換進來。
    #[test]
    fn the_english_reading_only_replaces_a_line_with_the_same_letters() {
        let chinese = [
            read("Versionnumber", 10.0, 40.0),
            read("設 定 值", 10.0, 40.0),
            read("Checkforupdates", 60.0, 90.0),
            read("Openthelibrary", 60.0, 90.0),
        ];
        let english = [
            read("Version number", 10.0, 40.0),
            read("BOEabcdefgh", 10.0, 40.0),
            read("Open the library", 60.0, 90.0),
            read("Check for updates", 60.0, 90.0),
        ];
        assert_eq!(super::merge_english_lines(&chinese, &english), [
            "Version number",
            "設定值",
            "Check for updates",
            "Open the library",
        ]);
        // 只有亂碼或別欄的字：照原本的。
        let wrong = [read("BOEabcdefgh", 10.0, 40.0), read("Something else", 10.0, 40.0)];
        assert_eq!(super::merge_english_lines(&chinese[..1], &wrong), ["Versionnumber"]);
        // 大小寫不同、標點一樣也算同一行。
        let case = [read("VERSION Number", 12.0, 41.0)];
        assert_eq!(super::merge_english_lines(&chinese[..1], &case), ["VERSION Number"]);
        // 兩行一樣的字只用一次英文那行。
        let twice = [read("Versionnumber", 10.0, 40.0), read("Versionnumber", 10.0, 40.0)];
        assert_eq!(super::merge_english_lines(&twice, &english[..1]), ["Version number", "Versionnumber"]);
    }

    /// 審查 B6：全形英文字母、全形數字之間的空格照留。
    #[test]
    fn fullwidth_letters_and_digits_keep_their_spaces() {
        assert_eq!(tidy_line("ＡＢＣ ＤＥＦ"), "ＡＢＣ ＤＥＦ");
        assert_eq!(tidy_line("第 ３ 集"), "第 ３ 集");
        assert_eq!(tidy_line("全 形 ， 標 點"), "全形，標點");
    }

    /// 審查 B8：自己一段的收尾標點夾在中文和英數字之間，黏到左邊的中文。
    #[test]
    fn a_closing_mark_between_chinese_and_english_sticks_to_the_chinese() {
        assert_eq!(tidy_line("價 格 : 100 元"), "價格: 100 元");
        assert_eq!(tidy_line("你 好 , Hello"), "你好, Hello");
        assert_eq!(tidy_line("完 成 . OK"), "完成. OK");
        // 英文後面、放在前面的符號照舊。
        assert_eq!(tidy_line("Hello , world"), "Hello , world");
        assert_eq!(tidy_line("價 格 $ 100"), "價格 $ 100");
    }

    #[test]
    fn english_lines_take_the_english_reading_at_the_same_height() {
        let chinese = [
            read("阿 梓 喵 截", 25.0, 65.0),
            read("Capturethesameareaagain", 165.0, 205.0),
            read("繁 體 中 文 與 English 混 合", 305.0, 345.0),
            read("Nothingoverhere", 400.0, 440.0),
        ];
        let english = [
            read("BOE", 25.0, 65.0),
            read("Capture the same area again", 168.0, 208.0),
            read("English", 306.0, 346.0),
            read("Far away", 445.0, 500.0),
        ];
        assert_eq!(super::merge_english_lines(&chinese, &english), [
            "阿梓喵截",
            "Capture the same area again",
            "繁體中文與 English 混合",
            "Nothingoverhere",
        ], "mixed lines keep the Chinese reading; no overlapping English line keeps the original");
        assert_eq!(super::merge_english_lines(&chinese[..1], &[]), ["阿梓喵截"]);
        let flat = [read("Hello", 10.0, 10.0)];
        assert_eq!(super::merge_english_lines(&flat, &flat), ["Hello"], "a zero-height line does not divide by zero");
    }

    #[test]
    fn traditional_chinese_loses_the_spaces_between_characters() {
        assert_eq!(tidy_line("今 天 晚 上 要 去 哪 裡 ？"), "今天晚上要去哪裡？");
        assert_eq!(tidy_line("阿 梓 喵 截 ， 截 圖 好 幫 手 。"), "阿梓喵截，截圖好幫手。");
        assert_eq!(tidy_line("「 你 好 」 她 說"), "「你好」她說");
    }

    #[test]
    fn simplified_chinese_loses_the_spaces_between_characters() {
        assert_eq!(tidy_line("这 是 一 个 简 体 中 文 测 试"), "这是一个简体中文测试");
        assert_eq!(tidy_line("识 别 文 字 ， 然 后 复 制 。"), "识别文字，然后复制。");
    }

    #[test]
    fn english_keeps_one_space_between_words() {
        assert_eq!(tidy_line("Copy the text, then paste it."), "Copy the text, then paste it.");
        assert_eq!(tidy_line("  two   spaces  "), "two spaces");
        assert_eq!(tidy_line("Hello ( world )"), "Hello ( world )");
    }

    #[test]
    fn mixed_chinese_and_english_keep_the_space_only_around_english() {
        assert_eq!(tidy_line("用 Windows 辨 識 文 字"), "用 Windows 辨識文字");
        assert_eq!(tidy_line("阿 梓 喵 截 v1.7.3 版"), "阿梓喵截 v1.7.3 版");
        assert_eq!(tidy_line("按 Ctrl + C 複 製"), "按 Ctrl + C 複製");
        assert_eq!(tidy_line("第 3 集"), "第 3 集");
    }

    #[test]
    fn half_width_punctuation_sticks_to_the_chinese_next_to_it() {
        // Windows 常把全形標點認成半形。
        assert_eq!(tidy_line("你 好 , 世 界 ."), "你好,世界.");
        assert_eq!(tidy_line("( 你 好 )"), "(你好)");
        assert_eq!(tidy_line("他 說 “ 走 吧 ” …"), "他說“走吧”…");
        assert_eq!(tidy_line("價 格 $ 100"), "價格 $ 100");
    }

    #[test]
    fn japanese_kana_and_kanji_join_but_korean_keeps_its_spaces() {
        assert_eq!(tidy_line("こ ん に ち は 、 世 界"), "こんにちは、世界");
        assert_eq!(tidy_line("カ タ カ ナ と 漢 字"), "カタカナと漢字");
        assert_eq!(tidy_line("안녕 하세요 세계"), "안녕 하세요 세계");
    }

    #[test]
    fn empty_and_punctuation_only_lines_do_not_panic() {
        assert_eq!(tidy_line(""), "");
        assert_eq!(tidy_line("   "), "");
        assert_eq!(tidy_line(". . ."), "...");
        assert_eq!(tidy_line("單"), "單");
    }

    #[test]
    fn a_long_line_is_handled_in_one_pass() {
        let line = "字 ".repeat(50_000);
        let started = std::time::Instant::now();
        assert_eq!(tidy_line(&line).chars().count(), 50_000);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}
