//! 自動捲動（12/25 接手 ShareX 的用法）：按 S 之後由喵截自己往下捲，
//! 捲到底（或到長度上限）就停下來存好。這裡只決定「下一步做什麼」，
//! 不碰滑鼠、不碰畫面，所以可以單獨測試；真正送滾輪的是 scroll_capture。
use std::time::{Duration, Instant};

/// 選範圍畫面關掉後，先等來源視窗重畫好再開始捲。
pub const START_DELAY: Duration = Duration::from_millis(400);
/// 送出滾輪後至少等這麼久，再看畫面停了沒。
pub const SETTLE_AFTER_SEND: Duration = Duration::from_millis(300);
/// 畫面連續這麼久沒變，才算這一步捲完（平滑捲動還在跑時要等）。
pub const SETTLE_QUIET: Duration = Duration::from_millis(250);
/// 一直有動畫的頁面不會「靜下來」，最多等這麼久就看結果。
pub const STEP_TIMEOUT: Duration = Duration::from_millis(2500);
/// 連續幾步都沒動、也沒長出新內容，就當作捲到底了。
pub const END_STALLS: u32 = 3;
/// 接不上畫面時往回捲再試的次數；超過就停下來交給使用者。
pub const MAX_LOST: u32 = 3;
/// 無限捲動的頁面最多捲這麼多步（長度上限通常會先到）。
pub const MAX_STEPS: u32 = 400;
pub const MIN_NOTCHES: i32 = 1;
pub const MAX_NOTCHES: i32 = 20;
/// 第一步捲 3 格：瀏覽器約 300 px，記事本這類約 60 px，都還有很多重疊。
pub const FIRST_NOTCHES: i32 = 3;

/// 自動捲動停下來、改成手動捲的原因。（使用者動了滑鼠由送滾輪的那一邊判斷。）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pause {
    /// 送了幾次滾輪，畫面一次都沒動（視窗不吃滾輪，或滑鼠不在會捲的地方）。
    NoMotion,
    /// 往回捲好幾次都接不上已拼好的內容。
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Wait,
    /// 滾輪格數；正數是往下（往頁尾），負數是往回捲。
    Scroll(i32),
    /// 捲到底或到上限：照一般「完成」存檔。
    Finish,
    Pause(Pause),
}

/// 拼接器目前的狀態，每一輪都重新讀一次。
#[derive(Clone, Copy, Debug)]
pub struct Observation {
    pub now: Instant,
    pub has_frame: bool,
    pub connected: bool,
    /// 畫面有對上已拼好的內容，只是有幾列跟先前看到的不一樣、等換個位置
    /// 再看一次（網頁平滑捲動時抓到捲到一半的畫面）。這時 connected 是 false。
    pub pending: bool,
    pub limited: bool,
    /// 距離畫面最後一次有變化多久。
    pub since_motion: Duration,
    /// 已拼好內容的底邊（文件座標）。
    pub document_bottom: i64,
    /// 目前看到的那一格的頂邊（文件座標）。
    pub viewport_top: i64,
    pub viewport_height: u32,
}

#[derive(Clone, Copy, Debug)]
struct Sent {
    at: Instant,
    notches: i32,
    bottom: i64,
    top: i64,
}

#[derive(Debug)]
pub struct AutoScroll {
    notches: i32,
    first_frame_at: Option<Instant>,
    sent: Option<Sent>,
    stalls: u32,
    lost: u32,
    steps: u32,
    /// 有沒有任何一步真的捲動過；一次都沒有就不能當作「捲到底」存檔。
    moved_once: bool,
}

impl Default for AutoScroll {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoScroll {
    pub fn new() -> Self {
        Self {
            notches: FIRST_NOTCHES,
            first_frame_at: None,
            sent: None,
            stalls: 0,
            lost: 0,
            steps: 0,
            moved_once: false,
        }
    }

    pub fn steps(&self) -> u32 {
        self.steps
    }

    pub fn notches(&self) -> i32 {
        self.notches
    }

    pub fn next(&mut self, o: Observation) -> Action {
        if !o.has_frame {
            return Action::Wait;
        }
        let first = *self.first_frame_at.get_or_insert(o.now);
        if o.now.saturating_duration_since(first) < START_DELAY {
            return Action::Wait;
        }
        if o.limited {
            return Action::Finish;
        }
        if let Some(sent) = self.sent {
            let elapsed = o.now.saturating_duration_since(sent.at);
            let settled = elapsed >= SETTLE_AFTER_SEND && o.since_motion >= SETTLE_QUIET;
            if !settled && elapsed < STEP_TIMEOUT {
                return Action::Wait;
            }
            self.sent = None;
            self.steps += 1;
            if !o.connected {
                self.lost += 1;
                if self.lost > MAX_LOST {
                    return Action::Pause(Pause::Lost);
                }
                if o.pending {
                    // 往回捲會讓那幾列離開畫面、永遠確認不了（12/26 Edge 長網頁
                    // 捲到一半就停）：小步往下換個位置再看；已經到底捲不動，
                    // 就往上一小格。
                    self.notches = (self.notches / 2).max(MIN_NOTCHES);
                    let stuck = sent.notches > 0 && o.viewport_top == sent.top;
                    let step = if stuck { -MIN_NOTCHES } else { self.notches };
                    return self.send(o, step);
                }
                // 一次捲太多，畫面跟已拼好的內容沒有重疊：照原路捲回去，
                // 之後改小步一點。
                if sent.notches > 0 {
                    self.notches = (sent.notches / 2).max(MIN_NOTCHES);
                    return self.send(o, -sent.notches);
                }
                return self.send(o, -self.notches.max(MIN_NOTCHES));
            }
            if sent.notches > 0 {
                let moved = o.viewport_top - sent.top;
                let grew = o.document_bottom > sent.bottom;
                if grew {
                    self.lost = 0;
                }
                if grew || moved > 0 {
                    self.stalls = 0;
                    self.moved_once = true;
                } else {
                    self.stalls += 1;
                }
                if moved > 0 {
                    self.adapt(sent.notches, moved, o.viewport_height);
                }
                if self.stalls >= END_STALLS {
                    return if self.moved_once {
                        Action::Finish
                    } else {
                        Action::Pause(Pause::NoMotion)
                    };
                }
                if self.steps >= MAX_STEPS {
                    return if self.moved_once {
                        Action::Finish
                    } else {
                        Action::Pause(Pause::NoMotion)
                    };
                }
            }
        }
        let notches = self.notches;
        self.send(o, notches)
    }

    /// 每步大約捲半個畫面：重疊夠多才接得準，也不會慢到要捲幾百次。
    fn adapt(&mut self, sent: i32, moved: i64, viewport_height: u32) {
        let target = (i64::from(viewport_height) * 45 / 100).max(1);
        let proposed = (i64::from(sent) * target / moved.max(1)) as i32;
        let low = (sent / 2).max(MIN_NOTCHES);
        let high = (sent * 2).min(MAX_NOTCHES);
        self.notches = proposed.clamp(low, high.max(low));
    }

    fn send(&mut self, o: Observation, notches: i32) -> Action {
        self.sent = Some(Sent {
            at: o.now,
            notches,
            bottom: o.document_bottom,
            top: o.viewport_top,
        });
        Action::Scroll(notches)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 模擬一個高 `page` px、每格滾輪捲 `per_notch` px 的視窗。
    struct Page {
        start: Instant,
        clock: Duration,
        top: i64,
        page: i64,
        viewport: i64,
        per_notch: i64,
        bottom: i64,
        connected: bool,
        pending: bool,
        last_motion: Duration,
    }

    impl Page {
        fn new(page: i64, viewport: i64, per_notch: i64) -> Self {
            Self {
                start: Instant::now(),
                clock: Duration::ZERO,
                top: 0,
                page,
                viewport,
                per_notch,
                bottom: viewport,
                connected: true,
                pending: false,
                last_motion: Duration::ZERO,
            }
        }
        fn observe(&self) -> Observation {
            Observation {
                now: self.start + self.clock,
                has_frame: true,
                connected: self.connected,
                pending: self.pending,
                limited: false,
                since_motion: self.clock - self.last_motion,
                document_bottom: self.bottom,
                viewport_top: self.top,
                viewport_height: self.viewport as u32,
            }
        }
        fn wheel(&mut self, notches: i32) {
            let next = (self.top + i64::from(notches) * self.per_notch)
                .clamp(0, self.page - self.viewport);
            if next != self.top {
                self.last_motion = self.clock;
            }
            self.top = next;
            self.bottom = self.bottom.max(self.top + self.viewport);
        }
        fn tick(&mut self, by: Duration) {
            self.clock += by;
        }
    }

    /// 第一張畫面進來後，等 START_DELAY 才會開始捲。
    fn warm(page: &mut Page, auto: &mut AutoScroll) {
        assert_eq!(auto.next(page.observe()), Action::Wait);
        page.tick(START_DELAY);
    }

    fn run(page: &mut Page, auto: &mut AutoScroll, limit: usize) -> (Action, Vec<i32>) {
        let mut wheels = Vec::new();
        for _ in 0..limit {
            match auto.next(page.observe()) {
                Action::Wait => {}
                Action::Scroll(n) => {
                    wheels.push(n);
                    page.wheel(n);
                }
                other => return (other, wheels),
            }
            page.tick(Duration::from_millis(25));
        }
        panic!("auto scroll did not decide within {limit} ticks");
    }

    #[test]
    fn scrolls_to_the_end_of_a_long_page_and_then_finishes() {
        let mut page = Page::new(6000, 1000, 100);
        let mut auto = AutoScroll::new();
        let (action, wheels) = run(&mut page, &mut auto, 20_000);
        assert_eq!(action, Action::Finish);
        assert_eq!(page.top, 5000, "reached the very end of the page");
        assert_eq!(page.bottom, 6000, "everything was stitched");
        assert!(wheels.iter().all(|n| *n > 0), "never needed to go back: {wheels:?}");
        // 每步大約半個畫面，所以 5000 px 不會捲上百步。
        assert!(wheels.len() < 30, "{} steps", wheels.len());
    }

    #[test]
    fn small_steps_grow_until_about_half_a_viewport() {
        // 記事本這類一格只捲 20 px 的視窗。
        let mut page = Page::new(40_000, 1000, 20);
        let mut auto = AutoScroll::new();
        for _ in 0..4000 {
            match auto.next(page.observe()) {
                Action::Scroll(n) => page.wheel(n),
                Action::Wait => {}
                other => panic!("unexpected {other:?}"),
            }
            page.tick(Duration::from_millis(25));
            if auto.steps() >= 8 {
                break;
            }
        }
        assert_eq!(auto.notches(), MAX_NOTCHES, "20 px a notch needs the largest step");
    }

    #[test]
    fn waits_for_the_window_to_settle_before_judging_a_step() {
        let mut page = Page::new(6000, 1000, 100);
        let mut auto = AutoScroll::new();
        // 第一張畫面後先等 START_DELAY。
        assert_eq!(auto.next(page.observe()), Action::Wait);
        page.tick(START_DELAY);
        assert_eq!(auto.next(page.observe()), Action::Scroll(FIRST_NOTCHES));
        page.wheel(FIRST_NOTCHES);
        // 平滑捲動還在跑：畫面一直在變，就一直等。
        for _ in 0..20 {
            page.tick(Duration::from_millis(50));
            page.last_motion = page.clock;
            assert_eq!(auto.next(page.observe()), Action::Wait);
        }
        page.tick(SETTLE_QUIET);
        assert!(matches!(auto.next(page.observe()), Action::Scroll(_)));
    }

    #[test]
    fn a_window_that_never_moves_is_handed_back_instead_of_saved() {
        // 滾輪送不進去（例如滑鼠不在會捲的地方）：不能默默存一張沒捲的圖。
        let mut page = Page::new(6000, 1000, 0);
        let mut auto = AutoScroll::new();
        let (action, wheels) = run(&mut page, &mut auto, 20_000);
        assert_eq!(action, Action::Pause(Pause::NoMotion));
        assert_eq!(wheels.len(), END_STALLS as usize);
    }

    #[test]
    fn losing_the_stitched_content_scrolls_back_with_smaller_steps() {
        let mut page = Page::new(6000, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        assert_eq!(auto.next(page.observe()), Action::Scroll(3));
        page.wheel(3);
        page.connected = false; // 捲太快，跟上一格接不起來
        page.tick(STEP_TIMEOUT);
        assert_eq!(auto.next(page.observe()), Action::Scroll(-3), "go back the same way");
        page.wheel(-3);
        page.connected = true;
        page.tick(STEP_TIMEOUT);
        assert_eq!(auto.next(page.observe()), Action::Scroll(1), "then a smaller step");
    }

    #[test]
    fn repeatedly_losing_the_content_stops_auto_scroll() {
        let mut page = Page::new(6000, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        page.connected = false;
        let mut pauses = None;
        let mut sent = 0;
        for _ in 0..(MAX_LOST + 5) {
            match auto.next(page.observe()) {
                Action::Scroll(n) => {
                    sent += 1;
                    page.wheel(n);
                }
                Action::Pause(reason) => {
                    pauses = Some(reason);
                    break;
                }
                other => panic!("unexpected {other:?}"),
            }
            page.tick(STEP_TIMEOUT);
        }
        assert_eq!(pauses, Some(Pause::Lost));
        assert_eq!(sent, MAX_LOST + 1, "the first step, then one try back for each loss");
    }

    #[test]
    fn rows_awaiting_a_second_look_keep_scrolling_forward_in_small_steps() {
        let mut page = Page::new(6000, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        assert_eq!(auto.next(page.observe()), Action::Scroll(3));
        page.wheel(3);
        // 對上了，但剛拼進來的幾列跟這一格不一樣：往回捲只會讓它們離開畫面。
        page.connected = false;
        page.pending = true;
        page.tick(STEP_TIMEOUT);
        assert_eq!(auto.next(page.observe()), Action::Scroll(1), "a small step forward");
        page.wheel(1);
        page.connected = true;
        page.pending = false;
        page.tick(STEP_TIMEOUT);
        let Action::Scroll(next) = auto.next(page.observe()) else {
            panic!("keeps scrolling once the rows are confirmed");
        };
        assert!(next > 0);
        page.wheel(next);
        page.tick(STEP_TIMEOUT);
        // 又有一列待確認也不會累積到放棄：上一步確認後長出新內容就重新算。
        page.connected = false;
        page.pending = true;
        for _ in 0..MAX_LOST {
            let Action::Scroll(step) = auto.next(page.observe()) else {
                panic!("does not give up within MAX_LOST looks");
            };
            assert!(step > 0);
            page.wheel(step);
            page.tick(STEP_TIMEOUT);
        }
    }

    #[test]
    fn rows_awaiting_a_look_at_the_very_bottom_step_back_up_one_notch() {
        let mut page = Page::new(1300, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        assert_eq!(auto.next(page.observe()), Action::Scroll(3));
        page.wheel(3);
        page.tick(STEP_TIMEOUT);
        let Action::Scroll(next) = auto.next(page.observe()) else {
            panic!("expected another step");
        };
        page.wheel(next); // 已經到底，沒有動
        page.connected = false;
        page.pending = true;
        page.tick(STEP_TIMEOUT);
        assert_eq!(auto.next(page.observe()), Action::Scroll(-MIN_NOTCHES));
    }

    #[test]
    fn rows_that_never_confirm_still_stop_auto_scroll() {
        let mut page = Page::new(6000, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        page.connected = false;
        page.pending = true;
        let mut pauses = None;
        let mut sent = 0;
        for _ in 0..(MAX_LOST + 5) {
            match auto.next(page.observe()) {
                Action::Scroll(n) => {
                    assert!(n > 0, "never scrolls back while the view still matches");
                    sent += 1;
                    page.wheel(n);
                }
                Action::Pause(reason) => {
                    pauses = Some(reason);
                    break;
                }
                other => panic!("unexpected {other:?}"),
            }
            page.tick(STEP_TIMEOUT);
        }
        assert_eq!(pauses, Some(Pause::Lost));
        assert_eq!(sent, MAX_LOST + 1);
    }

    #[test]
    fn reaching_the_length_limit_finishes_at_once() {
        let mut page = Page::new(6000, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        let mut observation = page.observe();
        observation.limited = true;
        assert_eq!(auto.next(observation), Action::Finish);
    }

    #[test]
    fn nothing_happens_before_the_first_frame() {
        let page = Page::new(6000, 1000, 100);
        let mut auto = AutoScroll::new();
        let mut observation = page.observe();
        observation.has_frame = false;
        observation.now += Duration::from_secs(10);
        assert_eq!(auto.next(observation), Action::Wait);
    }
}
