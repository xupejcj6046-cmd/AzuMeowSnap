//! 自動捲動（12/25 接手 ShareX 的用法，12/26 第二次審查後改成試用、預設關）：
//! 由喵截自己往下捲，有新畫面證明真的捲到底才停下來存好；看不出是不是到底、
//! 到長度上限、捲太久或接不上都只停下來，交給使用者決定。這裡只決定
//! 「下一步做什麼」，不碰滑鼠、不碰畫面，所以可以單獨測試；真正送滾輪的是
//! scroll_capture。
use std::time::{Duration, Instant};

/// 選範圍畫面關掉後，先等來源視窗重畫好再開始捲。
pub const START_DELAY: Duration = Duration::from_millis(400);
/// 送出滾輪後至少等這麼久，再看畫面停了沒。
pub const SETTLE_AFTER_SEND: Duration = Duration::from_millis(300);
/// 畫面連續這麼久沒變，才算這一步捲完（平滑捲動還在跑時要等）。
pub const SETTLE_QUIET: Duration = Duration::from_millis(250);
/// 送出後畫面完全沒變：多等一下再算「沒動」，慢的程式、正在載入的
/// 網頁和還沒送到的畫面都有時間跟上（12/26 審查：太早判定到底）。
pub const NO_MOTION_WAIT: Duration = Duration::from_millis(800);
/// 一直有動畫的頁面不會「靜下來」，最多等這麼久就看結果。
pub const STEP_TIMEOUT: Duration = Duration::from_millis(2500);
/// 連續幾步都沒動、也沒長出新內容，就當作捲到底了。
pub const END_STALLS: u32 = 3;
/// 接不上畫面時往回捲再試的次數；超過就停下來交給使用者。
pub const MAX_LOST: u32 = 3;
/// 捲這麼多步還沒到底就停下來交給使用者（無限捲動的頁面），不自動存。
pub const MAX_STEPS: u32 = 400;
pub const MIN_NOTCHES: i32 = 1;
pub const MAX_NOTCHES: i32 = 20;
/// 第一步捲 3 格：瀏覽器約 300 px，記事本這類約 60 px，都還有很多重疊。
pub const FIRST_NOTCHES: i32 = 3;

/// 自動捲動停下來、改成手動捲的原因。（使用者動了滑鼠由送滾輪的那一邊判斷。）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pause {
    /// 送了幾次滾輪，畫面一次都沒動（視窗不吃滾輪，或整頁已經在框裡）。
    NoMotion,
    /// 往回捲好幾次都接不上已拼好的內容。
    Lost,
    /// 長圖到了長度上限，後面還沒截到。
    Limit,
    /// 捲了 MAX_STEPS 步還沒到底。
    TooLong,
    /// 看起來到底了，但送滾輪之後沒收到新畫面，分不出是到底還是擷取停了
    /// （12/26 第二次審查）：不自動存，讓使用者看預覽再決定。
    Unconfirmed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Wait,
    /// 滾輪格數；正數是往下（往頁尾），負數是往回捲。
    Scroll(i32),
    /// 確定捲到底：照一般「完成」存檔。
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
    /// 還有收到、但還沒拼完的畫面：這時的狀態是舊的，不能拿來判斷。
    pub backlog: bool,
    /// 距離畫面最後一次有變化多久。
    pub since_motion: Duration,
    /// 最後一張收到的畫面是什麼時候拍的（不管有沒有變）。送滾輪之後有新的
    /// 一張，才能證明畫面真的沒動，而不是擷取停了。
    pub last_frame_at: Option<Instant>,
    /// 長出新內容的次數（跟「沒捲到不存」用同一個數字）。
    pub segments: u32,
    /// 目前看到的那一格捲到哪裡（文件座標，不受裁掉固定邊影響）。
    pub viewport_top: i64,
    pub viewport_height: u32,
}

#[derive(Clone, Copy, Debug)]
struct Sent {
    at: Instant,
    notches: i32,
    segments: u32,
    top: i64,
}

#[derive(Debug)]
pub struct AutoScroll {
    notches: i32,
    first_frame_at: Option<Instant>,
    sent: Option<Sent>,
    stalls: u32,
    /// 這一串「沒動」裡，有幾步送滾輪之後根本沒收到新畫面。
    blind: u32,
    lost: u32,
    /// 捲到過最下面的位置。待確認的列只有捲到比這裡更下面、或真的長出新
    /// 內容，才算有進展；在頁底上下來回不算（12/26 第二次審查）。
    furthest: Option<i64>,
    /// 有幾列待確認、往前也沒進展的次數；跟「整個接不上」分開算。
    pending_looks: u32,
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
            blind: 0,
            lost: 0,
            furthest: None,
            pending_looks: 0,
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

    /// 滾輪真的全部送出去的時間：從這裡開始算等多久，不是從決定要捲的
    /// 那一刻（放游標、逐格檢查都要時間）。
    pub fn sent_at(&mut self, at: Instant) {
        if let Some(sent) = &mut self.sent {
            sent.at = sent.at.max(at);
        }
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
            // 不默默存成被截斷的圖：停下來，讓使用者選存或取消。
            return Action::Pause(Pause::Limit);
        }
        if o.backlog {
            return Action::Wait;
        }
        if let Some(sent) = self.sent {
            let elapsed = o.now.saturating_duration_since(sent.at);
            let moved_since_send = o.since_motion <= elapsed;
            let settled = if moved_since_send {
                elapsed >= SETTLE_AFTER_SEND && o.since_motion >= SETTLE_QUIET
            } else {
                elapsed >= NO_MOTION_WAIT
            };
            if !settled && elapsed < STEP_TIMEOUT {
                return Action::Wait;
            }
            self.sent = None;
            self.steps += 1;
            let moved = o.viewport_top - sent.top;
            let advanced = o.segments > sent.segments;
            let furthest = self.furthest.unwrap_or(sent.top);
            let beyond = o.viewport_top > furthest;
            self.furthest = Some(furthest.max(o.viewport_top));
            // 送完滾輪過一陣子還有拍到新畫面，才證明擷取還在跑。
            let seen = o
                .last_frame_at
                .is_some_and(|at| at >= sent.at + SETTLE_AFTER_SEND);
            if !o.connected {
                if o.pending {
                    // 往回捲會讓那幾列（都在剛拼進來的底部）離開畫面、永遠確認
                    // 不了（12/26 Edge 長網頁）：小步往下換個位置再看。捲到比
                    // 以前更下面、或長出新內容才重新算；往前捲不動（到底了）才
                    // 往上一小格，回到原本的頁底不算進展。
                    if advanced || beyond {
                        self.pending_looks = 0;
                        self.moved_once = true;
                    } else {
                        self.pending_looks += 1;
                    }
                    if self.pending_looks > MAX_LOST {
                        return Action::Pause(Pause::Lost);
                    }
                    self.notches = (self.notches / 2).max(MIN_NOTCHES);
                    let stuck = sent.notches > 0 && moved == 0;
                    let step = if stuck { -MIN_NOTCHES } else { self.notches };
                    return self.send(o, step);
                }
                // 一次捲太多，畫面跟已拼好的內容沒有重疊：照原路捲回去，
                // 之後改小步一點。
                self.lost += 1;
                if self.lost > MAX_LOST {
                    return Action::Pause(Pause::Lost);
                }
                if sent.notches > 0 {
                    self.notches = (sent.notches / 2).max(MIN_NOTCHES);
                    return self.send(o, -sent.notches);
                }
                return self.send(o, -self.notches.max(MIN_NOTCHES));
            }
            self.pending_looks = 0;
            if sent.notches > 0 {
                if advanced {
                    self.lost = 0;
                }
                if advanced || moved > 0 {
                    self.stalls = 0;
                    self.blind = 0;
                    self.moved_once = true;
                } else {
                    self.stalls += 1;
                    if !seen {
                        self.blind += 1;
                    }
                }
                if moved > 0 {
                    self.adapt(sent.notches, moved, o.viewport_height);
                }
                if self.stalls >= END_STALLS {
                    // 自動存檔的條件跟「完成」一樣要真的拼到新內容，而且每一步
                    // 都有新畫面證明沒動；少一樣就停下來交給使用者。
                    return if !self.moved_once || o.segments == 0 {
                        Action::Pause(Pause::NoMotion)
                    } else if self.blind > 0 {
                        Action::Pause(Pause::Unconfirmed)
                    } else {
                        Action::Finish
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
        if self.steps >= MAX_STEPS {
            return Action::Pause(if self.moved_once {
                Pause::TooLong
            } else {
                Pause::NoMotion
            });
        }
        self.furthest.get_or_insert(o.viewport_top);
        self.sent = Some(Sent {
            at: o.now,
            notches,
            segments: o.segments,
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
        segments: u32,
        connected: bool,
        pending: bool,
        last_motion: Duration,
        /// 桌面上一直有東西在動，擷取一直送新畫面；false 時只有頁面動才有。
        live: bool,
        last_frame: Duration,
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
                segments: 0,
                connected: true,
                pending: false,
                last_motion: Duration::ZERO,
                live: true,
                last_frame: Duration::ZERO,
            }
        }
        fn observe(&self) -> Observation {
            Observation {
                now: self.start + self.clock,
                has_frame: true,
                connected: self.connected,
                pending: self.pending,
                limited: false,
                backlog: false,
                since_motion: self.clock - self.last_motion,
                last_frame_at: Some(self.start + self.last_frame),
                segments: self.segments,
                viewport_top: self.top,
                viewport_height: self.viewport as u32,
            }
        }
        fn wheel(&mut self, notches: i32) {
            let next = (self.top + i64::from(notches) * self.per_notch)
                .clamp(0, self.page - self.viewport);
            if next != self.top {
                self.last_motion = self.clock;
                self.last_frame = self.clock;
            }
            self.top = next;
            if self.top + self.viewport > self.bottom {
                self.bottom = self.top + self.viewport;
                self.segments += 1;
            }
        }
        fn tick(&mut self, by: Duration) {
            self.clock += by;
            if self.live {
                self.last_frame = self.clock;
            }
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
    fn rows_that_never_confirm_without_progress_still_stop_auto_scroll() {
        // 一頁就放得下、捲不動，又一直有幾列確認不了：照樣會停。
        let mut page = Page::new(1000, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        page.connected = false;
        page.pending = true;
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
        assert_eq!(sent, MAX_LOST + 1);
    }

    #[test]
    fn reaching_the_length_limit_stops_and_lets_the_user_choose() {
        // 12/26 審查：到上限不能默默存成被截斷的圖。
        let mut page = Page::new(6000, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        let mut observation = page.observe();
        observation.limited = true;
        assert_eq!(auto.next(observation), Action::Pause(Pause::Limit));
    }

    #[test]
    fn an_endless_page_stops_after_max_steps_without_saving() {
        let mut page = Page::new(10_000_000, 1000, 100);
        let mut auto = AutoScroll::new();
        let (action, wheels) = run(&mut page, &mut auto, 2_000_000);
        assert_eq!(action, Action::Pause(Pause::TooLong));
        assert_eq!(wheels.len() as u32, MAX_STEPS);
    }

    #[test]
    fn a_slow_window_gets_time_before_a_step_counts_as_no_motion() {
        let mut page = Page::new(6000, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        assert_eq!(auto.next(page.observe()), Action::Scroll(FIRST_NOTCHES));
        // 送出後畫面一直沒變：NO_MOTION_WAIT 之前都只能等。
        page.tick(SETTLE_AFTER_SEND + SETTLE_QUIET);
        assert_eq!(auto.next(page.observe()), Action::Wait);
        page.tick(NO_MOTION_WAIT - SETTLE_AFTER_SEND - SETTLE_QUIET - Duration::from_millis(1));
        assert_eq!(auto.next(page.observe()), Action::Wait);
        // 晚到的捲動在這之後才出現，仍算這一步捲到了。
        page.wheel(FIRST_NOTCHES);
        page.tick(SETTLE_QUIET);
        let Action::Scroll(next) = auto.next(page.observe()) else {
            panic!("expected the next step");
        };
        assert!(next > 0);
        assert_eq!(auto.steps(), 1);
    }

    #[test]
    fn frames_still_waiting_to_be_stitched_hold_the_decision() {
        let mut page = Page::new(6000, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        assert_eq!(auto.next(page.observe()), Action::Scroll(FIRST_NOTCHES));
        page.tick(STEP_TIMEOUT * 4);
        let mut observation = page.observe();
        observation.backlog = true;
        assert_eq!(auto.next(observation), Action::Wait);
        assert_eq!(auto.steps(), 0);
    }

    #[test]
    fn rows_awaiting_a_look_while_moving_forward_never_give_up() {
        // 每一步都有往前、只是又留下幾列待確認：一直有進展就不算放棄。
        let mut page = Page::new(60_000, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        page.connected = false;
        page.pending = true;
        for _ in 0..(MAX_LOST * 4) {
            match auto.next(page.observe()) {
                Action::Scroll(n) => {
                    assert!(n > 0);
                    page.wheel(n);
                }
                other => panic!("unexpected {other:?}"),
            }
            page.tick(STEP_TIMEOUT);
        }
    }

    #[test]
    fn stepping_up_and_back_down_at_the_bottom_without_new_content_stops_soon() {
        // 12/26 第二次審查：頁底一直有幾列確認不了，往上退一格再回到原本的
        // 頁底不能當成進展，否則會上下來回捲到 400 步。
        let mut page = Page::new(1300, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        assert_eq!(auto.next(page.observe()), Action::Scroll(FIRST_NOTCHES));
        page.wheel(FIRST_NOTCHES);
        page.tick(STEP_TIMEOUT);
        page.connected = false;
        page.pending = true;
        let mut wheels = Vec::new();
        let action = loop {
            match auto.next(page.observe()) {
                Action::Scroll(n) => {
                    wheels.push(n);
                    page.wheel(n);
                }
                Action::Wait => {}
                other => break other,
            }
            page.tick(STEP_TIMEOUT);
            assert!(wheels.len() < 20, "kept going: {wheels:?}");
        };
        assert_eq!(action, Action::Pause(Pause::Lost));
        let back = wheels.iter().position(|n| *n < 0).expect("stepped back up");
        assert!(wheels[back..].iter().any(|n| *n > 0), "and came back down: {wheels:?}");
        assert!(wheels.len() as u32 <= MAX_LOST + 2, "{wheels:?}");
    }

    #[test]
    fn a_capture_that_stops_sending_frames_is_never_taken_for_the_end() {
        // 拼到一半，擷取來源停了：看到的一直是最後那張，不能當成捲到底存檔。
        let mut page = Page::new(20_000, 1000, 100);
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        for _ in 0..4 {
            match auto.next(page.observe()) {
                Action::Scroll(n) => page.wheel(n),
                other => panic!("unexpected {other:?}"),
            }
            page.tick(STEP_TIMEOUT);
        }
        assert!(page.segments > 0);
        let stale = page.observe();
        let mut later = Duration::ZERO;
        let action = loop {
            later += Duration::from_millis(100);
            let observation = Observation {
                now: stale.now + later,
                since_motion: stale.since_motion + later,
                ..stale
            };
            match auto.next(observation) {
                Action::Wait | Action::Scroll(_) => {}
                other => break other,
            }
            assert!(later < Duration::from_secs(60), "never decided");
        };
        assert_eq!(action, Action::Pause(Pause::Unconfirmed));
    }

    #[test]
    fn on_a_quiet_screen_the_end_is_left_to_the_user() {
        // 桌面沒別的東西在動：到底之後送滾輪不會有新畫面，證明不了是到底。
        let mut page = Page::new(6000, 1000, 100);
        page.live = false;
        let mut auto = AutoScroll::new();
        let (action, _) = run(&mut page, &mut auto, 20_000);
        assert_eq!(action, Action::Pause(Pause::Unconfirmed));
        assert_eq!(page.top, 5000, "it did reach the end first");
    }

    #[test]
    fn moving_without_stitching_anything_new_is_never_saved_automatically() {
        // 12/26 審查（Claude 12）：畫面有動、卻沒拼到新內容時，跟「完成」一樣不存。
        let mut page = Page::new(6000, 1000, 100);
        page.bottom = page.page; // 下面早就看過了：怎麼捲都長不出新的列
        let mut auto = AutoScroll::new();
        let (action, wheels) = run(&mut page, &mut auto, 20_000);
        assert!(wheels.len() as u32 > END_STALLS, "it did move: {wheels:?}");
        assert_eq!(page.segments, 0);
        assert_eq!(action, Action::Pause(Pause::NoMotion));
    }

    #[test]
    fn a_step_is_timed_from_when_the_wheel_actually_went_out() {
        let mut page = Page::new(6000, 1000, 100);
        page.live = false;
        let mut auto = AutoScroll::new();
        warm(&mut page, &mut auto);
        assert_eq!(auto.next(page.observe()), Action::Scroll(FIRST_NOTCHES));
        // 放游標、逐格檢查花了 1 秒，滾輪這時才送完。
        page.tick(Duration::from_secs(1));
        auto.sent_at(page.start + page.clock);
        page.tick(NO_MOTION_WAIT - Duration::from_millis(1));
        assert_eq!(auto.next(page.observe()), Action::Wait, "judged before the wait from the send");
        assert_eq!(auto.steps(), 0);
        page.tick(Duration::from_millis(1));
        assert!(matches!(auto.next(page.observe()), Action::Scroll(_)));
        assert_eq!(auto.steps(), 1);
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
