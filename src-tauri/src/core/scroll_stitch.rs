//! 捲動截圖的拼接器（2027-01-01 重寫，取代 `scroll_document` 在擷取流程裡的位置）。
//!
//! 舊的拼接器要求「整列像素」一起移動才算數：畫面裡只要有不跟著捲的東西
//! （左側固定選單、右下角浮動按鈕、轉圈動畫、滑鼠停留變色），每一張都會被判成
//! 對不上，長圖永遠不會變長。這裡改成：
//!
//! 1. 把畫面切成最多 16 個直欄，每欄每列算一個指紋；只拿「跟上一張同位置不一樣」的
//!    列去投票，票數最多的位移就是這次捲了多少。不動的區塊不投票，所以不會拖累。
//! 2. 同一個螢幕位置沒變、又跟位移對不起來的像素，記成「浮在上面的東西」。
//!    這些像素不拿來當內容；等那一列捲到沒被擋住的位置，再補上真正的內容。
//! 3. 一個像素要被兩張畫面看到一樣才算確定，之後不再被改（畫到一半的畫面、
//!    滑鼠停留變色不會蓋掉已確定的內容）。
//!
//! 找不到可信的位移就回報 `Unmatched`，文件和目前位置都不動。

use std::collections::{BTreeSet, HashMap};

use anyhow::{bail, Result};
use image::RgbaImage;

use super::scroll_document::{ScrollUpdate, MAX_SCROLL_HEIGHT, MAX_SCROLL_PIXELS, MAX_SCROLL_WIDTH};

/// 直欄最多幾條；窄的框會少一點，每條至少約 24 px 才分得出內容。
const BANDS: usize = 16;
const MIN_BAND_WIDTH: u32 = 24;
/// 一個直行要看過幾次跟著位移走的點，才算會捲的內容。
const COLUMN_MOVES: u8 = 3;
/// 同一個指紋在上一張的同一欄出現超過這麼多次，就不拿來投票（格線、空白列）。
const MAX_REPEATS: usize = 8;
const CONFIRMED: u16 = 0x8000;
const SOURCE_MASK: u16 = 0x7FFF;
const MAX_PREVIEW_REGION_PIXELS: u64 = 4 * 1024 * 1024;

struct Row {
    pixels: Vec<u8>,
    /// 每個像素是從畫面第幾列抄來的；最高位表示已經被第二張畫面確認。
    /// 一直留著：浮動物件常常晚幾張才認出來，存檔時要回頭查當初抄的位置。
    source: Vec<u16>,
    /// 整列都是從畫面同一列抄來（或最後一次在那一列看到）的話，記那一列，
    /// 查缺口時不用逐個像素看。
    uniform: Option<u16>,
    /// 還沒確認的像素被看到不一樣的樣子時，先記在這裡；再看到一次一樣的才換掉。
    candidate: Option<Vec<u8>>,
    /// 加進來的時候，跟上一張同一個螢幕位置一模一樣的像素（頁面捲了它卻沒變：
    /// 可能是浮動物件，也可能是還沒重畫的舊畫面）。這種像素第一次看到不一樣的
    /// 就直接換掉，不用等第二次。
    weak: Option<Vec<bool>>,
    /// 每一欄的指紋和整段同色時的顏色，重新定位時才算；像素被改就清掉。
    prints: Option<Box<[(u64, Option<[u8; 4]>); BANDS]>>,
}

/// 每一欄每一列的指紋。`None` 表示這一段整條同色、而且跟上面那一列同一個顏色
/// （一片空白的中間，沒有可比對的內容）；同色但跟上一列顏色不同的那一列有指紋，
/// 色帶、漸層這種左右一致的內容才量得到位移。
struct Prints {
    rows: Vec<[Option<u64>; BANDS]>,
}

pub struct ScrollStitcher {
    width: u32,
    frame_height: u32,
    /// 第 0 列以下（含）的內容，往下長。
    down: Vec<Row>,
    /// 第 -1 列以上的內容，往上長（`up[0]` 是第 -1 列）。
    up: Vec<Row>,
    viewport_top: i64,
    previous: Option<RgbaImage>,
    previous_prints: Option<Prints>,
    /// 螢幕上每個像素是不是「浮在上面、不跟著捲」。
    overlay: Vec<bool>,
    overlay_rows: Vec<bool>,
    overlay_version: u32,
    frames: u64,
    added_rows: u64,
    bands: usize,
    band_edges: [usize; BANDS + 1],
    /// 文件最上面、最下面那一段是哪一張畫面拍的（位置、畫面）。那兩段裡被固定
    /// 介面擋住的地方照那一張的樣子輸出：頁首、側欄在最上面出現一次，頁尾、
    /// 浮動按鈕在最下面出現一次。
    top_frame: Option<(i64, RgbaImage)>,
    bottom_frame: Option<(i64, RgbaImage)>,
    /// 還有「捲回去就看得到、現在只能用旁邊顏色補」的像素的列。
    unresolved: BTreeSet<i64>,
    /// 每一個直行（x）是不是有一半以上的高度沒被擋住。整行幾乎都被擋住的是
    /// 固定側欄那種刻意不收的介面，底下本來就看不到，不算缺口。
    column_open: Vec<bool>,
    column_version: u32,
    unresolved_version: u32,
    /// 每一個直行（x）看過幾次「這個點原地變了、而且跟著位移走」。一次都沒有的
    /// 直行是不跟著捲的（固定背景、側欄），或一直是同一個顏色的留白。
    column_moves: Vec<u8>,
    /// 曾經跟著位移走的直欄（位元遮罩）。有了之後，到文件裡找位置只用這些直欄。
    band_live: u32,
    /// 不跟著捲、而且屬於「鋪滿視窗的固定背景」的直行：會捲的內容左右兩邊都有
    /// 不動又有花紋的東西（背景圖）時才有。只有一邊（側欄）或沒有花紋（留白）的
    /// 不算，照原本的方式處理。
    backdrop: Vec<bool>,
    column_plain: Vec<bool>,
    /// 每個直行連續幾次「頁面捲了、它整條沒變」。
    column_still: Vec<u8>,
    /// 固定在畫面上緣、下緣的列（頁首到第幾列為止、頁尾從第幾列開始）。
    fixed_top: usize,
    fixed_bottom: usize,
    /// 已經存好的像素每被改一次就加一（預覽要重畫）。
    content_revision: u64,
}

impl Row {
    /// 這一列加進來時大半都跟上一張同一個位置一樣：很可能是還沒重畫的舊畫面。
    fn mostly_weak(&self) -> bool {
        self.weak
            .as_ref()
            .is_some_and(|weak| weak.iter().filter(|&&flag| flag).count() * 4 >= weak.len() * 3)
    }
}

fn within_limits(width: u32, height: u32) -> bool {
    height <= MAX_SCROLL_HEIGHT && u64::from(width) * u64::from(height) <= MAX_SCROLL_PIXELS
}

impl ScrollStitcher {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        if width < 16 || height < 32 {
            bail!("The scrolling capture region is too small");
        }
        if width > MAX_SCROLL_WIDTH || !within_limits(width, height) || height > u32::from(SOURCE_MASK) {
            bail!("The scrolling capture region exceeds the image limit");
        }
        let bands = ((width / MIN_BAND_WIDTH) as usize).clamp(1, BANDS);
        let mut band_edges = [width as usize; BANDS + 1];
        for (index, edge) in band_edges.iter_mut().enumerate().take(bands + 1) {
            *edge = width as usize * index / bands;
        }
        Ok(Self {
            width,
            frame_height: height,
            down: Vec::new(),
            up: Vec::new(),
            viewport_top: 0,
            previous: None,
            previous_prints: None,
            overlay: vec![false; width as usize * height as usize],
            overlay_rows: vec![false; height as usize],
            overlay_version: 0,
            frames: 0,
            added_rows: 0,
            bands,
            band_edges,
            top_frame: None,
            bottom_frame: None,
            unresolved: BTreeSet::new(),
            column_open: vec![true; width as usize],
            column_version: 0,
            unresolved_version: 0,
            column_moves: vec![0; width as usize],
            band_live: 0,
            backdrop: vec![false; width as usize],
            column_plain: vec![false; width as usize],
            column_still: vec![0; width as usize],
            fixed_top: 0,
            fixed_bottom: height as usize,
            content_revision: 0,
        })
    }

    pub fn push(&mut self, frame: RgbaImage) -> Result<ScrollUpdate> {
        if frame.dimensions() != (self.width, self.frame_height) {
            bail!("The scrolling capture frame dimensions changed");
        }
        self.frames = self.frames.saturating_add(1);
        let Some(previous) = self.previous.take() else {
            self.append_rows(&frame, 0, None);
            self.top_frame = Some((0, frame.clone()));
            self.bottom_frame = Some((0, frame.clone()));
            self.previous_prints = Some(self.prints(&frame));
            self.previous = Some(frame);
            return Ok(ScrollUpdate::Started);
        };
        if previous == frame {
            // 停著不動的畫面：只用來確認還沒確認的像素。
            self.observe(&frame, self.viewport_top, None);
            self.track_unresolved(self.viewport_top);
            self.previous = Some(previous);
            return Ok(ScrollUpdate::Unchanged);
        }
        let prints = self.prints(&frame);
        let previous_prints = self.previous_prints.take().expect("prints follow frames");
        let mut motion = self.displacement(&prints, &previous_prints, &frame, &previous);
        if matches!(motion, Motion::Still) && self.mostly_replaced(&frame, &previous) {
            motion = Motion::Unknown;
        }
        // 只有「上一張加進來時可能沒畫完」的那幾列不一樣、其他一模一樣：同一個位置
        // 把畫面畫完了，再大片也是修正，不是跟丟。
        if matches!(motion, Motion::Unknown) && self.only_unpainted_rows_differ(&frame, &previous) {
            motion = Motion::Still;
        }
        // 位移有解釋不了的地方時，再到整份文件裡對一次：排版重複的頁面跳回拍過的
        // 地方，跟上一張比會像是只捲了一點點；文件裡有明顯更吻合的位置就用那個。
        if let Motion::Moved(delta, unexplained) = motion {
            if unexplained > 8 {
                let expected = self.viewport_top + delta;
                if let Some((position, missed)) = self.relocate(&prints).filter(|found| found.0 != expected) {
                    let usable = self.usable_cells(&prints);
                    let (matched, eligible, _) = self.document_match(&usable, expected);
                    if missed * 2 + 8 < eligible - matched {
                        motion = Motion::Jump(position);
                    }
                }
            }
        }
        match motion {
            Motion::Moved(delta, _) => {
                let position = self.viewport_top + delta;
                let height = i64::from(self.frame_height);
                let new_top = self.top().min(position);
                let new_bottom = self.bottom().max(position + height);
                if !within_limits(self.width, (new_bottom - new_top) as u32) {
                    self.previous = Some(previous);
                    self.previous_prints = Some(previous_prints);
                    return Ok(ScrollUpdate::LimitReached);
                }
                let overlay_before = self.overlay_version;
                self.learn_overlay(&frame, &previous, &prints, &previous_prints, delta);
                // 哪些地方算浮動物件變了，輸出的圖也會跟著變：預覽要重畫。
                self.content_revision += u64::from(self.overlay_version != overlay_before);
                self.observe(&frame, position, Some(&previous));
                let (added_top, added_bottom) = self.append_rows(&frame, position, Some(&previous));
                let left = self.viewport_top;
                self.viewport_top = position;
                if added_top != 0 {
                    self.top_frame = Some((position, frame.clone()));
                }
                if added_bottom != 0 {
                    self.bottom_frame = Some((position, frame.clone()));
                }
                self.track_unresolved(left);
                self.previous = Some(frame);
                self.previous_prints = Some(prints);
                self.added_rows += u64::from(added_top) + u64::from(added_bottom);
                Ok(if added_top != 0 || added_bottom != 0 {
                    ScrollUpdate::Extended {
                        top: added_top,
                        bottom: added_bottom,
                    }
                } else {
                    ScrollUpdate::Located
                })
            }
            Motion::Still => {
                // 只有一小塊在原地變（動畫、滑鼠停留）：位置沒變。
                self.observe(&frame, self.viewport_top, None);
                self.track_unresolved(self.viewport_top);
                self.previous = Some(frame);
                self.previous_prints = Some(prints);
                Ok(ScrollUpdate::Unchanged)
            }
            Motion::Unknown | Motion::Jump(_) => {
                // 跟上一張接不上（一次跳超過一個畫面）：在整份文件裡找這一張的位置。
                let height = i64::from(self.frame_height);
                let found = match motion {
                    Motion::Jump(position) => Some(position),
                    // 找到的是現在這個位置：那是「原地但換了一大片」，剛才已經判定不可信。
                    _ => self.relocate(&prints).map(|found| found.0).filter(|&position| position != self.viewport_top),
                };
                let fits = found.is_some_and(|position| {
                    let new_top = self.top().min(position);
                    let new_bottom = self.bottom().max(position + height);
                    within_limits(self.width, (new_bottom - new_top) as u32)
                });
                let Some(position) = found.filter(|_| fits) else {
                    self.previous = Some(previous);
                    self.previous_prints = Some(previous_prints);
                    // 位置找到了、只是再長就超過上限：是「滿了」，不是「接不上」。
                    return Ok(if found.is_some() {
                        ScrollUpdate::LimitReached
                    } else {
                        ScrollUpdate::Unmatched
                    });
                };
                // 這一張和上一張不是同一段連續的捲動，不拿來學浮動物件。
                self.observe(&frame, position, None);
                let (added_top, added_bottom) = self.append_rows(&frame, position, None);
                let left = self.viewport_top;
                self.viewport_top = position;
                if added_top != 0 {
                    self.top_frame = Some((position, frame.clone()));
                }
                if added_bottom != 0 {
                    self.bottom_frame = Some((position, frame.clone()));
                }
                self.track_unresolved(left);
                self.previous = Some(frame);
                self.previous_prints = Some(prints);
                self.added_rows += u64::from(added_top) + u64::from(added_bottom);
                Ok(if added_top != 0 || added_bottom != 0 {
                    ScrollUpdate::Extended {
                        top: added_top,
                        bottom: added_bottom,
                    }
                } else {
                    ScrollUpdate::Located
                })
            }
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, (self.bottom() - self.top()) as u32)
    }

    pub fn frame_count(&self) -> u64 {
        self.frames
    }

    /// 第一張畫面之後又拼上去多少列新內容。
    pub fn added_rows(&self) -> u64 {
        self.added_rows
    }

    pub fn origin(&self) -> i64 {
        self.top()
    }

    /// 已經存好的像素被改寫過幾次。文件沒長、位置沒變時，預覽靠它知道要重畫。
    pub fn content_revision(&self) -> u64 {
        self.content_revision
    }

    /// 有沒有「內容被浮動物件擋著、還沒看到就離開畫面」的缺口：存檔時只能用
    /// 旁邊的顏色補，捲回去讓它露出來就會補齊。文件最上面、最下面那一個畫面裡
    /// 的固定介面照螢幕上的樣子留著，不算缺口。
    pub fn has_unresolved_patches(&self) -> bool {
        self.unresolved.iter().any(|&y| self.edge_frame(y).is_none())
    }

    /// 目前畫面在輸出圖裡的位置（頂端、高度）。
    pub fn viewport(&self) -> (u32, u32) {
        if self.down.is_empty() {
            return (0, 0);
        }
        ((self.viewport_top - self.top()) as u32, self.frame_height)
    }

    pub fn image(&self) -> Option<RgbaImage> {
        if self.down.is_empty() {
            return None;
        }
        let stride = self.width as usize * 4;
        let (top, bottom) = (self.top(), self.bottom());
        let mut data = vec![0; stride * (bottom - top) as usize];
        for (y, out) in (top..bottom).zip(data.chunks_exact_mut(stride)) {
            self.render_row(y, out);
        }
        RgbaImage::from_raw(self.width, (bottom - top) as u32, data)
    }

    /// 預覽用的一小塊。跟 `image` 走同一條補像素的路，預覽看到什麼、存出來就是什麼。
    pub fn preview_region(&self, x: u32, y: u32, width: u32, height: u32) -> Option<RgbaImage> {
        let (full_width, full_height) = self.dimensions();
        if width == 0
            || height == 0
            || x >= full_width
            || y >= full_height
            || u64::from(width) * u64::from(height) > MAX_PREVIEW_REGION_PIXELS
        {
            return None;
        }
        let width = width.min(full_width - x);
        let height = height.min(full_height - y);
        let mut data = Vec::with_capacity(width as usize * height as usize * 4);
        let mut line = vec![0; self.width as usize * 4];
        let first = self.top() + i64::from(y);
        for row in first..first + i64::from(height) {
            self.render_row(row, &mut line);
            data.extend_from_slice(&line[x as usize * 4..(x + width) as usize * 4]);
        }
        RgbaImage::from_raw(width, height, data)
    }

    /// 輸出圖的一整列：存的像素，加上被浮動物件擋住、始終沒看到的地方怎麼補。
    fn render_row(&self, y: i64, out: &mut [u8]) {
        let row = self.row(y);
        out.copy_from_slice(&row.pixels);
        let width = self.width as usize;
        let height = i64::from(self.frame_height);
        let dirty = |x: usize| self.pixel_dirty(row, x);
        let moving = |x: usize| !self.backdrop[x];
        let copy = |out: &mut [u8], frame: &RgbaImage, screen: usize, wanted: &dyn Fn(usize) -> bool| {
            let source = screen * width * 4;
            for x in (0..width).filter(|&x| wanted(x)) {
                out[x * 4..x * 4 + 4].copy_from_slice(&frame.as_raw()[source + x * 4..source + x * 4 + 4]);
            }
        };
        // 不跟著捲的直行（固定的背景、側欄）。最上面那個畫面照螢幕上的樣子（到頁尾
        // 之前），最下面那個畫面也是（頁首以下）；中間把畫面上頁首和頁尾之間那一段
        // 來回往下鋪，背景是連續的，頁首、頁尾不會一格一格印在中間。
        let within = |edge: &Option<(i64, RgbaImage)>| {
            edge.as_ref().map(|edge| y - edge.0).filter(|screen| (0..height).contains(screen))
        };
        let in_top = within(&self.top_frame).filter(|&screen| (screen as usize) < self.fixed_bottom);
        let in_bottom = within(&self.bottom_frame).filter(|&screen| screen as usize >= self.fixed_top);
        let body = self.fixed_bottom.saturating_sub(self.fixed_top) as i64;
        if let (Some(screen), Some((_, frame))) = (in_top, self.top_frame.as_ref()) {
            copy(out, frame, screen as usize, &|x| !moving(x));
        } else if let (Some(screen), Some((_, frame))) = (in_bottom, self.bottom_frame.as_ref()) {
            copy(out, frame, screen as usize, &|x| !moving(x));
        } else if let (Some((anchor, latest)), true) = (self.top_frame.as_ref(), body > 0) {
            // 用最上面那一張來鋪：它只有文件往上長的時候才會換，圖不會自己變。
            // 來回鋪（到底了往回走），接縫兩邊是同一列，看不出斷線。
            let step = (y - anchor - self.fixed_top as i64).rem_euclid(body * 2);
            let offset = if step < body { step } else { body * 2 - 1 - step };
            copy(out, latest, self.fixed_top + offset as usize, &|x| !moving(x));
        }
        // 會捲的直行。文件最下面、最上面那一個畫面裡被擋住的地方照當時螢幕上的樣子
        // （固定頁首在最上面出現一次，固定頁尾和浮動按鈕在最下面出現一次）。
        let patch = |x: usize| moving(x) && dirty(x);
        if !(0..width).any(patch) {
            return;
        }
        if let Some((position, frame)) = self.edge_frame(y) {
            copy(out, frame, (y - position) as usize, &patch);
            return;
        }
        // 中間的列：被擋住、始終沒看到的像素，用同一列旁邊看得到的內容顏色補。
        let clean = |x: usize| moving(x) && !dirty(x);
        let mut x = 0;
        while x < width {
            if !patch(x) {
                x += 1;
                continue;
            }
            let run_start = x;
            while x < width && patch(x) {
                x += 1;
            }
            let fill_from = (0..run_start).rev().find(|&at| clean(at)).or_else(|| (x..width).find(|&at| clean(at)));
            if let Some(from) = fill_from {
                let color: [u8; 4] = out[from * 4..from * 4 + 4].try_into().unwrap();
                for pixel in out[run_start * 4..x * 4].chunks_exact_mut(4) {
                    pixel.copy_from_slice(&color);
                }
            }
        }
    }

    /// 第 `y` 列屬於文件最上面或最下面那一個畫面的話，回傳那一張和它的位置。
    /// 兩張都蓋到的列（捲的距離比畫面短）：在最上面那一張的上半部就歸它
    /// （固定頁首），不然歸最下面那一張（固定頁尾、浮動按鈕）。
    fn edge_frame(&self, y: i64) -> Option<(i64, &RgbaImage)> {
        let height = i64::from(self.frame_height);
        let covers = |edge: &&(i64, RgbaImage)| (edge.0..edge.0 + height).contains(&y);
        let top = self.top_frame.as_ref().filter(covers);
        let bottom = self.bottom_frame.as_ref().filter(covers);
        let chosen = match (top, bottom) {
            (Some(top), Some(_)) if (y - top.0) * 2 < height => Some(top),
            (top, bottom) => bottom.or(top),
        };
        chosen.map(|(position, frame)| (*position, frame))
    }

    /// 這一列有沒有「還補得回來」的缺口。
    fn row_unresolved(&self, y: i64) -> bool {
        let row = self.row(y);
        if row.uniform.is_some_and(|from| !self.overlay_rows[usize::from(from & SOURCE_MASK)]) {
            return false;
        }
        (0..self.width as usize).any(|x| self.column_open[x] && self.pixel_dirty(row, x))
    }

    /// 畫面位置或內容變了之後，重新看一次剛離開的畫面、現在的畫面和原本記著的列。
    fn track_unresolved(&mut self, left: i64) {
        let width = self.width as usize;
        let height = self.frame_height as usize;
        if self.column_version != self.overlay_version {
            self.column_version = self.overlay_version;
            let mut covered = vec![0_usize; width];
            for y in (0..height).filter(|&y| self.overlay_rows[y]) {
                for (count, &flag) in covered.iter_mut().zip(&self.overlay[y * width..(y + 1) * width]) {
                    *count += usize::from(flag);
                }
            }
            for (x, (open, count)) in self.column_open.iter_mut().zip(covered).enumerate() {
                *open = count * 2 <= height && !self.backdrop[x];
            }
        }
        let (top, bottom) = (self.top(), self.bottom());
        let height = height as i64;
        // 浮動物件的判定變了：以前加進來、早就離開畫面的列也可能變成缺口（或不再
        // 是），整份重看一次。大部分的列整列來源一致，一列只要查一格。
        let rescan = self.unresolved_version != self.overlay_version;
        self.unresolved_version = self.overlay_version;
        let mut rows: Vec<i64> = if rescan {
            self.unresolved.clear();
            (top..bottom).collect()
        } else {
            (left..left + height)
                .chain(self.viewport_top..self.viewport_top + height)
                .filter(|y| (top..bottom).contains(y))
                .collect()
        };
        rows.extend(self.unresolved.iter().take(512).copied());
        for y in rows {
            if self.row_unresolved(y) {
                self.unresolved.insert(y);
            } else {
                self.unresolved.remove(&y);
            }
        }
    }

    fn top(&self) -> i64 {
        -(self.up.len() as i64)
    }

    fn bottom(&self) -> i64 {
        self.down.len() as i64
    }

    fn row(&self, y: i64) -> &Row {
        if y >= 0 {
            &self.down[y as usize]
        } else {
            &self.up[(-y - 1) as usize]
        }
    }

    fn pixel_dirty(&self, row: &Row, x: usize) -> bool {
        let from = usize::from(row.source[x] & SOURCE_MASK);
        self.overlay[from * self.width as usize + x]
    }

    fn prints(&self, frame: &RgbaImage) -> Prints {
        let stride = self.width as usize * 4;
        // 上一列在這一欄是不是整條同色、是什麼顏色。畫面第一列不知道上面是什麼，
        // 同色就先當成空白的中間。
        let mut above: [Option<[u8; 4]>; BANDS] = [None; BANDS];
        let mut first_row = true;
        let rows = frame
            .as_raw()
            .chunks_exact(stride)
            .map(|row| {
                let mut keys = [None; BANDS];
                for band in 0..self.bands {
                    let (hash, flat) = band_print(row, self.band_edges[band], self.band_edges[band + 1]);
                    keys[band] = match flat {
                        Some(color) if first_row || above[band] == Some(color) => None,
                        _ => Some(hash),
                    };
                    above[band] = flat;
                }
                first_row = false;
                keys
            })
            .collect();
        Prints { rows }
    }

    fn only_unpainted_rows_differ(&self, frame: &RgbaImage, previous: &RgbaImage) -> bool {
        let stride = self.width as usize * 4;
        let (top, bottom) = (self.top(), self.bottom());
        frame
            .as_raw()
            .chunks_exact(stride)
            .zip(previous.as_raw().chunks_exact(stride))
            .enumerate()
            .all(|(screen, (now, before))| {
                let y = self.viewport_top + screen as i64;
                now == before || ((top..bottom).contains(&y) && self.row(y).mostly_weak())
            })
    }

    /// 整列幾乎都換掉的列加起來超過四分之一個畫面：蓋上來一大片別的東西，不是
    /// 標題列那種薄薄一條在重畫，不能當成「原地沒動」。直接比像素，空白換成別的
    /// 底色也算。
    fn mostly_replaced(&self, frame: &RgbaImage, previous: &RgbaImage) -> bool {
        let stride = self.width as usize * 4;
        let (top, bottom) = (self.top(), self.bottom());
        let rows = frame
            .as_raw()
            .chunks_exact(stride)
            .zip(previous.as_raw().chunks_exact(stride))
            .enumerate()
            // 上一張加進來時就可能是沒畫完的舊畫面的列不算：那正是等著被修正的。
            .filter(|&(screen, _)| {
                let y = self.viewport_top + screen as i64;
                !((top..bottom).contains(&y) && self.row(y).mostly_weak())
            })
            .filter(|(_, (now, before))| {
                now != before && {
                    let differing = (0..self.bands)
                        .filter(|&band| {
                            let span = self.band_edges[band] * 4..self.band_edges[band + 1] * 4;
                            now[span.clone()] != before[span]
                        })
                        .count();
                    differing * 4 >= self.bands * 3
                }
            })
            .count();
        rows * 4 > self.frame_height as usize
    }

    /// 哪些直欄裡有「整條都沒變、又有花紋」的直行（位元遮罩）：不動的背景。
    fn partly_still_bands(&self, frame: &RgbaImage, before: &RgbaImage) -> u32 {
        let width = self.width as usize;
        let stride = width * 4;
        let mut touched = vec![false; width];
        for (now, stayed) in frame.as_raw().chunks_exact(stride).zip(before.as_raw().chunks_exact(stride)) {
            if now == stayed {
                continue;
            }
            for (x, flag) in touched.iter_mut().enumerate() {
                *flag |= now[x * 4..x * 4 + 4] != stayed[x * 4..x * 4 + 4];
            }
        }
        // 有花紋：上下顏色不同的地方超過十分之一（留白、純色不算）。
        let height = self.frame_height as usize;
        let textured = |x: usize| {
            let pixel = |y: usize| &frame.as_raw()[y * stride + x * 4..y * stride + x * 4 + 4];
            (1..height).filter(|&y| pixel(y) != pixel(y - 1)).count() * 10 >= height
        };
        let mut mask = 0;
        for band in 0..self.bands {
            let still = (self.band_edges[band]..self.band_edges[band + 1])
                .filter(|&x| !touched[x] && textured(x))
                .count();
            mask |= u32::from(still >= 4) << band;
        }
        mask
    }

    /// 這條直欄裡原地變了的點，是不是大多（六成以上）照這個位移跟著走。
    fn band_follows(&self, frame: &RgbaImage, before: &RgbaImage, band: usize, delta: i64) -> bool {
        let stride = self.width as usize * 4;
        let span = self.band_edges[band] * 4..self.band_edges[band + 1] * 4;
        let height = i64::from(self.frame_height);
        let (mut changed, mut followed) = (0_usize, 0_usize);
        for y in 0.max(-delta)..height.min(height - delta) {
            let now = &frame.as_raw()[y as usize * stride..][span.clone()];
            let stayed = &before.as_raw()[y as usize * stride..][span.clone()];
            if now == stayed {
                continue;
            }
            let moved = &before.as_raw()[(y + delta) as usize * stride..][span.clone()];
            for ((now, stayed), moved) in now.chunks_exact(4).zip(stayed.chunks_exact(4)).zip(moved.chunks_exact(4)) {
                if now != stayed {
                    changed += 1;
                    followed += usize::from(now == moved);
                }
            }
        }
        followed > 0 && followed * 10 >= changed * 6
    }

    /// 照這個位移，真的有點跟著走（原地變了，而且等於上一張位移後的那一點）的
    /// 範圍夠不夠大：左右跨到框的 5/16 寬以上（而且裡面至少 3/16 寬的直行有點在
    /// 走），上下跨到重疊部分的 5/16 高以上，旁邊還要有不動、有花紋的背景。
    fn moves_a_large_area(&self, frame: &RgbaImage, before: &RgbaImage, delta: i64) -> bool {
        let width = self.width as usize;
        let stride = width * 4;
        let height = i64::from(self.frame_height);
        let rows = 0.max(-delta)..height.min(height - delta);
        let overlap = rows.clone().count();
        let mut hits = vec![0_u8; width];
        let mut moving_rows: Option<(i64, i64)> = None;
        let mut moving_count = 0_usize;
        let mut touched = vec![false; width];
        for y in rows {
            let now = &frame.as_raw()[y as usize * stride..(y as usize + 1) * stride];
            let stayed = &before.as_raw()[y as usize * stride..(y as usize + 1) * stride];
            if now == stayed {
                continue;
            }
            let moved = &before.as_raw()[(y + delta) as usize * stride..(y + delta + 1) as usize * stride];
            let mut in_row = 0;
            for (x, count) in hits.iter_mut().enumerate() {
                let at = x * 4..x * 4 + 4;
                if now[at.clone()] == stayed[at.clone()] {
                    continue;
                }
                touched[x] = true;
                if now[at.clone()] == moved[at] {
                    *count = count.saturating_add(1);
                    in_row += 1;
                }
            }
            if in_row >= 4 {
                moving_count += 1;
                moving_rows = Some((moving_rows.map_or(y, |span| span.0), y));
            }
        }
        let moving = |count: &u8| *count >= 2;
        let columns = hits.iter().filter(|count| moving(count)).count();
        let across = match (hits.iter().position(moving), hits.iter().rposition(moving)) {
            (Some(first), Some(last)) => last - first + 1,
            _ => 0,
        };
        // 上下的範圍要扣掉中間「原地沒變、又跟這個位移對不起來」的橫列，而且這種
        // 橫列不能超過在動的橫列的三分之一：兩條分開的橫條一起跑、中間隔著一片
        // 沒動的內容，不算一整塊在動。
        let down = match (moving_rows, hits.iter().position(moving), hits.iter().rposition(moving)) {
            (Some((top, bottom)), Some(first), Some(last)) => {
                let span = first * 4..(last + 1) * 4;
                let is_stuck = |y: &i64| {
                    let now = &frame.as_raw()[*y as usize * stride..][span.clone()];
                    now == &before.as_raw()[*y as usize * stride..][span.clone()]
                        && now != &before.as_raw()[(*y + delta) as usize * stride..][span.clone()]
                };
                let stuck = (top..=bottom).filter(is_stuck).count();
                if stuck * 3 > moving_count {
                    return false;
                }
                // 在動的範圍左右要有「整條沒變、有花紋」的直行，合計至少框的 1/8 寬：
                // 這才是固定背景中間的內容欄。旁邊沒有背景的（全寬），在動的範圍要占
                // 重疊部分一半以上高（上下是高的固定頁首頁尾）；只占三分之一、上下
                // 都是沒動的內容，是頁面裡自己在跑的區塊，不算。
                let rows = self.frame_height as usize;
                let backdrop = (0..first)
                    .chain(last + 1..width)
                    .filter(|&x| {
                        let pixel = |y: usize| &frame.as_raw()[y * stride + x * 4..][..4];
                        !touched[x] && (1..rows).filter(|&y| pixel(y) != pixel(y - 1)).count() * 10 >= rows
                    })
                    .count();
                if backdrop * 8 < width && (bottom - top + 1) as usize * 2 < overlap {
                    return false;
                }
                (bottom - top + 1) as usize - stuck
            }
            _ => 0,
        };
        across * 16 >= width * 5 && columns * 16 >= width * 3 && down * 16 >= overlap * 5
    }

    /// 這一張相對上一張往下捲了幾列（負的是往上）。
    ///
    /// 先讓每一段有內容的橫條投票（它在上一張的哪裡出現過），挑出票數最多的幾個
    /// 位移；再看哪一個位移最能解釋「原地變了」的橫條。不動的東西原地沒變，
    /// 不列入要解釋的範圍，所以固定側欄再大也不會拖累。
    fn displacement(&self, current: &Prints, previous: &Prints, frame: &RgbaImage, before: &RgbaImage) -> Motion {
        let height = self.frame_height as usize;
        let mut votes = vec![0_u32; height * 2 + 1];
        let mut detailed = 0_usize;
        let mut changed: Vec<(usize, usize)> = Vec::new();
        for band in 0..self.bands {
            let mut known: HashMap<u64, Vec<u32>> = HashMap::new();
            for (y, keys) in previous.rows.iter().enumerate() {
                if let Some(key) = keys[band] {
                    known.entry(key).or_default().push(y as u32);
                }
            }
            for (y, keys) in current.rows.iter().enumerate() {
                let before = previous.rows[y][band];
                if keys[band].is_some() || before.is_some() {
                    detailed += 1;
                }
                if keys[band] != before {
                    changed.push((band, y));
                }
                let Some(key) = keys[band] else { continue };
                if let Some(places) = known.get(&key) {
                    if places.len() <= MAX_REPEATS {
                        for &place in places {
                            votes[place as usize + height - y] += 1;
                        }
                    }
                }
            }
        }
        if changed.is_empty() {
            return Motion::Still;
        }
        let minimum_overlap = (height / 10).max(16);
        let limit = (height - minimum_overlap) as i64;
        let delta_of = |index: usize| index as i64 - height as i64;
        let mut proposals: Vec<usize> = (0..votes.len())
            .filter(|&index| {
                let delta = delta_of(index);
                delta != 0 && delta.abs() <= limit && votes[index] != 0
            })
            .collect();
        proposals.sort_unstable_by_key(|&index| std::cmp::Reverse(votes[index]));
        proposals.truncate(12);
        // 原地沒變、有內容的橫條：頁面真的捲了的話，它們應該也跟著換掉才對。
        let unmoved: Vec<(usize, usize, u64)> = (0..height)
            .flat_map(|y| (0..self.bands).map(move |band| (band, y)))
            .filter_map(|(band, y)| {
                let key = current.rows[y][band]?;
                (previous.rows[y][band] == Some(key)).then_some((band, y, key))
            })
            .collect();
        // (解釋了幾段變動的橫條, 票數, 位移, 位移後還在畫面裡的變動橫條數, 幾條直欄同意)
        struct Candidate {
            delta: i64,
            explained: u32,
            eligible: u32,
            /// 同意這個位移的直欄（位元遮罩）。
            mask: u32,
            /// 每條直欄裡解釋不了的變動橫條數。
            missed: [u32; BANDS],
            /// 免算的直欄：不同意，但一半是不動的背景、變了的點又大多照這個位移走。
            excused: u32,
            /// 還解釋不了的橫條數（免算的直欄不算）。
            loose: u32,
        }
        let mut scored: Vec<Candidate> = proposals
            .into_iter()
            .map(|index| {
                let delta = delta_of(index);
                let mut by_band = [(0_u32, 0_u32); BANDS];
                for &(band, y) in &changed {
                    let from = y as i64 + delta;
                    if from < 0 || from >= height as i64 {
                        continue;
                    }
                    let now = current.rows[y][band];
                    let then = previous.rows[from as usize][band];
                    if now.is_none() && then.is_none() {
                        continue;
                    }
                    by_band[band].1 += 1;
                    by_band[band].0 += u32::from(now == then);
                }
                let mut mask = 0_u32;
                let mut missed = [0; BANDS];
                for (band, &(explained, eligible)) in by_band.iter().enumerate() {
                    mask |= u32::from(explained >= 3 && explained * 10 >= eligible * 4) << band;
                    missed[band] = eligible - explained;
                }
                Candidate {
                    delta,
                    explained: by_band.iter().map(|band| band.0).sum(),
                    eligible: by_band.iter().map(|band| band.1).sum(),
                    mask,
                    missed,
                    excused: 0,
                    loose: 0,
                }
            })
            .collect();
        // 先篩掉不夠格的：
        // - 太小的一塊自己在動（跑馬燈、動畫）不算整頁捲動；
        // - 只有一兩條直欄在動也不算：至少四分之一的直欄要各自同意這個位移；
        // - 有變動的橫條至少四成要解釋得了。整欄不動的背景沒有變動的橫條，不在
        //   裡面；一部分直行整條沒動、又不是留白的直欄（內容欄的邊緣，一半是不動
        //   的背景）整段指紋永遠對不上，也不算；其他有變動卻對不上的直欄照樣扣分；
        // - 原地沒變、又跟這個位移對不起來的橫條比它解釋的還多時（頁面大半沒動），
        //   跟著走的部分至少要有框的 5/16 寬：固定背景中間的內容欄可以，頁面裡
        //   自己在跑的橫幅、跑馬燈、窄窄一欄動態牆不行。
        let partly_still = self.partly_still_bands(frame, before);
        // 一半是不動背景的直欄，還要它變了的點大多照這個位移走，才免算；面板之間
        // 夾著固定花紋、面板自己整片換掉的直欄照樣扣分。
        for candidate in &mut scored {
            if candidate.explained < 12 || (candidate.mask.count_ones() as usize) < self.bands.div_ceil(4) {
                continue;
            }
            for band in 0..self.bands {
                let bit = 1 << band;
                if partly_still & bit != 0
                    && candidate.mask & bit == 0
                    && candidate.missed[band] > 0
                    && self.band_follows(frame, before, band, candidate.delta)
                {
                    candidate.excused |= bit;
                }
            }
        }
        scored.retain(|candidate| {
            let delta = candidate.delta;
            let judged = |band: &usize| candidate.excused & (1 << band) == 0;
            let missed: u32 = (0..BANDS).filter(judged).map(|band| candidate.missed[band]).sum();
            candidate.explained >= 12
                && u64::from(candidate.explained) * 50 >= detailed as u64
                && candidate.mask.count_ones() as usize >= self.bands.div_ceil(4)
                && candidate.explained * 10 >= (candidate.explained + missed) * 4
                && {
                    let against = unmoved
                        .iter()
                        .filter(|&&(band, y, key)| {
                            let from = y as i64 + delta;
                            (0..height as i64).contains(&from) && previous.rows[from as usize][band] != Some(key)
                        })
                        .count();
                    candidate.explained as usize >= against || self.moves_a_large_area(frame, before, delta)
                }
        });
        // 剩下的挑「解釋不了的最少」的。不同意的直欄也算，只有一半是不動背景的
        // 直欄（內容欄邊緣，永遠對不上）不拿來比。排版重複的頁面（每一段長得一樣、只有
        // 編號不同）差一整段的位移也能解釋九成以上，就輸在這裡。
        for candidate in &mut scored {
            candidate.loose = (0..BANDS)
                .filter(|&band| candidate.excused & (1 << band) == 0)
                .map(|band| candidate.missed[band])
                .sum();
        }
        scored.sort_unstable_by(|a, b| {
            (u64::from(a.loose) * u64::from(b.eligible))
                .cmp(&(u64::from(b.loose) * u64::from(a.eligible)))
                .then(b.explained.cmp(&a.explained))
        });
        if let Some(best) = scored.first() {
            // 離得遠、解釋不了的橫條又沒有明顯比較多的另一個位移：分不出來，不猜。
            let ambiguous = scored
                .iter()
                .any(|other| (other.delta - best.delta).abs() > 2 && other.loose <= best.loose * 2 + 8);
            if !ambiguous {
                return Motion::Moved(best.delta, best.loose);
            }
        }
        // 沒有可信的位移。只變了一小部分：當成原地的動畫；變了一大片：跟丟了。
        if changed.len() * 100 < detailed.max(1) * 35 {
            Motion::Still
        } else {
            Motion::Unknown
        }
    }

    /// 文件裡第 `y` 列在某一欄的指紋（規則跟 `prints` 一樣：同色、又跟上一列
    /// 同色的是空白的中間，沒有指紋）。要先呼叫過 `cache_row_prints`。
    fn document_key(&self, y: i64, band: usize) -> Option<u64> {
        if y < self.top() || y >= self.bottom() {
            return None;
        }
        let (hash, flat) = self.row(y).prints.as_ref().expect("cached prints")[band];
        match flat {
            Some(color) => {
                let above = (y > self.top())
                    .then(|| self.row(y - 1).prints.as_ref().expect("cached prints")[band].1)
                    .flatten();
                (y > self.top() && above != Some(color)).then_some(hash)
            }
            None => Some(hash),
        }
    }

    fn cache_row_prints(&mut self) {
        let (bands, edges) = (self.bands, self.band_edges);
        for row in self.down.iter_mut().chain(self.up.iter_mut()) {
            if row.prints.is_none() {
                let mut prints = Box::new([(0_u64, None); BANDS]);
                for band in 0..bands {
                    prints[band] = band_print(&row.pixels, edges[band], edges[band + 1]);
                }
                row.prints = Some(prints);
            }
        }
    }

    /// 這一張裡可以拿來跟文件比的橫條（有內容、沒被浮動物件擋住）。
    fn usable_cells(&self, current: &Prints) -> Vec<(usize, usize, u64)> {
        let width = self.width as usize;
        let mut usable = Vec::new();
        for (y, keys) in current.rows.iter().enumerate() {
            for band in (0..self.bands).filter(|&band| self.band_live == 0 || self.band_live & (1 << band) != 0) {
                let Some(key) = keys[band] else { continue };
                let covered = self.overlay_rows[y]
                    && self.overlay[y * width + self.band_edges[band]..y * width + self.band_edges[band + 1]]
                        .iter()
                        .any(|&flag| flag);
                if !covered {
                    usable.push((band, y, key));
                }
            }
        }
        usable
    }

    /// 畫面放在文件的 `position` 時：(對上的橫條數, 可以比的橫條數, 幾條直欄同意)。
    /// 要先呼叫過 `cache_row_prints`。
    fn document_match(&self, usable: &[(usize, usize, u64)], position: i64) -> (u32, u32, usize) {
        let (top, bottom) = (self.top(), self.bottom());
        let mut by_band = [(0_u32, 0_u32); BANDS];
        for &(band, y, key) in usable {
            let at = position + y as i64;
            if at < top || at >= bottom {
                continue;
            }
            by_band[band].1 += 1;
            by_band[band].0 += u32::from(self.document_key(at, band) == Some(key));
        }
        let agreeing = by_band
            .iter()
            .filter(|&&(matched, eligible)| matched >= 3 && matched * 10 >= eligible * 6)
            .count();
        (by_band.iter().map(|band| band.0).sum(), by_band.iter().map(|band| band.1).sum(), agreeing)
    }

    /// 在整份已經拼好的文件裡找這一張畫面的位置（畫面頂端在文件的第幾列）。
    /// 被浮動物件擋住的橫條不參加；要夠多橫條、夠多直欄對得上，而且沒有另一個
    /// 差不多像的位置，才算找到。回傳位置和對不上的橫條數。
    fn relocate(&mut self, current: &Prints) -> Option<(i64, u32)> {
        self.cache_row_prints();
        let height = self.frame_height as usize;
        let (top, bottom) = (self.top(), self.bottom());
        let usable = self.usable_cells(current);
        let mut votes: HashMap<i64, u32> = HashMap::new();
        for band in 0..self.bands {
            let mut known: HashMap<u64, Vec<i64>> = HashMap::new();
            for y in top..bottom {
                if let Some(key) = self.document_key(y, band) {
                    known.entry(key).or_default().push(y);
                }
            }
            for &(_, y, key) in usable.iter().filter(|entry| entry.0 == band) {
                if let Some(places) = known.get(&key) {
                    if places.len() <= MAX_REPEATS * 2 {
                        for &place in places {
                            *votes.entry(place - y as i64).or_default() += 1;
                        }
                    }
                }
            }
        }
        let minimum_overlap = (height / 10).max(16) as i64;
        let mut proposals: Vec<(i64, u32)> = votes
            .into_iter()
            .filter(|&(position, _)| {
                position + height as i64 - top >= minimum_overlap && bottom - position >= minimum_overlap
            })
            .collect();
        proposals.sort_unstable_by_key(|&(position, ballots)| (std::cmp::Reverse(ballots), position));
        proposals.truncate(24);
        // (對不上的橫條數, 對上的橫條數, 位置)：先篩掉不夠格的，再挑對不上最少的。
        let mut scored: Vec<(u32, u32, i64)> = proposals
            .into_iter()
            .filter_map(|(position, _)| {
                let (matched, eligible, agreeing) = self.document_match(&usable, position);
                (matched >= 24 && matched * 4 >= eligible * 3 && agreeing >= self.bands.div_ceil(4))
                    .then_some((eligible - matched, matched, position))
            })
            .collect();
        scored.sort_unstable_by_key(|&(missed, matched, position)| (missed, std::cmp::Reverse(matched), position));
        let &(missed, _, position) = scored.first()?;
        // 另一個離得遠、對不上的又沒有明顯比較多的位置：排版重複，分不出來，不猜。
        let ambiguous = scored
            .iter()
            .any(|other| (other.2 - position).abs() > 2 && other.0 <= missed * 2 + 8);
        (!ambiguous).then_some((position, missed))
    }

    /// 重新判斷哪些直行是固定背景；有變就回傳 true。
    fn find_backdrop(&mut self, frame: &RgbaImage) -> bool {
        let width = self.width as usize;
        let stride = width * 4;
        let rows = self.fixed_top..self.fixed_bottom;
        // 每個直行裡上下相鄰顏色不同的地方有幾處。
        let mut edges = vec![0_usize; width];
        for y in rows.clone().skip(1) {
            let now = &frame.as_raw()[y * stride..(y + 1) * stride];
            let above = &frame.as_raw()[(y - 1) * stride..y * stride];
            for (x, count) in edges.iter_mut().enumerate() {
                *count += usize::from(now[x * 4..x * 4 + 4] != above[x * 4..x * 4 + 4]);
            }
        }
        // 幾乎整條同一個顏色的直行（留白）：上面沒有東西可以判斷它動不動。
        for (plain, &count) in self.column_plain.iter_mut().zip(&edges) {
            *plain = count < 4;
        }
        let moving: Vec<bool> = self.column_moves.iter().map(|&count| count >= COLUMN_MOVES).collect();
        let mut backdrop = vec![false; width];
        // 有花紋：超過十分之一的地方上下顏色不同（照片、漸層、星空圖）。
        // 而且這一次「頁面捲了、它整條沒變」：剛捲進來的圖片不算。
        let textured = |x: usize| !moving[x] && self.column_still[x] >= 1 && edges[x] * 10 >= rows.len();
        // 會捲的內容在哪一段：被連續 8 個以上「不動且有花紋」的直行隔開的算不同段，
        // 取有最多會捲直行的那一段。旁邊自己在動的捲軸滑塊是另外一小段，不算。
        let mut widest: Option<(usize, usize, usize)> = None;
        let mut group: Option<(usize, usize, usize)> = None;
        let mut gap = 0;
        for x in 0..width {
            if moving[x] {
                group = Some(match group {
                    Some((first, _, count)) => (first, x, count + 1),
                    _ => (x, x, 1),
                });
                gap = 0;
            } else if textured(x) {
                gap += 1;
                if gap >= 8 {
                    group = None;
                }
            } else {
                gap = 0;
            }
            if group.is_some_and(|group| widest.is_none_or(|widest| group.2 > widest.2)) {
                widest = group;
            }
        }
        if let Some((first, last, _)) = widest {
            let share = |span: std::ops::Range<usize>| {
                let total = span.len();
                total >= 8 && span.filter(|&x| textured(x)).count() * 2 >= total
            };
            if share(0..first) && share(last + 1..width) {
                for (x, flag) in backdrop.iter_mut().enumerate() {
                    // 沒有花紋的直行不算：可能是會捲的留白，只是還沒看到東西經過。
                    *flag = textured(x);
                }
            }
        }
        let changed = backdrop != self.backdrop;
        self.backdrop = backdrop;
        changed
    }

    /// 同一個螢幕位置沒變、又跟位移對不起來的像素是浮在上面的東西；
    /// 原地變了、又跟位移對得起來的像素是內容。位移有兩種對法（這一張對上一張
    /// 往下找、上一張對這一張往上找），靠近上下邊只剩一種可用。
    fn learn_overlay(
        &mut self,
        frame: &RgbaImage,
        previous: &RgbaImage,
        prints: &Prints,
        previous_prints: &Prints,
        delta: i64,
    ) {
        let width = self.width as usize;
        let stride = width * 4;
        let height = i64::from(self.frame_height);
        fn line(image: &RgbaImage, y: i64, stride: usize) -> Option<&[u8]> {
            (y >= 0 && y < i64::from(image.height())).then(|| {
                let start = y as usize * stride;
                &image.as_raw()[start..start + stride]
            })
        }
        // 對象那個螢幕位置已經認定是浮動物件的話，不能拿來當證據（上有頁首、下有
        // 頁尾，一次捲很多時，中間的內容兩種對法會剛好各對到一條）。
        let known_overlay = self.overlay.clone();
        let covered_at = |x: usize, y: i64| (0..height).contains(&y) && known_overlay[y as usize * width + x];
        let mut still_bands = [true; BANDS];
        for (now, before) in prints.rows.iter().zip(&previous_prints.rows) {
            for band in 0..self.bands {
                still_bands[band] &= now[band] == before[band];
            }
        }
        // 固定頁首、頁尾：貼著上緣或下緣、整列原地沒變的一段，裡面只要有一列跟
        // 位移對不起來，從邊緣到那一列都算浮動物件。純色的頁尾內部單看像素
        // 跟位移是「對得上」的（同色），只有靠內容的那幾列對不上，所以要整段一起算；
        // 不這樣做，新加進來的列會帶著頁尾的顏色被確認，長圖裡一條一條色帶。
        let limit = height / 2;
        // 整欄都沒動的直欄（固定側欄）不列入比較：它每一列本來就跟位移對不起來，
        // 會讓旁邊一般的空白列被當成固定頁尾。
        let mut moving_bands = [false; BANDS];
        for (now, before) in prints.rows.iter().zip(&previous_prints.rows) {
            for band in 0..self.bands {
                moving_bands[band] |= now[band] != before[band];
            }
        }
        let edges = self.band_edges;
        let bands = self.bands;
        let mut band_hits = [0_u32; BANDS];
        // 哪些直行、直欄真的跟著捲。
        let moving_before = self.column_moves.iter().filter(|&&count| count >= COLUMN_MOVES).count();
        let mut touched = vec![false; width];
        for y in 0..height {
            let (Some(now), Some(stayed)) = (line(frame, y, stride), line(previous, y, stride)) else {
                continue;
            };
            if now == stayed {
                continue;
            }
            let moved = line(previous, y + delta, stride);
            for (x, count) in self.column_moves.iter_mut().enumerate() {
                let at = x * 4..x * 4 + 4;
                if now[at.clone()] == stayed[at.clone()] {
                    continue;
                }
                touched[x] = true;
                if *count < u8::MAX && moved.is_some_and(|moved| now[at.clone()] == moved[at]) {
                    *count += 1;
                }
            }
            let Some(_) = moved else { continue };
            if let Some(then) = previous_prints.rows.get((y + delta) as usize) {
                for band in 0..bands {
                    let key = prints.rows[y as usize][band];
                    if key.is_some() && key != previous_prints.rows[y as usize][band] && key == then[band] {
                        band_hits[band] += 1;
                    }
                }
            }
        }
        for band in 0..bands {
            self.band_live |= u32::from(band_hits[band] >= 3) << band;
        }
        for (still, &touched) in self.column_still.iter_mut().zip(&touched) {
            *still = if touched { 0 } else { still.saturating_add(1) };
        }
        let mut changed = moving_before != self.column_moves.iter().filter(|&&count| count >= COLUMN_MOVES).count();
        changed |= self.find_backdrop(frame);
        // 比對整列時只看會捲的直行（還沒有任何證據時全部都看）：內容欄邊緣的直欄
        // 一半是不動的背景，整段比永遠對不上。
        let any_moving = self.column_moves.iter().any(|&count| count >= COLUMN_MOVES);
        let column_ok: Vec<bool> = self.column_moves.iter().map(|&count| !any_moving || count >= COLUMN_MOVES).collect();
        let segment_eq = |a: &[u8], b: &[u8], band: usize| {
            (edges[band]..edges[band + 1]).all(|x| !column_ok[x] || a[x * 4..x * 4 + 4] == b[x * 4..x * 4 + 4])
        };
        let same = |a: Option<&[u8]>, b: Option<&[u8]>| match (a, b) {
            (Some(a), Some(b)) => (0..bands)
                .filter(|&band| moving_bands[band])
                .all(|band| segment_eq(a, b, band)),
            _ => false,
        };
        let stationary = |y: i64| same(line(frame, y, stride), line(previous, y, stride));
        // 只拿「這一段以外」的列來對：對象也在同一段裡的話，它可能就是同一條
        // 頁首、頁尾，對得上對不上都不算數。對象那一列上已經知道是浮動物件的直欄
        // 也不比（浮動按鈕剛好在那一列，會讓一般的空白列看起來像沒跟著捲）。
        // 能對的全部對不上，這一列才是不動的。
        let polluted = |at: i64, band: usize| {
            known_overlay[at as usize * width + edges[band]..at as usize * width + edges[band + 1]]
                .iter()
                .any(|&flag| flag)
        };
        let matches_clear = |a: &[u8], b: &[u8], at: i64| {
            let mut compared = false;
            for band in (0..bands).filter(|&band| moving_bands[band] && !polluted(at, band)) {
                compared = true;
                if !segment_eq(a, b, band) {
                    return Some(false);
                }
            }
            compared.then_some(true)
        };
        let disproved = |y: i64, run: &std::ops::Range<i64>| {
            let (Some(now), Some(stayed)) = (line(frame, y, stride), line(previous, y, stride)) else {
                return false;
            };
            let ahead = Some(y + delta).filter(|at| !run.contains(at));
            let behind = Some(y - delta).filter(|at| !run.contains(at));
            let forward = ahead.and_then(|at| matches_clear(line(previous, at, stride)?, now, at));
            let backward = behind.and_then(|at| matches_clear(line(frame, at, stride)?, stayed, at));
            (forward.is_some() || backward.is_some()) && !forward.unwrap_or(false) && !backward.unwrap_or(false)
        };
        let top_run = 0..(0..limit).take_while(|&y| stationary(y)).count() as i64;
        let bottom_run =
            height - (height - limit..height).rev().take_while(|&y| stationary(y)).count() as i64..height;
        let from_top = top_run.clone().filter(|&y| disproved(y, &top_run)).last();
        let from_bottom = bottom_run.clone().find(|&y| disproved(y, &bottom_run));
        let edge_rows = from_top
            .map(|last| 0..last + 1)
            .into_iter()
            .chain(from_bottom.map(|first| first..height))
            .flatten();
        let fixed_before = (self.fixed_top, self.fixed_bottom);
        if let Some(last) = from_top {
            self.fixed_top = self.fixed_top.max(last as usize + 1).min(self.fixed_bottom);
        }
        if let Some(first) = from_bottom {
            self.fixed_bottom = self.fixed_bottom.min(first as usize).max(self.fixed_top);
        }
        changed |= fixed_before != (self.fixed_top, self.fixed_bottom);
        for y in edge_rows {
            let flags = &mut self.overlay[y as usize * width..(y as usize + 1) * width];
            if flags.iter().any(|&flag| !flag) {
                flags.fill(true);
                self.overlay_rows[y as usize] = true;
                changed = true;
            }
        }
        for y in 0..height {
            let row = y as usize;
            let now = line(frame, y, stride).unwrap();
            let stayed = line(previous, y, stride).unwrap();
            // 這一列現在的內容，上一張應該在 y + delta；上一張這一列的內容，
            // 這一張應該在 y - delta。
            let forward = line(previous, y + delta, stride);
            let backward = line(frame, y - delta, stride);
            let forward_now = line(frame, y + delta, stride);
            let backward_before = line(previous, y - delta, stride);
            let follows_all = forward.is_none_or(|moved| moved == now)
                && backward.is_none_or(|moved| moved == stayed);
            if follows_all && !self.overlay_rows[row] {
                continue;
            }
            let flags = &mut self.overlay[row * width..(row + 1) * width];
            // 整欄從頭到尾都沒動的直欄（固定側欄、直式分頁）：有內容的橫條整段算
            // 浮動物件。只看單一像素的話，字的邊緣有時會碰巧跟位移對上而漏掉。
            for band in 0..self.bands {
                let key = prints.rows[row][band];
                if !still_bands[band] || key.is_none() {
                    continue;
                }
                let print_at = |prints: &Prints, at: i64| {
                    (0..height).contains(&at).then(|| prints.rows[at as usize][band])
                };
                let contradicts = print_at(previous_prints, y + delta).is_some_and(|moved| moved != key)
                    || print_at(prints, y - delta).is_some_and(|moved| moved != key);
                if contradicts {
                    // 留白的直行不標：它可能是會捲的頁面邊緣，只是一直是同一個顏色。
                    for x in (self.band_edges[band]..self.band_edges[band + 1]).filter(|&x| !self.column_plain[x]) {
                        changed |= !flags[x];
                        flags[x] = true;
                    }
                }
            }
            for x in 0..width {
                let at = x * 4..x * 4 + 4;
                let same_place = now[at.clone()] == stayed[at.clone()];
                if same_place {
                    // 兩種對法都有：都對不上才算浮動物件（緊鄰浮動按鈕的內容，
                    // 其中一種會剛好對到按鈕上，另一種對得上）。靠近上下邊只剩
                    // 一種對法時，對象自己要「原地有變」才算數：原地沒變的對象
                    // 可能就是那個浮動物件。
                    let moving = |now_line: Option<&[u8]>, before_line: Option<&[u8]>| {
                        now_line
                            .zip(before_line)
                            .is_some_and(|(a, b)| a[at.clone()] != b[at.clone()])
                    };
                    // 對象已知是浮動物件的那種對法不算數；剩下的那一種可以直接用
                    // （少掉的不是因為靠邊，另一邊的對象是一般內容的機會大）。
                    let forward_known = covered_at(x, y + delta);
                    let backward_known = covered_at(x, y - delta);
                    let forward = forward.filter(|_| !forward_known);
                    let backward = backward.filter(|_| !backward_known);
                    let contradicts = match (forward, backward) {
                        (Some(ahead), Some(behind)) => {
                            ahead[at.clone()] != now[at.clone()] && behind[at.clone()] != stayed[at.clone()]
                        }
                        (Some(ahead), None) => {
                            (backward_known || moving(forward_now, Some(ahead)))
                                && ahead[at.clone()] != now[at.clone()]
                        }
                        (None, Some(behind)) => {
                            (forward_known || moving(Some(behind), backward_before))
                                && behind[at.clone()] != stayed[at.clone()]
                        }
                        (None, None) => false,
                    };
                    if contradicts && !flags[x] {
                        flags[x] = true;
                        changed = true;
                    }
                } else if flags[x] && forward.is_some_and(|moved| moved[at.clone()] == now[at.clone()]) {
                    flags[x] = false;
                    changed = true;
                }
            }
            self.overlay_rows[row] = flags.iter().any(|&flag| flag);
        }
        if changed {
            self.overlay_version = self.overlay_version.wrapping_add(1);
        }
    }

    /// 用這一張畫面確認、修正還在畫面裡的列。
    ///
    /// 沒被擋住的地方：跟存的一樣就算確認；原本記的來源位置後來被認定是浮動物件
    /// 的話，來源改記成這一次看到的位置（這個像素確實在乾淨的地方看過，不是缺口）。
    /// 不一樣的話，還沒確認、或來源是浮動物件的才改寫。
    fn observe(&mut self, frame: &RgbaImage, position: i64, stale: Option<&RgbaImage>) {
        let mut changed = false;
        let width = self.width as usize;
        let stride = width * 4;
        let (top, bottom) = (self.top(), self.bottom());
        for screen in 0..self.frame_height as usize {
            let y = position + screen as i64;
            if y < top || y >= bottom {
                continue;
            }
            let row = if y >= 0 {
                &mut self.down[y as usize]
            } else {
                &mut self.up[(-y - 1) as usize]
            };
            let incoming = &frame.as_raw()[screen * stride..(screen + 1) * stride];
            // 整列來源一致、來源那一列沒有浮動物件，內容又一樣，而且已確認（或還在
            // 原本那個螢幕位置、沒有新的證據）：不用逐點看。
            if let Some(from) = row.uniform {
                if (from & CONFIRMED != 0 || (usize::from(from) == screen && row.weak.is_some()))
                    && !self.overlay_rows[usize::from(from & SOURCE_MASK)]
                    && !self.overlay_rows[screen]
                    && row.pixels == incoming
                {
                    continue;
                }
            }
            let covered = &self.overlay[screen * width..(screen + 1) * width];
            let seen = CONFIRMED | screen as u16;
            for x in 0..width {
                if covered[x] {
                    continue;
                }
                let source = row.source[x];
                let dirty = self.overlay[usize::from(source & SOURCE_MASK) * width + x];
                let new = &incoming[x * 4..x * 4 + 4];
                if &row.pixels[x * 4..x * 4 + 4] == new {
                    // 可能是舊畫面的像素，在同一個螢幕位置再看到一次不算數（同一張
                    // 沒畫完的畫面連來兩次）；要在別的位置看到一樣的才算確認。
                    // 這次看到的像素本身也跟上一張同一個位置一樣（浮動按鈕的花紋捲一列
                    // 剛好對得上自己）同樣不算。
                    let same_place = usize::from(source & SOURCE_MASK) == screen;
                    let unmoved = stale.is_some_and(|stale| {
                        &stale.as_raw()[screen * stride + x * 4..screen * stride + x * 4 + 4] == new
                    });
                    if (same_place || unmoved)
                        && source & CONFIRMED == 0
                        && row.weak.as_ref().is_some_and(|weak| weak[x])
                    {
                        continue;
                    }
                    // 來源從浮動物件換到乾淨的位置：輸出會從「補的」變成「存的」。
                    changed |= dirty;
                    row.source[x] = if dirty { seen } else { source | CONFIRMED };
                } else if dirty {
                    // 原本存的是浮動物件：直接換成這次看到的，等下一次確認。
                    row.pixels[x * 4..x * 4 + 4].copy_from_slice(new);
                    row.source[x] = screen as u16;
                    row.prints = None;
                    changed = true;
                } else if source & CONFIRMED == 0 && row.weak.as_ref().is_some_and(|weak| weak[x]) {
                    row.pixels[x * 4..x * 4 + 4].copy_from_slice(new);
                    row.source[x] = screen as u16;
                    row.prints = None;
                    row.weak.as_mut().unwrap()[x] = false;
                    changed = true;
                } else if source & CONFIRMED == 0 {
                    // 兩次看到的不一樣，還不知道哪一次才對（畫到一半的畫面、游標、
                    // 動畫都有可能）。留著原本的，第二次看到同樣的新樣子才換。
                    let candidate = row.candidate.get_or_insert_with(|| row.pixels.clone());
                    if &candidate[x * 4..x * 4 + 4] == new {
                        row.pixels[x * 4..x * 4 + 4].copy_from_slice(new);
                        row.source[x] = seen;
                        row.prints = None;
                        changed = true;
                    } else {
                        candidate[x * 4..x * 4 + 4].copy_from_slice(new);
                    }
                }
            }
            let first = row.source[0];
            row.uniform = row.source.iter().all(|&source| source == first).then_some(first);
            if row.uniform.is_some_and(|from| from & CONFIRMED != 0) {
                row.candidate = None;
                row.weak = None;
            }
        }
        self.content_revision += u64::from(changed);
    }

    /// 把畫面裡還沒有的列加進文件（照原樣抄，之後再確認、修正）。
    fn append_rows(&mut self, frame: &RgbaImage, position: i64, stale: Option<&RgbaImage>) -> (u32, u32) {
        let stride = self.width as usize * 4;
        let height = i64::from(self.frame_height);
        let make = |screen: i64| {
            let span = screen as usize * stride..(screen as usize + 1) * stride;
            let pixels = frame.as_raw()[span.clone()].to_vec();
            let weak = stale.and_then(|stale| {
                let flags: Vec<bool> = pixels
                    .chunks_exact(4)
                    .zip(stale.as_raw()[span].chunks_exact(4))
                    .map(|(now, before)| now == before)
                    .collect();
                flags.contains(&true).then_some(flags)
            });
            Row {
                pixels,
                source: vec![screen as u16; self.width as usize],
                uniform: Some(screen as u16),
                candidate: None,
                weak,
                prints: None,
            }
        };
        let mut added_top = 0;
        while self.top() > position {
            let y = self.top() - 1;
            let row = make(y - position);
            self.up.push(row);
            added_top += 1;
        }
        let mut added_bottom = 0;
        while self.bottom() < position + height {
            let y = self.bottom();
            let row = make(y - position);
            self.down.push(row);
            added_bottom += 1;
        }
        (added_top, added_bottom)
    }
}

/// 一列裡 `[from, to)` 這一段的指紋，以及整段同色時的顏色。
fn band_print(row: &[u8], from: usize, to: usize) -> (u64, Option<[u8; 4]>) {
    let pixels = &row[from * 4..to * 4];
    let first: [u8; 4] = pixels[..4].try_into().unwrap();
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut flat = true;
    for pixel in pixels.chunks_exact(4) {
        flat &= pixel == first;
        let value = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
        hash = (hash ^ u64::from(value)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        hash = hash.rotate_left(23);
    }
    (hash, flat.then_some(first))
}

enum Motion {
    /// 位移，以及這個位移解釋不了的變動橫條數。
    Moved(i64, u32),
    /// 不是相對上一張的位移，而是直接在文件裡找到的位置。
    Jump(i64),
    Still,
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    const W: u32 = 640;
    const H: u32 = 400;

    fn noise(a: u32, b: u32) -> u32 {
        let mut v = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA6B);
        v ^= v >> 15;
        v = v.wrapping_mul(0xC2B2_AE35);
        v ^ (v >> 13)
    }

    /// 一頁「文章」：每 24 列一行字（12 列高、每 6 px 一塊），行與行之間留白。
    fn page(height: u32) -> RgbaImage {
        RgbaImage::from_fn(W, height, |x, y| {
            let line = y / 24;
            if y % 24 < 12 && noise(line, x / 6) % 3 == 0 {
                let v = noise(line * 7 + y % 24 / 4, x / 6);
                Rgba([(v & 0x7F) as u8, (v >> 8 & 0x7F) as u8, (v >> 16 & 0x7F) as u8, 255])
            } else {
                Rgba([255, 255, 255, 255])
            }
        })
    }

    fn view(page: &RgbaImage, y: u32) -> RgbaImage {
        image::imageops::crop_imm(page, 0, y, W, H).to_image()
    }

    /// 在畫面固定位置蓋上一塊有花紋的東西（側欄、浮動按鈕）。
    fn cover(frame: &mut RgbaImage, x0: u32, y0: u32, w: u32, h: u32, seed: u32) {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                let v = noise(seed + y / 5, x / 4);
                frame.put_pixel(x, y, Rgba([200, (v & 0xFF) as u8, (v >> 8 & 0xFF) as u8, 255]));
            }
        }
    }

    fn assert_region_equals(image: &RgbaImage, page: &RgbaImage, x0: u32, x1: u32, y0: u32, y1: u32) {
        for y in y0..y1 {
            for x in x0..x1 {
                assert_eq!(image.get_pixel(x, y), page.get_pixel(x, y), "pixel {x},{y}");
            }
        }
    }

    const STEPS: [u32; 12] = [0, 37, 120, 121, 260, 300, 455, 520, 700, 810, 811, 1000];

    #[test]
    fn a_plain_page_is_stitched_exactly() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in STEPS {
            let update = stitcher.push(view(&source, y)).unwrap();
            assert_ne!(update, ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(stitcher.added_rows(), 1000);
        assert_eq!(stitcher.image().unwrap(), source);
        assert_eq!(stitcher.viewport(), (1000, H));
    }

    /// 2027-01-01 使用者回報「慢慢捲也沒變多」：整個瀏覽器視窗框起來，左邊有
    /// 一欄不跟著捲（直式分頁、網站側欄）。舊拼接器每一張都判成對不上。
    #[test]
    fn a_fixed_side_column_does_not_stop_the_page_from_growing() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in STEPS {
            let mut frame = view(&source, y);
            cover(&mut frame, 0, 0, 110, H, 1);
            let update = stitcher.push(frame).unwrap();
            assert_ne!(update, ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(stitcher.added_rows(), 1000);
        let image = stitcher.image().unwrap();
        assert_eq!(image.dimensions(), (W, 1400));
        assert_region_equals(&image, &source, 110, W, 0, 1400);
    }

    #[test]
    fn the_old_document_could_not_stitch_a_fixed_side_column() {
        // 留著當對照：這就是 1/1 壞掉的原因，換回舊拼接器這個情況會再壞。
        use crate::core::scroll_document::ScrollDocument;
        let source = page(1400);
        let mut document = ScrollDocument::new(W, H).unwrap();
        for y in STEPS {
            let mut frame = view(&source, y);
            cover(&mut frame, 0, 0, 110, H, 1);
            document.push(frame).unwrap();
        }
        assert!(document.added_rows() < 1000);
    }

    #[test]
    fn a_floating_button_is_kept_once_and_the_content_under_it_is_recovered() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in STEPS {
            let mut frame = view(&source, y);
            cover(&mut frame, 560, 320, 48, 48, 9);
            assert_ne!(stitcher.push(frame).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        let image = stitcher.image().unwrap();
        // 按鈕以外的地方每個像素都對。
        assert_region_equals(&image, &source, 0, 560, 0, 1400);
        assert_region_equals(&image, &source, 608, W, 0, 1400);
        // 最後一個畫面照螢幕上的樣子（按鈕只出現這一次）；前面的列
        // 不能留下按鈕的殘影，被擋過的地方絕大多數要補回真正的內容。
        let (mut wrong, mut total) = (0, 0);
        for y in H..1000 {
            for x in 560..608 {
                let pixel = image.get_pixel(x, y);
                assert_ne!(pixel[0], 200, "button ghost at {x},{y}");
                total += 1;
                wrong += u32::from(pixel != source.get_pixel(x, y));
            }
        }
        assert!(wrong * 50 <= total, "{wrong} of {total} pixels under the button are wrong");
        let mut last = view(&source, 1000);
        cover(&mut last, 560, 320, 48, 48, 9);
        assert_eq!(image.get_pixel(570, 1330), last.get_pixel(570, 330));
    }

    #[test]
    fn an_animation_in_place_is_not_a_scroll_and_does_not_block_one() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        let spin = |frame: &mut RgbaImage, tick: u32| cover(frame, 580, 20, 32, 32, 1000 * (tick + 1));
        let mut first = view(&source, 0);
        spin(&mut first, 0);
        stitcher.push(first).unwrap();
        for tick in 1..6 {
            let mut frame = view(&source, 0);
            spin(&mut frame, tick);
            assert_eq!(stitcher.push(frame).unwrap(), ScrollUpdate::Unchanged);
        }
        assert_eq!(stitcher.added_rows(), 0);
        for (tick, y) in [60_u32, 150, 151, 300, 420].into_iter().enumerate() {
            let mut frame = view(&source, y);
            spin(&mut frame, 6 + tick as u32);
            assert!(matches!(stitcher.push(frame).unwrap(), ScrollUpdate::Extended { .. }), "{y}");
        }
        assert_eq!(stitcher.added_rows(), 420);
        let image = stitcher.image().unwrap();
        assert_region_equals(&image, &source, 0, 580, 0, 820);
    }

    #[test]
    fn scrolling_up_past_the_start_and_back_keeps_exact_pixels() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in [600_u32, 650, 500, 380, 381, 200, 420, 700, 900, 1000] {
            let update = stitcher.push(view(&source, y)).unwrap();
            assert_ne!(update, ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(stitcher.origin(), -400);
        assert_eq!(stitcher.image().unwrap(), image::imageops::crop_imm(&source, 0, 200, W, 1200).to_image());
        assert_eq!(stitcher.push(view(&source, 980)).unwrap(), ScrollUpdate::Located);
        assert_eq!(stitcher.viewport(), (780, H));
    }

    #[test]
    fn a_stopped_page_and_a_repeating_grid_never_grow() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(view(&source, 0)).unwrap();
        for _ in 0..5 {
            assert_eq!(stitcher.push(view(&source, 0)).unwrap(), ScrollUpdate::Unchanged);
        }
        assert_eq!(stitcher.dimensions(), (W, H));

        // 每 20 列重複一次的格線：捲半格，沒有任何一列能指出捲了多少。
        let grid = RgbaImage::from_fn(W, 1400, |x, y| {
            if y % 20 == 0 || x % 80 == 0 { Rgba([90, 90, 90, 255]) } else { Rgba([255, 255, 255, 255]) }
        });
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(view(&grid, 0)).unwrap();
        for y in [10, 20, 30, 50] {
            let update = stitcher.push(view(&grid, y)).unwrap();
            assert!(matches!(update, ScrollUpdate::Unmatched | ScrollUpdate::Unchanged), "{y} {update:?}");
        }
        assert_eq!(stitcher.added_rows(), 0);
    }

    #[test]
    fn a_half_painted_frame_is_corrected_by_the_next_one() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(view(&source, 0)).unwrap();
        // 舊式視窗先搬畫面、再補畫新露出的那一段：中間被抓到一張，底下 100 列還是舊的。
        let mut torn = view(&source, 100);
        let stale = view(&source, 0);
        for y in 300..H {
            for x in 0..W {
                torn.put_pixel(x, y, *stale.get_pixel(x, y));
            }
        }
        assert_ne!(stitcher.push(torn).unwrap(), ScrollUpdate::Unmatched);
        for y in [100, 100, 180, 260] {
            assert_ne!(stitcher.push(view(&source, y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        let image = stitcher.image().unwrap();
        assert_region_equals(&image, &source, 0, W, 0, 660);
    }

    #[test]
    fn the_length_limit_stops_growth_without_changing_the_image() {
        let source = page(3000);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        let mut y = 0;
        let mut limited = false;
        while y + H <= 3000 {
            match stitcher.push(view(&source, y)).unwrap() {
                ScrollUpdate::LimitReached => { limited = true; break; }
                update => assert_ne!(update, ScrollUpdate::Unmatched),
            }
            y += 200;
        }
        assert!(!limited, "3000 rows are far below the limit");
        assert!(ScrollStitcher::new(8, 100).is_err());
        assert!(ScrollStitcher::new(MAX_SCROLL_WIDTH + 1, 100).is_err());
        let mut tall = ScrollStitcher::new(1024, 32000).unwrap();
        let blank = RgbaImage::from_pixel(1024, 32000, Rgba([255, 255, 255, 255]));
        assert_eq!(tall.push(blank).unwrap(), ScrollUpdate::Started);
    }

    #[test]
    fn preview_region_is_clipped_to_the_stitched_image() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(view(&source, 0)).unwrap();
        stitcher.push(view(&source, 150)).unwrap();
        let region = stitcher.preview_region(10, 500, 100, 200).unwrap();
        assert_eq!(region.dimensions(), (100, 50));
        assert_eq!(region.get_pixel(0, 0), source.get_pixel(10, 500));
        assert!(stitcher.preview_region(0, 550, 10, 10).is_none());
    }

    /// Codex 審查 P2-1：最窄的 16 px 每條直欄只有 1 個像素，指紋全部變成「沒內容」；
    /// 整列同色、只有上下顏色不同的內容（色帶、漸層）也一樣，捲了都被當成沒動。
    #[test]
    fn narrow_regions_and_horizontally_uniform_rows_still_measure_motion() {
        let stripes = |width: u32| {
            RgbaImage::from_fn(width, 1400, |_, y| {
                let v = noise(y / 3, 77);
                Rgba([(v & 0xFF) as u8, (v >> 8 & 0xFF) as u8, (v >> 16 & 0xFF) as u8, 255])
            })
        };
        for width in [16_u32, 40, W] {
            let source = stripes(width);
            let mut stitcher = ScrollStitcher::new(width, H).unwrap();
            for y in STEPS {
                let frame = image::imageops::crop_imm(&source, 0, y, width, H).to_image();
                assert_ne!(stitcher.push(frame).unwrap(), ScrollUpdate::Unmatched, "{width} {y}");
            }
            assert_eq!(stitcher.added_rows(), 1000, "width {width}");
            assert_eq!(stitcher.image().unwrap(), source, "width {width}");
        }
        // 16 px 寬、有左右變化的內容也要量得到。
        let narrow = image::imageops::crop_imm(&page(1400), 300, 0, 16, 1400).to_image();
        let mut stitcher = ScrollStitcher::new(16, H).unwrap();
        for y in STEPS {
            stitcher.push(image::imageops::crop_imm(&narrow, 0, y, 16, H).to_image()).unwrap();
        }
        assert_eq!(stitcher.added_rows(), 1000);
        assert_eq!(stitcher.image().unwrap(), narrow);
    }

    /// Codex 審查 P1-3：頁面沒動，只有一條 40 px 寬的跑馬燈自己往上跑。它的變動
    /// 全部能用同一個位移解釋，但只有一條直欄在動，不能當成整頁捲動。
    #[test]
    fn a_narrow_ticker_moving_on_a_still_page_is_not_a_page_scroll() {
        let source = page(1400);
        let ticker = page(3000);
        let shot = |tick: u32| {
            let mut frame = view(&source, 200);
            for y in 100..300 {
                for x in 300..340 {
                    frame.put_pixel(x, y, *ticker.get_pixel(x, y + tick * 7));
                }
            }
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(shot(0)).unwrap();
        for tick in 1..40 {
            assert_eq!(stitcher.push(shot(tick)).unwrap(), ScrollUpdate::Unchanged, "tick {tick}");
        }
        assert_eq!(stitcher.added_rows(), 0);
        assert_eq!(stitcher.dimensions(), (W, H));
        // 頁面真的捲的時候照樣接得上（跑馬燈還在跑）。
        let mut moved = view(&source, 260);
        for y in 100..300 {
            for x in 300..340 {
                moved.put_pixel(x, y, *ticker.get_pixel(x, y + 40 * 7));
            }
        }
        assert_eq!(stitcher.push(moved).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 60 });
    }

    /// Codex 審查 P1-2：純色的固定頁尾比每次捲的距離還高。新加的列會在頁尾裡待
    /// 好幾張，顏色一樣就被確認，之後乾淨的畫面蓋不掉，長圖裡一條一條頁尾色。
    #[test]
    fn a_solid_footer_taller_than_the_scroll_step_leaves_no_stripes() {
        let source = page(1400);
        let footer = Rgba([40, 60, 200, 255]);
        let shot = |y: u32| {
            let mut frame = view(&source, y);
            for row in H - 70..H {
                for x in 0..W {
                    frame.put_pixel(x, row, footer);
                }
            }
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        let mut y = 0;
        while y <= 600 {
            assert_ne!(stitcher.push(shot(y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
            y += 20;
        }
        let image = stitcher.image().unwrap();
        assert_eq!(image.dimensions(), (W, 1000));
        // 頁尾只在最下面出現一次；上面每一列都是真正的內容。
        assert_region_equals(&image, &source, 0, W, 0, 1000 - 70);
        assert_eq!(*image.get_pixel(5, 999), footer);
        assert!(!stitcher.has_unresolved_patches());
    }

    /// 同一件事換成固定頁首、往上捲（頁首比步長高）。
    #[test]
    fn a_solid_header_taller_than_the_scroll_step_leaves_no_stripes() {
        let source = page(1400);
        let header = Rgba([30, 30, 30, 255]);
        let shot = |y: u32| {
            let mut frame = view(&source, y);
            for row in 0..70 {
                for x in 0..W {
                    frame.put_pixel(x, row, header);
                }
            }
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        let mut y = 800_i32;
        while y >= 200 {
            assert_ne!(stitcher.push(shot(y as u32)).unwrap(), ScrollUpdate::Unmatched, "{y}");
            y -= 20;
        }
        let image = stitcher.image().unwrap();
        assert_eq!(image.dimensions(), (W, 1000));
        let expected = image::imageops::crop_imm(&source, 0, 200, W, 1000).to_image();
        assert_region_equals(&image, &expected, 0, W, 70, 1000);
        assert_eq!(*image.get_pixel(5, 0), header);
        // 再往下捲回去：經過頁首底下的內容不能被頁首的顏色蓋掉。
        for y in [240, 300, 420, 600, 800] {
            assert_ne!(stitcher.push(shot(y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert_region_equals(&stitcher.image().unwrap(), &expected, 0, W, 70, 1000);
    }

    /// Codex 審查 P1-1：捲了好幾個畫面後，一次跳回早就拍過的地方（離上一張超過
    /// 一個畫面）。舊拼接器會在整份文件裡找回位置，新的不能退步。
    #[test]
    fn a_jump_back_to_any_captured_place_is_relocated_in_the_whole_document() {
        for sidebar in [false, true] {
            let source = page(1400);
            let other = RgbaImage::from_fn(W, H, |x, y| {
                let v = noise(y / 2 + 9000, x / 5);
                Rgba([(v & 0xFF) as u8, 90, (v >> 8 & 0xFF) as u8, 255])
            });
            let shot = |y: u32| {
                let mut frame = view(&source, y);
                if sidebar {
                    cover(&mut frame, 0, 0, 110, H, 1);
                }
                frame
            };
            let mut stitcher = ScrollStitcher::new(W, H).unwrap();
            for y in STEPS {
                stitcher.push(shot(y)).unwrap();
            }
            let before = stitcher.image().unwrap();
            assert_eq!(stitcher.push(shot(300)).unwrap(), ScrollUpdate::Located, "sidebar {sidebar}");
            assert_eq!(stitcher.viewport(), (300, H));
            // 沒拍過的畫面：接不上，文件和位置都不動。
            assert_eq!(stitcher.push(other.clone()).unwrap(), ScrollUpdate::Unmatched);
            assert_eq!(stitcher.viewport(), (300, H));
            assert_eq!(stitcher.push(shot(0)).unwrap(), ScrollUpdate::Located);
            assert_eq!(stitcher.viewport(), (0, H));
            assert_eq!(stitcher.push(shot(1000)).unwrap(), ScrollUpdate::Located);
            assert_eq!(stitcher.added_rows(), 1000);
            let after = stitcher.image().unwrap();
            assert_region_equals(&after, &before, 110, W, 0, 1400);
            assert_region_equals(&after, &source, 110, W, 0, 1400);
        }
    }

    /// 跳到只跟文件邊緣重疊一部分的地方：找回位置後照樣往外長。
    #[test]
    fn a_jump_that_partly_overlaps_the_document_extends_it() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in [600_u32, 700, 850, 1000] {
            stitcher.push(view(&source, y)).unwrap();
        }
        assert_eq!(stitcher.push(view(&source, 350)).unwrap(), ScrollUpdate::Extended { top: 250, bottom: 0 });
        assert_eq!(stitcher.image().unwrap(), image::imageops::crop_imm(&source, 0, 350, W, 1050).to_image());
        // 只重疊 50 列也夠（每一欄都有好幾行字對得上）。
        assert_eq!(stitcher.push(view(&source, 0)).unwrap(), ScrollUpdate::Extended { top: 350, bottom: 0 });
        assert_eq!(stitcher.image().unwrap(), source);
        // 完全沒有重疊：接不上，文件不動。
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(view(&source, 900)).unwrap();
        stitcher.push(view(&source, 1000)).unwrap();
        assert_eq!(stitcher.push(view(&source, 100)).unwrap(), ScrollUpdate::Unmatched);
        assert_eq!(stitcher.dimensions(), (W, 500));
    }

    /// Codex 審查 P2-3：預覽要跟存出來的圖一樣（固定側欄、浮動按鈕在預覽裡也不能
    /// 一格一格重複）。
    #[test]
    fn the_preview_shows_the_same_pixels_as_the_saved_image() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in STEPS {
            let mut frame = view(&source, y);
            cover(&mut frame, 0, 0, 110, H, 1);
            cover(&mut frame, 560, 320, 48, 48, 9);
            stitcher.push(frame).unwrap();
        }
        let image = stitcher.image().unwrap();
        for (x, y, width, height) in [(0, 0, W, 1400), (60, 350, 300, 500), (500, 900, 140, 500)] {
            let preview = stitcher.preview_region(x, y, width, height).unwrap();
            let saved = image::imageops::crop_imm(&image, x, y, width, height).to_image();
            assert!(preview == saved, "preview differs from the saved image at {x},{y}");
        }
    }

    /// Codex 審查 P2-2：內容被浮動按鈕擋著、還沒看到就跳走，存檔只能用旁邊的顏色
    /// 補。這種「捲回去就補得回來」的缺口要回報成待修補；固定側欄那種永遠看不到
    /// 底下的，是刻意不收的介面，不能算（不然每次都顯示接不上）。
    #[test]
    fn content_left_under_a_floating_button_is_reported_until_it_is_seen() {
        let source = page(1400);
        let shot = |y: u32| {
            let mut frame = view(&source, y);
            cover(&mut frame, 560, 320, 48, 48, 9);
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in [0_u32, 37, 120, 121, 260, 300, 455, 520] {
            stitcher.push(shot(y)).unwrap();
            assert!(!stitcher.has_unresolved_patches(), "{y}");
        }
        // 第 855～888 列是在按鈕底下加進來的。跳到 870：只看得到其中 870 以後的。
        assert_eq!(stitcher.push(shot(870)).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 350 });
        assert!(stitcher.has_unresolved_patches());
        // 捲回去讓那幾列離開按鈕底下，就補齊了。
        assert_eq!(stitcher.push(shot(840)).unwrap(), ScrollUpdate::Located);
        assert!(!stitcher.has_unresolved_patches());
        let image = stitcher.image().unwrap();
        assert_region_equals(&image, &source, 0, W, 400, 1190);
    }

    #[test]
    fn fixed_side_columns_and_bars_are_never_reported_as_unresolved() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in STEPS.into_iter().chain([700, 300, 0, 520, 1000]) {
            let mut frame = view(&source, y);
            cover(&mut frame, 0, 0, 110, H, 1);
            cover(&mut frame, 110, 0, W - 110, 40, 2);
            cover(&mut frame, 110, H - 30, W - 110, 30, 3);
            assert_ne!(stitcher.push(frame).unwrap(), ScrollUpdate::Unmatched, "{y}");
            assert!(!stitcher.has_unresolved_patches(), "{y}");
        }
        assert_eq!(stitcher.added_rows(), 1000);
    }

    /// Codex 第二次審查：上面 120 列整片換成別的東西，不是「原地沒動」的證據
    /// （舊拼接器的 a_thick_changed_band_is_not_a_title_bar）。薄薄一條標題列可以。
    #[test]
    fn a_thick_replaced_band_is_not_accepted_as_standing_still() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(view(&source, 0)).unwrap();
        let replaced = |rows: u32| {
            let mut frame = view(&source, 0);
            for y in 0..rows {
                for x in 0..W {
                    frame.put_pixel(x, y, Rgba([90, 90, 90, 255]));
                }
            }
            frame
        };
        let before = stitcher.image();
        assert_eq!(stitcher.push(replaced(120)).unwrap(), ScrollUpdate::Unmatched);
        assert_eq!(stitcher.image(), before);
        assert_eq!(stitcher.push(replaced(24)).unwrap(), ScrollUpdate::Unchanged);
        assert_eq!(stitcher.push(view(&source, 90)).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 90 });
    }

    /// Codex 第二次審查：整個寬度的橫幅自己往上跑（每格 5 列），頁面其他地方都沒動。
    /// 每一條直欄都「同意」這個位移，但沒動的內容比它多得多，不能當成捲動。
    #[test]
    fn a_full_width_banner_moving_on_a_still_page_is_not_a_page_scroll() {
        let source = page(1400);
        let ticker = page(3000);
        let shot = |at: u32, tick: u32| {
            let mut frame = view(&source, at);
            for y in 100..140 {
                for x in 0..W {
                    frame.put_pixel(x, y, *ticker.get_pixel(x, y + tick * 5));
                }
            }
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(shot(200, 0)).unwrap();
        for tick in 1..40 {
            assert_eq!(stitcher.push(shot(200, tick)).unwrap(), ScrollUpdate::Unchanged, "tick {tick}");
        }
        assert_eq!(stitcher.added_rows(), 0);
        assert_eq!(stitcher.push(shot(260, 40)).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 60 });
    }

    /// Codex 第二次審查：第二張的重疊區裡冒出游標大小的一塊，拍完就結束。原本乾淨
    /// 的像素不能被它蓋掉（舊拼接器的 sparse_dynamic_patch_does_not_break_tracking_
    /// or_rewrite_old_pixels）：換掉要有第二次一樣的觀察才算數。
    #[test]
    fn a_patch_seen_once_in_the_overlap_does_not_rewrite_clean_pixels() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(view(&source, 100)).unwrap();
        let mut incoming = view(&source, 300);
        for y in 60..68 {
            for x in 80..88 {
                incoming.put_pixel(x, y, Rgba([0, 0, 0, 255]));
            }
        }
        assert_eq!(stitcher.push(incoming).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 200 });
        assert!(stitcher.image().unwrap() == image::imageops::crop_imm(&source, 0, 100, W, 600).to_image());
    }

    /// Codex 第二次審查：跳回拍過的地方、位置找到了，但再長就超過長度上限：要回報
    /// 「滿了」，不是「接不上」。
    #[test]
    fn a_relocation_that_would_pass_the_length_limit_reports_the_limit() {
        let source = page(34000);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        let mut y = 1000;
        while stitcher.dimensions().1 + 300 <= MAX_SCROLL_HEIGHT {
            assert_ne!(stitcher.push(view(&source, y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
            y += 300;
        }
        let size = stitcher.dimensions();
        assert_eq!(stitcher.push(view(&source, 700)).unwrap(), ScrollUpdate::LimitReached);
        assert_eq!(stitcher.dimensions(), size);
        assert_eq!(stitcher.push(view(&source, 1200)).unwrap(), ScrollUpdate::Located);
    }

    /// Codex 第三次審查：同一張畫到一半的畫面連續來兩次（程式還沒重畫完），舊的那
    /// 一段不能因此被當成確認過；之後乾淨的畫面要能把它換掉。
    #[test]
    fn a_half_painted_frame_delivered_twice_is_still_corrected() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(view(&source, 0)).unwrap();
        let mut torn = view(&source, 100);
        let stale = view(&source, 0);
        for y in 300..H {
            for x in 0..W {
                torn.put_pixel(x, y, *stale.get_pixel(x, y));
            }
        }
        for _ in 0..3 {
            assert_ne!(stitcher.push(torn.clone()).unwrap(), ScrollUpdate::Unmatched);
        }
        for y in [100, 100, 180, 260] {
            assert_ne!(stitcher.push(view(&source, y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert_region_equals(&stitcher.image().unwrap(), &source, 0, W, 0, 660);
    }

    /// Codex 第三次審查：有花紋的固定頁首比第一次捲的距離高。頁首要完整出現一次，
    /// 不能前 20 列重複、後 20 列不見。
    #[test]
    fn a_textured_header_taller_than_the_first_scroll_is_kept_whole() {
        let source = page(1400);
        let shot = |y: u32| {
            let mut frame = view(&source, y);
            cover(&mut frame, 0, 0, W, 70, 5);
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(shot(0)).unwrap();
        assert_eq!(stitcher.push(shot(20)).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 20 });
        let image = stitcher.image().unwrap();
        assert_region_equals(&image, &shot(0), 0, W, 0, 70);
        assert_region_equals(&image, &source, 0, W, 90, 420);
        for y in [40, 60, 140, 300] {
            stitcher.push(shot(y)).unwrap();
        }
        let image = stitcher.image().unwrap();
        assert_region_equals(&image, &shot(0), 0, W, 0, 70);
        assert_region_equals(&image, &source, 0, W, 90, 700);
    }

    /// Codex 第三次審查：存出來的圖只要變了，不是長出新的列，就是內容版號有變
    /// （預覽靠版號決定要不要重畫；浮動物件的判定改變也會改變輸出）。
    #[test]
    fn every_change_of_the_saved_image_is_visible_in_the_update_or_the_revision() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        let mut last: Option<(RgbaImage, u64)> = None;
        for (index, y) in [0_u32, 200, 400, 600, 300, 100, 350, 600, 601, 200, 0, 700, 1000].into_iter().enumerate() {
            let mut frame = view(&source, y);
            cover(&mut frame, 0, 0, 110, H, 1);
            if index >= 3 {
                cover(&mut frame, 560, 320, 48, 48, 9);
            }
            let update = stitcher.push(frame).unwrap();
            let now = (stitcher.image().unwrap(), stitcher.content_revision());
            if let Some((image, revision)) = &last {
                let grew = matches!(update, ScrollUpdate::Extended { .. });
                assert!(grew || *image == now.0 || *revision != now.1, "step {index} at {y}: {update:?}");
            }
            last = Some(now);
        }
    }

    fn draw_paragraph_number(image: &mut RgbaImage, paragraph: u32, number: u32) {
        const DIGITS: [[u8; 7]; 10] = [
            [14, 17, 19, 21, 25, 17, 14],
            [4, 12, 4, 4, 4, 4, 14],
            [14, 17, 1, 2, 4, 8, 31],
            [30, 1, 1, 14, 1, 1, 30],
            [2, 6, 10, 18, 31, 2, 2],
            [31, 16, 16, 30, 1, 1, 30],
            [14, 16, 16, 30, 17, 17, 14],
            [31, 1, 2, 4, 8, 8, 8],
            [14, 17, 17, 14, 17, 17, 14],
            [14, 17, 17, 15, 1, 1, 14],
        ];
        for y in 0..14 {
            for x in 0..42 {
                image.put_pixel(12 + x, paragraph * 120 + 4 + y, Rgba([255; 4]));
            }
        }
        for (index, digit) in format!("{number:03}").bytes().enumerate() {
            for y in 0..7 {
                for x in 0..5 {
                    if DIGITS[(digit - b'0') as usize][y as usize] & (1 << (4 - x)) != 0 {
                        for dy in 0..2 {
                            for dx in 0..2 {
                                image.put_pixel(
                                    12 + index as u32 * 14 + x * 2 + dx,
                                    paragraph * 120 + 4 + y * 2 + dy,
                                    Rgba([28, 28, 28, 255]),
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    fn numbered_paragraphs(count: u32) -> RgbaImage {
        let mut image = RgbaImage::from_fn(600, count * 120, |x, y| {
            let row = y % 120;
            let bits = (row / 20).wrapping_mul(7919) ^ (x / 8).wrapping_mul(104729);
            let ink = x > 35
                && x < 550
                && row > 20
                && row % 20 < 12
                && x % 8 < 5
                && (bits >> (row % 7)) & 1 == 1;
            Rgba(if ink {
                [28, 28, 28, 255]
            } else {
                [255, 255, 255, 255]
            })
        });
        for paragraph in 0..count {
            draw_paragraph_number(&mut image, paragraph, paragraph);
        }
        image
    }


    /// 每一段排版一樣、內文也一樣，只有左上角的編號不同（舊拼接器的
    /// continuous_numbered_paragraphs_still_locate_and_extend_in_both_directions）：
    /// 連續捲的時候，差一整段的位移幾乎一樣像，要靠編號分出來。
    #[test]
    fn continuous_numbered_paragraphs_are_stitched_in_both_directions() {
        let source = numbered_paragraphs(25);
        let crop = |y: u32| image::imageops::crop_imm(&source, 0, y, 600, 600).to_image();
        let mut stitcher = ScrollStitcher::new(600, 600).unwrap();
        stitcher.push(crop(600)).unwrap();
        let mut trajectory: Vec<u32> = (737..2400).step_by(137).collect();
        trajectory.push(2400);
        trajectory.extend((0..2400).step_by(137).rev());
        trajectory.extend([1500, 73, 2000, 0]);
        for y in trajectory {
            let update = stitcher.push(crop(y)).unwrap();
            assert!(
                !matches!(update, ScrollUpdate::Unmatched | ScrollUpdate::LimitReached),
                "continuous/revisited paragraph at {y}: {update:?}"
            );
        }
        assert!(stitcher.image().unwrap() == source);
    }

    /// Codex 第四次審查：沒畫完的那一段比四分之一個畫面還高。畫完的那一張在同一個
    /// 位置送來時要能把它修好，不能被當成「換了一大片」而接不上。
    #[test]
    fn a_tall_half_painted_strip_is_repaired_at_the_same_place() {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(view(&source, 0)).unwrap();
        let mut torn = view(&source, 150);
        let stale = view(&source, 0);
        for y in 250..H {
            for x in 0..W {
                torn.put_pixel(x, y, *stale.get_pixel(x, y));
            }
        }
        assert_eq!(stitcher.push(torn).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 150 });
        assert_eq!(stitcher.push(view(&source, 150)).unwrap(), ScrollUpdate::Unchanged);
        assert_region_equals(&stitcher.image().unwrap(), &source, 0, W, 0, 550);
        // 已經看過、確認過的地方換掉一大片，還是接不上。
        stitcher.push(view(&source, 150)).unwrap();
        stitcher.push(view(&source, 100)).unwrap();
        let mut replaced = view(&source, 100);
        for y in 0..150 {
            for x in 0..W {
                replaced.put_pixel(x, y, Rgba([90, 90, 90, 255]));
            }
        }
        assert_eq!(stitcher.push(replaced).unwrap(), ScrollUpdate::Unmatched);
    }

    /// Codex 第四次審查：浮動按鈕是後來才認出來的，之前在它底下加進來、已經離開
    /// 畫面的列也要算缺口；捲回去看到了才解除。
    #[test]
    fn rows_that_left_before_the_floating_button_was_learned_are_reported() {
        let source = page(1800);
        let shot = |y: u32| {
            let mut frame = view(&source, y);
            cover(&mut frame, 560, 320, 48, 48, 9);
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(shot(0)).unwrap();
        // 兩次都是跳的（只重疊 50 列），沒有機會認出按鈕。
        assert_eq!(stitcher.push(shot(350)).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 350 });
        assert_eq!(stitcher.push(shot(700)).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 350 });
        // 連續捲：認出按鈕。第 670～699 列帶著按鈕、已經不在畫面裡。
        for y in [760, 820, 900] {
            assert!(matches!(stitcher.push(shot(y)).unwrap(), ScrollUpdate::Extended { .. }), "{y}");
        }
        assert!(stitcher.has_unresolved_patches());
        for y in [800, 700, 600, 500, 380, 260, 200] {
            assert_ne!(stitcher.push(shot(y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        for y in [400, 620, 840, 900] {
            assert_ne!(stitcher.push(shot(y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert!(!stitcher.has_unresolved_patches());
        // 按鈕左右兩邊的內容逐點正確。按鈕那幾直行（560～608）在這種「先跳著拍、
        // 後來才認出按鈕」的情況下還會留下幾個按鈕的像素，是已知限制，這裡不驗。
        let image = stitcher.image().unwrap();
        assert_region_equals(&image, &source, 0, 560, 400, 1220);
        assert_region_equals(&image, &source, 608, W, 400, 1220);
    }

    /// 使用者 1/1 實測接不上的版型（azu-cat.com/me）：整個視窗是不跟著捲、滿是細碎
    /// 白點的固定背景，會捲的只有中間不到一半寬的白色內容欄，上面還有固定的導覽列
    /// 和提示條。不動的內容比會捲的多，還是要接得上；存出來的圖內容欄逐點正確，
    /// 背景不能有抹開的雜色、也不能在中段重複出現導覽列。
    fn starfield_pixel(x: u32, row: u32) -> Rgba<u8> {
        if noise(row, x) % 61 == 0 {
            Rgba([255, 255, 255, 255])
        } else {
            // 夜空的漸層：每兩列深淺不同，左右也慢慢變。
            Rgba([16 + (row / 2 % 24) as u8, 20 + (x / 40) as u8, 58 + (row / 2 % 40) as u8, 255])
        }
    }

    fn starfield_shot(source: &RgbaImage, y: u32, left: u32, right: u32) -> RgbaImage {
        RgbaImage::from_fn(W, H, |x, row| {
            if row < 26 {
                Rgba([107, 79, 187, 255])
            } else if row < 40 {
                Rgba([245, 233, 200, 255])
            } else if (left..right).contains(&x) {
                *source.get_pixel(x, y + row)
            } else {
                starfield_pixel(x, row)
            }
        })
    }

    fn assert_starfield_is_stitched(left: u32, right: u32) {
        let source = page(1400);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in STEPS {
            let update = stitcher.push(starfield_shot(&source, y, left, right)).unwrap();
            assert_ne!(update, ScrollUpdate::Unmatched, "{y}");
            assert!(!stitcher.has_unresolved_patches(), "{y}");
        }
        assert_eq!(stitcher.added_rows(), 1000);
        let image = stitcher.image().unwrap();
        assert_eq!(image.dimensions(), (W, 1400));
        assert_region_equals(&image, &source, left, right, 40, 1400);
        let first = starfield_shot(&source, 0, left, right);
        assert_region_equals(&image, &first, 0, W, 0, H);
        // 背景：每一列都是畫面上頁首以下某一列的背景原樣（整列一致，不是東拼西湊、
        // 也沒有抹開的顏色），而且相鄰兩列在畫面上也相鄰或同一列（來回鋪），
        // 只有接到最後一個畫面的地方可以跳一次。
        let background = |y: u32, screen: u32| {
            (0..left).chain(right..W).all(|x| *image.get_pixel(x, y) == starfield_pixel(x, screen))
        };
        let mut previous = H - 1;
        let mut seams = 0;
        for y in H..1400 {
            let near = [previous + 1, previous, previous.saturating_sub(1)];
            let screen = if let Some(&screen) = near.iter().find(|&&screen| screen < H && background(y, screen)) {
                screen
            } else {
                seams += 1;
                (40..H).find(|&screen| background(y, screen)).unwrap_or_else(|| panic!("row {y} is not background"))
            };
            previous = screen;
        }
        assert!(seams <= 1, "{seams} seams in the background");
    }

    #[test]
    fn a_fixed_speckled_background_around_a_centre_column_is_stitched() {
        assert_starfield_is_stitched(180, 468);
    }

    #[test]
    fn a_fixed_speckled_background_around_a_narrow_column_is_stitched() {
        // 內容欄要有框的 5/16 寬以上；再窄就跟「頁面裡自己在跑的一欄」分不出來。
        assert_starfield_is_stitched(200, 440);
    }

    /// Codex 審查（固定背景那一項）：四條直欄裡有東西自己往上跑，其他十二條直欄
    /// 的內容同時整片換成別的。換掉的那些沒有一條支持這個位移，不能只看同意的
    /// 直欄就當成捲動。
    #[test]
    fn motion_in_a_few_bands_while_the_rest_changes_is_not_a_page_scroll() {
        let ticker = page(3000);
        let shot = |tick: u32| {
            RgbaImage::from_fn(W, H, |x, y| {
                if x < 160 {
                    *ticker.get_pixel(x, y + tick * 7)
                } else {
                    let v = noise(tick * 1000 + y / 3, x / 5);
                    Rgba([(v & 0xFF) as u8, (v >> 8 & 0xFF) as u8, 120, 255])
                }
            })
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(shot(0)).unwrap();
        for tick in 1..6 {
            assert_eq!(stitcher.push(shot(tick)).unwrap(), ScrollUpdate::Unmatched, "tick {tick}");
        }
        assert_eq!(stitcher.added_rows(), 0);
    }

    /// Codex 審查（固定背景那一項）：固定背景中間的內容欄旁邊有一段留白，上面只有
    /// 一條細細的分隔線跟著捲。留白不是背景，分隔線不能不見、也不能重複。
    #[test]
    fn a_thin_divider_in_a_blank_margin_beside_a_backdrop_is_kept() {
        let source = page(1400);
        let white = Rgba([255, 255, 255, 255]);
        let line = Rgba([120, 120, 120, 255]);
        let shot = |y: u32| {
            let mut frame = starfield_shot(&source, y, 180, 468);
            for row in 40..H {
                for x in 140..180 {
                    frame.put_pixel(x, row, if y + row == 900 { line } else { white });
                }
            }
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in STEPS {
            assert_ne!(stitcher.push(shot(y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        let image = stitcher.image().unwrap();
        for y in 40..1400 {
            for x in 140..180 {
                assert_eq!(*image.get_pixel(x, y), if y == 900 { line } else { white }, "pixel {x},{y}");
            }
        }
        assert_region_equals(&image, &source, 180, 468, 40, 1400);
    }

    /// Codex 審查（固定背景那一項）：鋪背景用的那一張要固定。文件沒長、像素沒改時，
    /// 背景上有東西在閃也不能讓存出來的圖跟著變（預覽不會重畫）。
    #[test]
    fn a_flicker_on_the_backdrop_does_not_change_the_saved_image_silently() {
        let source = page(1800);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in [0_u32, 120, 300, 520, 700, 900, 1100] {
            stitcher.push(starfield_shot(&source, y, 180, 468)).unwrap();
        }
        let before = (stitcher.image().unwrap(), stitcher.content_revision());
        let mut flicker = starfield_shot(&source, 1100, 180, 468);
        cover(&mut flicker, 20, 200, 40, 40, 77);
        assert_eq!(stitcher.push(flicker).unwrap(), ScrollUpdate::Unchanged);
        let after = (stitcher.image().unwrap(), stitcher.content_revision());
        assert!(before.0 == after.0 || before.1 != after.1);
    }

    /// Codex 審查（固定背景第二輪）：頁面沒動，左邊 160 px 寬、整個高度的一欄自己
    /// 往上跑（嵌在頁面裡的動態牆）。只占四分之一寬、旁邊不動的內容又比它多，
    /// 不能當成整頁捲動。
    #[test]
    fn a_quarter_width_feed_scrolling_inside_a_still_page_is_not_a_page_scroll() {
        let source = page(1400);
        let feed = page(3000);
        let shot = |tick: u32| {
            let mut frame = view(&source, 200);
            for y in 0..H {
                for x in 0..160 {
                    frame.put_pixel(x, y, *feed.get_pixel(x + 200, y + tick * 9));
                }
            }
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(shot(0)).unwrap();
        for tick in 1..30 {
            let update = stitcher.push(shot(tick)).unwrap();
            assert!(!matches!(update, ScrollUpdate::Extended { .. }), "tick {tick}: {update:?}");
        }
        assert_eq!(stitcher.added_rows(), 0);
    }

    /// Codex 審查（固定背景第二輪）：窄窄的文章兩邊是留白，最上面有一條全寬的圖
    /// （第一步就整條捲走），捲到最後又有一張全寬的照片從底下進來。兩邊這時候
    /// 「有花紋」了，但沒有任何證據說它是不動的背景，不能把整份文件的兩邊換成
    /// 用第一張畫面鋪出來的背景（最上面那條圖會被一路重複鋪下去）。
    #[test]
    fn a_full_width_photo_entering_blank_margins_does_not_turn_them_into_backdrop() {
        let text = page(1400);
        let source = RgbaImage::from_fn(W, 1400, |x, y| {
            if !(30..1250).contains(&y) {
                let v = noise(y / 2 + 500, x / 3);
                Rgba([(v & 0xFF) as u8, (v >> 8 & 0xFF) as u8, (v >> 16 & 0xFF) as u8, 255])
            } else if (180..468).contains(&x) {
                *text.get_pixel(x, y)
            } else {
                Rgba([255, 255, 255, 255])
            }
        });
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in STEPS {
            assert_ne!(stitcher.push(view(&source, y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert!(stitcher.image().unwrap() == source);
    }

    /// Codex 審查（固定背景第二輪）：每一段大部分長得一樣，只有左邊四條直欄每一列
    /// 都不同。差一整段的位移能解釋右邊全部、左邊完全對不上；左邊對不上要算數，
    /// 不能因為那幾條直欄「不同意」就當作沒看到，變成分不出來。
    #[test]
    fn a_distinct_side_strip_tells_repeated_sections_apart() {
        let source = RgbaImage::from_fn(W, 2400, |x, y| {
            if x < 160 {
                let v = noise(y, x / 4);
                Rgba([(v & 0x7F) as u8, 90, (v >> 8 & 0x7F) as u8, 255])
            } else {
                let row = y % 120;
                let v = noise(row / 4, x / 6);
                if row % 24 < 12 && v % 3 == 0 {
                    Rgba([(v >> 4 & 0x7F) as u8, (v >> 12 & 0x7F) as u8, 40, 255])
                } else {
                    Rgba([255, 255, 255, 255])
                }
            }
        });
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        let mut y = 0;
        while y + H <= 2400 {
            assert_ne!(stitcher.push(view(&source, y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
            y += 137;
        }
        let image = stitcher.image().unwrap();
        assert!(image == image::imageops::crop_imm(&source, 0, 0, W, image.height()).to_image());
        assert_eq!(u64::from(image.height()), u64::from(H) + stitcher.added_rows());
        assert_eq!(stitcher.added_rows(), u64::from(y - 137));
    }

    /// Codex 審查（固定背景第三輪）：重複段落旁邊有一條每列不同的直條，上面又有
    /// 一塊占掉重疊部分四分之一以上的固定頁首。差一整段的位移在重複的直欄裡完全
    /// 對得上，只錯在那條直條；直條對不上要算數，才分得出哪個位移是對的。
    #[test]
    fn a_distinct_side_strip_tells_repeated_sections_apart_under_a_tall_header() {
        let source = RgbaImage::from_fn(W, 2400, |x, y| {
            if x < 160 {
                let v = noise(y, x / 4);
                Rgba([(v & 0x7F) as u8, 90, (v >> 8 & 0x7F) as u8, 255])
            } else {
                let row = y % 120;
                let v = noise(row / 4, x / 6);
                if row % 24 < 12 && v % 3 == 0 {
                    Rgba([(v >> 4 & 0x7F) as u8, (v >> 12 & 0x7F) as u8, 40, 255])
                } else {
                    Rgba([255, 255, 255, 255])
                }
            }
        });
        let shot = |y: u32| {
            let mut frame = view(&source, y);
            for row in 0..110 {
                for x in 0..W {
                    let v = noise(row / 3 + 900, x / 5);
                    frame.put_pixel(x, row, Rgba([30, (v & 0xFF) as u8, (v >> 8 & 0xFF) as u8, 255]));
                }
            }
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        let mut y = 0;
        while y + H <= 2400 {
            let update = stitcher.push(shot(y)).unwrap();
            if y > 0 {
                assert_eq!(update, ScrollUpdate::Extended { top: 0, bottom: 137 }, "{y}");
            }
            y += 137;
        }
        let image = stitcher.image().unwrap();
        assert_eq!(stitcher.added_rows(), u64::from(y - 137));
        assert_region_equals(&image, &source, 0, W, 110, image.height());
    }

    /// Codex 審查（固定背景第三輪）：第一次比對。左邊四條直欄是自己往上跑的
    /// 跑馬燈，其他十二條是每次整片換掉的面板，面板之間有窄窄的留白。留白沒變
    /// 不代表那條直欄是「不動的背景」，面板對不上照樣要扣分。
    #[test]
    fn unchanged_blank_gutters_do_not_excuse_panels_that_changed() {
        let feed = page(3000);
        let shot = |tick: u32| {
            RgbaImage::from_fn(W, H, |x, y| {
                if x < 160 {
                    *feed.get_pixel(x + 200, y + tick * 9)
                } else if x % 40 < 6 {
                    Rgba([255, 255, 255, 255])
                } else {
                    let v = noise(y / 2 + tick * 7919, x / 3);
                    Rgba([(v & 0xFF) as u8, (v >> 8 & 0xFF) as u8, (v >> 16 & 0xFF) as u8, 255])
                }
            })
        };
        for start in 0..4 {
            let mut stitcher = ScrollStitcher::new(W, H).unwrap();
            stitcher.push(shot(start)).unwrap();
            let update = stitcher.push(shot(start + 1)).unwrap();
            assert!(!matches!(update, ScrollUpdate::Extended { .. }), "{update:?}");
            assert_eq!(stitcher.added_rows(), 0);
        }
    }

    /// Codex 審查（固定背景第三輪）：只捲兩大步（0、220、440）就結束。中間有 40 列
    /// 不在頭尾兩張畫面裡，固定背景一樣要鋪出來，不能用舊的橫向補色抹開。
    #[test]
    fn a_fixed_background_is_tiled_after_only_two_large_steps() {
        let source = page(1400);
        let (left, right) = (180, 460);
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in [0, 220, 440] {
            assert_ne!(stitcher.push(starfield_shot(&source, y, left, right)).unwrap(), ScrollUpdate::Unmatched);
        }
        assert_eq!(stitcher.added_rows(), 440);
        let image = stitcher.image().unwrap();
        assert_region_equals(&image, &source, left, right, 40, 840);
        for y in H..840 {
            let tiled = (40..H).any(|screen| {
                (0..left).chain(right..W).all(|x| *image.get_pixel(x, y) == starfield_pixel(x, screen))
            });
            assert!(tiled, "row {y} is not background");
        }
    }

    /// Codex 審查（固定背景第四輪）：不動的頁面上有兩條分開的全寬橫條（第 40–79、
    /// 280–319 列）一起往同一邊跑。兩條中間隔著一大片沒動的內容，不是整頁捲動。
    #[test]
    fn two_separated_strips_moving_together_on_a_still_page_are_not_a_page_scroll() {
        let source = page(1400);
        let feed = page(3000);
        let shot = |tick: u32| {
            let mut frame = view(&source, 200);
            for y in (40..80).chain(280..320) {
                for x in 0..W {
                    frame.put_pixel(x, y, *feed.get_pixel(x, y + tick * 5));
                }
            }
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(shot(0)).unwrap();
        for tick in 1..20 {
            let update = stitcher.push(shot(tick)).unwrap();
            assert!(!matches!(update, ScrollUpdate::Extended { .. }), "tick {tick}: {update:?}");
        }
        assert_eq!(stitcher.added_rows(), 0);
    }

    /// Codex 審查（固定背景第四輪）：固定星空背景的頁面，最右邊有一條看得見的
    /// 捲軸，滑塊跟著往下跑。捲軸那幾個直行自己在動，不能因此認不出背景。
    #[test]
    fn a_moving_scrollbar_does_not_stop_the_fixed_background_from_being_tiled() {
        let source = page(1400);
        let (left, right, gutter, bar) = (180, 460, W - 20, W - 12);
        let shot = |y: u32| {
            let mut frame = starfield_shot(&source, y, left, right);
            let thumb = 40 + y * (H - 40) / 1400;
            for row in 40..H {
                let shade = if (thumb..thumb + 100).contains(&row) { 120 } else { 235 };
                for x in gutter..W {
                    let shade = if x < bar { 250 } else { shade };
                    frame.put_pixel(x, row, Rgba([shade, shade, shade, 255]));
                }
            }
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in STEPS {
            assert_ne!(stitcher.push(shot(y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(stitcher.added_rows(), 1000);
        let image = stitcher.image().unwrap();
        assert_region_equals(&image, &source, left, right, 40, 1400);
        for y in H..1400 {
            let tiled = (40..H).any(|screen| {
                (0..left).chain(right..gutter).all(|x| *image.get_pixel(x, y) == starfield_pixel(x, screen))
            });
            assert!(tiled, "row {y} is not background");
        }
    }

    /// Codex 審查（固定背景第四輪）：跟上一項一樣，只是面板之間的間隔不是留白，
    /// 是固定的直向漸層。間隔有花紋、沒變，面板對不上一樣要扣分。
    #[test]
    fn unchanged_textured_gutters_do_not_excuse_panels_that_changed() {
        let feed = page(3000);
        let shot = |tick: u32| {
            RgbaImage::from_fn(W, H, |x, y| {
                if x < 160 {
                    *feed.get_pixel(x + 200, y + tick * 9)
                } else if x % 40 < 6 {
                    Rgba([(y * 255 / H) as u8, 80, (x % 40 * 30) as u8, 255])
                } else {
                    let v = noise(y / 2 + tick * 7919, x / 3);
                    Rgba([(v & 0xFF) as u8, (v >> 8 & 0xFF) as u8, (v >> 16 & 0xFF) as u8, 255])
                }
            })
        };
        for start in 0..4 {
            let mut stitcher = ScrollStitcher::new(W, H).unwrap();
            stitcher.push(shot(start)).unwrap();
            let update = stitcher.push(shot(start + 1)).unwrap();
            assert!(!matches!(update, ScrollUpdate::Extended { .. }), "{update:?}");
            assert_eq!(stitcher.added_rows(), 0);
        }
    }

    /// Codex 審查（固定背景第五輪）：不動的頁面中間有一塊全寬、占三分之一高的
    /// 區塊自己往上跑，上下都是沒動的內容。不是整頁捲動。
    #[test]
    fn a_tall_banner_moving_between_still_content_is_not_a_page_scroll() {
        let source = page(1400);
        let feed = page(3000);
        let shot = |tick: u32| {
            let mut frame = view(&source, 200);
            for y in 100..250 {
                for x in 0..W {
                    frame.put_pixel(x, y, *feed.get_pixel(x, y + tick * 5));
                }
            }
            frame
        };
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        stitcher.push(shot(0)).unwrap();
        for tick in 1..20 {
            let update = stitcher.push(shot(tick)).unwrap();
            assert!(!matches!(update, ScrollUpdate::Extended { .. }), "tick {tick}: {update:?}");
        }
        assert_eq!(stitcher.added_rows(), 0);
    }
}
