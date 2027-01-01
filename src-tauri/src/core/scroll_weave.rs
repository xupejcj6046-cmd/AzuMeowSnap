//! 捲動截圖的拼接器，第四版（2027-01-01，取代 `scroll_stitch` 在擷取流程裡的位置）。
//!
//! 前三版都用「像素一模一樣」來比：使用者真實的畫面是 Chrome 整個視窗（分頁列、
//! 直式分頁欄不動），網頁有固定的背景圖，內容卡是 96% 不透明——背景透上來一點點，
//! 每捲一次整張卡的像素都差幾階，沒有任何位移對得起來，長圖一列都不長。
//!
//! 這一版的做法（概念參考 ShareX：只拿會動的地方來比、固定的邊留在頭尾；程式自己寫）：
//!
//! 1. 只看「原地變了很多」的點（差 24 階以上，背景透上來的那幾階不算），而且要在
//!    上下顏色不同的邊上。拿這些點和它上面那一點去上一張找：位移多少時它們還在。
//!    不動的分頁列、側欄、背景沒有這種點，空白也沒有，所以不參與、也不拖累。
//! 2. 比對容許每個顏色差 16 階。
//! 3. 每個螢幕位置記「頁面捲了，這裡卻沒變、又跟位移對不起來」幾次：兩次以上就是
//!    固定在畫面上的東西（瀏覽器外框、固定背景、頁首、浮動按鈕），不當成內容；
//!    那一列捲到沒被擋住的地方時再補上真正的內容。
//! 4. 存圖時，始終只看得到固定東西的地方：第一個畫面、最後一個畫面照螢幕上的樣子；
//!    中間整條不動的直行，有花紋的（背景圖）上下來回鋪，幾乎一個顏色的（側欄）留底色。

use std::collections::BTreeSet;

use anyhow::{bail, Result};
use image::RgbaImage;

use super::scroll_document::{ScrollUpdate, MAX_SCROLL_HEIGHT, MAX_SCROLL_PIXELS, MAX_SCROLL_WIDTH};

/// 兩個像素每個顏色差在這以內就當成一樣（半透明內容後面的固定背景會讓顏色飄幾階）。
const TOLERANCE: u8 = 16;
/// 差超過這麼多才算「變了」，拿來量位移。
const CHANGED: u8 = 24;
/// 量位移最多用幾個點。
const MAX_SAMPLES: usize = 3000;
/// 固定的直行上，橫向連著這麼多點跟固定的樣子不一樣，才算有內容經過。
const PASSING_RUN: usize = 48;
/// 量位移時把畫面分成每幾列一條橫帶。
const BAND_ROWS: usize = 48;
/// 固定計數到這個數，這個螢幕位置就算固定的東西。
const FIXED: u8 = 2;
const CONFIRMED: u16 = 0x8000;
const SOURCE_MASK: u16 = 0x7FFF;
const MAX_PREVIEW_REGION_PIXELS: u64 = 4 * 1024 * 1024;

/// 這一次比對裡，一個螢幕位置看起來是什麼。
const SEEN_FIXED: u8 = 1;
const SEEN_MOVING: u8 = 2;
const SEEN_ODD: u8 = 3;

struct Row {
    pixels: Vec<u8>,
    /// 每個像素是從畫面第幾列抄來的；最高位表示在另一個位置又看到一樣的。
    state: Vec<u16>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fill {
    /// 不是整條固定的直行。
    None,
    /// 幾乎一個顏色（側欄）：下面留這個顏色。
    Flat([u8; 4]),
    /// 有花紋（背景圖）：上下來回鋪。
    Tile,
}

enum Motion {
    Moved(i64),
    Still,
    Unknown,
}

pub struct ScrollWeaver {
    width: u32,
    frame_height: u32,
    /// 第 0 列以下（含）的內容，往下長。
    down: Vec<Row>,
    /// 第 -1 列以上的內容，往上長（`up[0]` 是第 -1 列）。
    up: Vec<Row>,
    viewport_top: i64,
    /// 最後一張接上的畫面。
    previous: Option<RgbaImage>,
    /// 文件最上面、最下面那一段是哪一張畫面拍的（位置、畫面）。
    top_frame: Option<(i64, RgbaImage)>,
    bottom_frame: Option<(i64, RgbaImage)>,
    /// 每個螢幕位置的固定計數（0～3）。
    fixed: Vec<u8>,
    /// 這一次比對每個位置的分類，重複使用免得每張都配置。
    seen: Vec<u8>,
    /// 看過「跟著捲」的列的範圍（含頭含尾）：會捲的那一塊上下到哪裡。
    moved_rows: Option<(usize, usize)>,
    column_moved: Vec<bool>,
    /// 每個直行有幾次「整條沒有東西在捲、而且有固定的花紋」。
    column_clean: Vec<u32>,
    /// 整條沒有東西在捲的直行當時的樣子（固定的那一層）。
    backdrop: Vec<u8>,
    /// 那個樣子最常見的顏色，和是不是幾乎整條都是它。樣子變了才重算。
    column_look: Vec<Option<([u8; 4], bool)>>,
    /// 整條固定的直行要怎麼補；`Fill::None` 是會捲的直行。
    fills: Vec<Fill>,
    pairs: u32,
    frames: u64,
    added_rows: u64,
    content_revision: u64,
    /// 離開畫面時還有「只看過固定東西」的像素的列。
    unresolved: BTreeSet<i64>,
    /// 又認出新的固定位置：已經離開畫面的列要重新看一次有沒有缺口。
    recheck: bool,
    /// 最近一張接不上的畫面，和有沒有拿它找過整份文件。
    lost: Option<(RgbaImage, bool)>,
}

#[inline]
fn near(a: &[u8], b: &[u8], tolerance: u8) -> bool {
    a[0].abs_diff(b[0]) <= tolerance && a[1].abs_diff(b[1]) <= tolerance && a[2].abs_diff(b[2]) <= tolerance
}

fn within_limits(width: u32, height: u32) -> bool {
    height <= MAX_SCROLL_HEIGHT && u64::from(width) * u64::from(height) <= MAX_SCROLL_PIXELS
}

impl ScrollWeaver {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        if width < 16 || height < 32 {
            bail!("The scrolling capture region is too small");
        }
        if width > MAX_SCROLL_WIDTH || !within_limits(width, height) || height > u32::from(SOURCE_MASK) {
            bail!("The scrolling capture region exceeds the image limit");
        }
        let area = width as usize * height as usize;
        Ok(Self {
            width,
            frame_height: height,
            down: Vec::new(),
            up: Vec::new(),
            viewport_top: 0,
            previous: None,
            top_frame: None,
            bottom_frame: None,
            fixed: vec![0; area],
            seen: vec![0; area],
            moved_rows: None,
            column_moved: vec![false; width as usize],
            column_clean: vec![0; width as usize],
            backdrop: vec![0; area * 4],
            column_look: vec![None; width as usize],
            fills: vec![Fill::None; width as usize],
            pairs: 0,
            frames: 0,
            added_rows: 0,
            content_revision: 0,
            unresolved: BTreeSet::new(),
            recheck: false,
            lost: None,
        })
    }

    pub fn push(&mut self, frame: RgbaImage) -> Result<ScrollUpdate> {
        if frame.dimensions() != (self.width, self.frame_height) {
            bail!("The scrolling capture frame dimensions changed");
        }
        self.frames = self.frames.saturating_add(1);
        let Some(previous) = self.previous.take() else {
            self.append_rows(&frame, 0);
            self.backdrop.copy_from_slice(frame.as_raw());
            self.top_frame = Some((0, frame.clone()));
            self.bottom_frame = Some((0, frame.clone()));
            self.previous = Some(frame);
            return Ok(ScrollUpdate::Started);
        };
        if previous == frame {
            self.previous = Some(previous);
            return Ok(ScrollUpdate::Unchanged);
        }
        match self.motion(&frame, &previous) {
            Motion::Moved(delta) => {
                let position = self.viewport_top + delta;
                if !self.fits(position) {
                    self.previous = Some(previous);
                    return Ok(ScrollUpdate::LimitReached);
                }
                self.learn(&frame, &previous, delta);
                Ok(self.place(frame, position, true))
            }
            Motion::Still => {
                // 只有一小塊在原地變（動畫、滑鼠停留跳出來的預覽、上一張還沒畫完的
                // 那幾列）：位置沒變，同一個位置以後來看到的為準。
                self.observe(&frame, self.viewport_top, false);
                let here = self.viewport_top;
                for anchor in [&mut self.top_frame, &mut self.bottom_frame] {
                    if let Some((_, image)) = anchor.as_mut().filter(|(position, _)| *position == here) {
                        if *image != frame {
                            *image = frame.clone();
                            self.content_revision += 1;
                        }
                    }
                }
                self.previous = Some(frame);
                Ok(ScrollUpdate::Unchanged)
            }
            Motion::Unknown => {
                // 跟上一張接不上：回頭對最下面、最上面那一張再試一次。還是不行，而且
                // 畫面停住了（連兩張一樣），就在整份文件裡找一次（跳回中間某個拍過的
                // 地方）。整份找比較慢，所以等停住才找、同一個畫面只找一次。
                let mut found = self.relocate(&frame);
                if found.is_none() {
                    match &mut self.lost {
                        Some((lost, searched)) if *lost == frame => {
                            if !*searched {
                                *searched = true;
                                found = self.relocate_anywhere(&frame);
                            }
                        }
                        lost => *lost = Some((frame.clone(), false)),
                    }
                }
                if found.is_some() {
                    self.lost = None;
                }
                self.previous = Some(previous);
                match found {
                    Some(position) if self.fits(position) => Ok(self.place(frame, position, false)),
                    Some(_) => Ok(ScrollUpdate::LimitReached),
                    None => Ok(ScrollUpdate::Unmatched),
                }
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

    /// 存出來的圖每變一次就加一。文件沒長、位置沒變時，預覽靠它知道要重畫。
    pub fn content_revision(&self) -> u64 {
        self.content_revision
    }

    /// 有沒有「內容被固定的東西擋著、還沒看到就離開畫面」的缺口：捲回去讓它露出來
    /// 就會補齊。第一個、最後一個畫面裡的固定介面照螢幕上的樣子留著，整條不動的
    /// 直行（側欄、背景）本來就沒有內容，都不算。
    pub fn has_unresolved_patches(&self) -> bool {
        let (first, last) = self.middle();
        first < last && self.unresolved.range(first..last).next().is_some()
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

    /// 預覽用的一小塊。跟 `image` 走同一條路，預覽看到什麼、存出來就是什麼。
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

    fn fits(&self, position: i64) -> bool {
        let new_top = self.top().min(position);
        let new_bottom = self.bottom().max(position + i64::from(self.frame_height));
        within_limits(self.width, (new_bottom - new_top) as u32)
    }

    /// 會捲的那一塊在畫面上從第幾列到第幾列（不含尾）。還沒看過捲動就當整個畫面。
    fn span(&self) -> (usize, usize) {
        match self.moved_rows {
            Some((first, last)) => (first, last + 1),
            None => (0, self.frame_height as usize),
        }
    }

    /// 不屬於第一個、最後一個畫面的列：缺口在這裡才補不回來。
    fn middle(&self) -> (i64, i64) {
        let (first, last) = self.span();
        let from = self.top_frame.as_ref().map_or(self.top(), |frame| frame.0 + last as i64);
        let to = self.bottom_frame.as_ref().map_or(self.bottom(), |frame| frame.0 + first as i64);
        (from, to)
    }

    /// 這一張接在 `position`：記內容、長出新的列、更新狀態。
    fn place(&mut self, frame: RgbaImage, position: i64, continuous: bool) -> ScrollUpdate {
        let (added_top, added_bottom) = self.append_rows(&frame, position);
        self.observe(&frame, position, continuous);
        let left = self.viewport_top;
        self.viewport_top = position;
        if added_top != 0 {
            self.top_frame = Some((position, frame.clone()));
        }
        if added_bottom != 0 {
            self.bottom_frame = Some((position, frame.clone()));
        }
        self.track_unresolved(left);
        if self.recheck {
            // 浮動的東西是後來才認出來的：之前在它底下加進來、已經離開畫面的列也算缺口。
            self.recheck = false;
            let height = i64::from(self.frame_height);
            let gaps: BTreeSet<i64> = (self.top()..self.bottom())
                .filter(|y| !(position..position + height).contains(y) && self.row_has_gap(*y))
                .collect();
            self.unresolved = gaps;
        }
        self.previous = Some(frame);
        self.added_rows += u64::from(added_top) + u64::from(added_bottom);
        if added_top != 0 || added_bottom != 0 {
            self.content_revision += 1;
            ScrollUpdate::Extended { top: added_top, bottom: added_bottom }
        } else {
            ScrollUpdate::Located
        }
    }

    /// 上一個畫面裡、現在已經離開畫面的列：還有只看過固定東西的像素就記下來。
    fn track_unresolved(&mut self, left: i64) {
        let height = i64::from(self.frame_height);
        let now = self.viewport_top..self.viewport_top + height;
        for y in left..left + height {
            if now.contains(&y) || y < self.top() || y >= self.bottom() {
                continue;
            }
            if self.row_has_gap(y) {
                self.unresolved.insert(y);
            } else {
                self.unresolved.remove(&y);
            }
        }
    }

    /// 這一列有沒有看得出來的缺口：連續 8 點以上只在固定的位置看過，而且那一段跟
    /// 左右鄰居不是同一個顏色（一片留白裡的一段留白，就算來源可疑也看不出差別，不算）。
    fn row_has_gap(&self, y: i64) -> bool {
        let width = self.width as usize;
        let row = self.row(y);
        let span = self.span();
        let suspect = |x: usize| {
            self.fills[x] == Fill::None
                && row.state[x] & CONFIRMED == 0
                && self.blocked(span, x, usize::from(row.state[x] & SOURCE_MASK))
        };
        let mut x = 0;
        while x < width {
            if !suspect(x) {
                x += 1;
                continue;
            }
            let start = x;
            while x < width && suspect(x) {
                x += 1;
            }
            if x - start < 8 {
                continue;
            }
            let reference = &row.pixels[start.saturating_sub(1) * 4..];
            let flat = (start..(x + 1).min(width)).all(|at| near(&row.pixels[at * 4..], reference, TOLERANCE));
            if !flat {
                return true;
            }
        }
        false
    }

    /// 「原地變了很多、又在上下顏色不同的邊上」的點。也回報會捲的那一塊上下分成 8 段，
    /// 有幾段原地變了（不管在不在邊上：整個畫面變成一片黑也算）。
    fn changed_edges(&self, frame: &RgbaImage, previous: &RgbaImage) -> (Vec<(u32, u32)>, u32) {
        let width = self.width as usize;
        let stride = width * 4;
        let height = self.frame_height as usize;
        let (now, before) = (frame.as_raw(), previous.as_raw());
        let (first, last) = self.span();
        let mut points = Vec::new();
        // 會捲的那一塊上下分成 8 段，哪幾段有這種點。
        let mut bands = 0_u32;
        let changed = |x: usize, y: usize| {
            let at = y * stride + x * 4;
            self.fixed[y * width + x] < FIXED && !near(&now[at..], &before[at..], CHANGED)
        };
        for y in 0..height {
            if now[y * stride..(y + 1) * stride] == before[y * stride..(y + 1) * stride] {
                continue;
            }
            let mut differing = 0;
            for x in 0..width {
                if !changed(x, y) {
                    continue;
                }
                differing += 1;
                let at = y * stride + x * 4;
                if y > 0 && !near(&now[at..], &now[at - stride..], CHANGED) {
                    points.push((x as u32, y as u32));
                } else if y + 1 < height && !near(&now[at..], &now[at + stride..], CHANGED) && !changed(x, y + 1) {
                    // 邊在下面（往上捲時，變的是每一塊的下緣）：拿下面那一點，它的
                    // 「上面那一點」就是這個變了的點。下面那一點自己也變了的話輪到它再算。
                    points.push((x as u32, y as u32 + 1));
                }
            }
            if differing >= 8 && (first..last).contains(&y) {
                bands |= 1 << ((y - first) * 8 / (last - first));
            }
        }
        (points, bands.count_ones())
    }

    /// 會捲的直行上「上下顏色不同」的點：拿來跟不是上一張的畫面對位置。
    fn content_edges(&self, frame: &RgbaImage) -> Vec<(u32, u32)> {
        let width = self.width as usize;
        let stride = width * 4;
        let now = frame.as_raw();
        let (first, last) = self.span();
        let mut points = Vec::new();
        for y in first.max(1)..last {
            let line = &now[y * stride..(y + 1) * stride];
            let above = &now[(y - 1) * stride..y * stride];
            if line == above {
                continue;
            }
            for x in 0..width {
                let at = x * 4;
                if self.column_moved[x] && self.fixed[y * width + x] < FIXED && !near(&line[at..], &above[at..], CHANGED) {
                    points.push((x as u32, y as u32));
                }
            }
        }
        points
    }

    /// 這些點（和它們上面那一點）在 `reference` 往下幾列的地方還在：回傳最說得通的
    /// 位移和命中的點的範圍 (x0, x1, y0, y1)。說不通、或有另一個差不多說得通的位移
    /// （重複的格線）就不猜。
    fn best_shift(
        &self,
        frame: &RgbaImage,
        reference: &RgbaImage,
        points: &[(u32, u32)],
        allow_zero: bool,
        needed: u32,
    ) -> Option<(i64, [u32; 4])> {
        if points.len() < 24 {
            return None;
        }
        let step = points.len().div_ceil(MAX_SAMPLES);
        let samples: Vec<(u32, u32)> = points.iter().step_by(step).copied().collect();
        let width = self.width as usize;
        let stride = width * 4;
        let height = self.frame_height as i64;
        let limit = height - (height / 10).max(16);
        let (now, then) = (frame.as_raw(), reference.as_raw());
        let size = (limit * 2 + 1) as usize;
        // 畫面每 48 列一條橫帶，分開算：滑鼠停留變色、跳出來的預覽、影片只會弄亂
        // 它所在的那幾條，其他橫帶照樣對得上。
        let bands = (height as usize).div_ceil(BAND_ROWS);
        let mut hits = vec![0_u32; size * bands];
        let mut valid = vec![0_u32; size * bands];
        for &(x, y) in &samples {
            let at = y as usize * stride + x as usize * 4;
            let (pixel, above) = (&now[at..at + 4], &now[at - stride..at - stride + 4]);
            let band = y as usize / BAND_ROWS;
            // 上面那一點也要在畫面裡：來源列 y + delta 至少是 1。
            let lowest = (1 - i64::from(y)).max(-limit);
            let highest = (height - 1 - i64::from(y)).min(limit);
            for delta in lowest..=highest {
                let index = (delta + limit) as usize * bands + band;
                valid[index] += 1;
                let from = (i64::from(y) + delta) as usize * stride + x as usize * 4;
                hits[index] +=
                    u32::from(near(pixel, &then[from..], TOLERANCE) && near(above, &then[from - stride..], TOLERANCE));
            }
        }
        // 每個位移：對上幾點、能對的有幾點、分數。分數是各橫帶「對上的點 − 6 × 對不上
        // 的點」加起來，負的當 0：大致對得上（八成六以上）的橫帶才算分，被弄亂的
        // 橫帶不扣分。清單每一項長得像時，差一整項的位移每條橫帶都有一成多對不上，
        // 幾乎拿不到分。
        let enough = (samples.len() as u32 / 12).max(24);
        let mut totals: Vec<(u32, u32, u32)> = Vec::with_capacity(size);
        for index in 0..size {
            let (mut hit, mut seen, mut score) = (0, 0, 0);
            for band in index * bands..(index + 1) * bands {
                hit += hits[band];
                seen += valid[band];
                score += (hits[band] * 7).saturating_sub(valid[band] * 6);
            }
            totals.push((hit, seen, score));
        }
        let usable = |index: usize| totals[index].1 >= enough && (allow_zero || index as i64 != limit);
        let top = (0..size).filter(|&index| usable(index)).map(|index| totals[index].2).max()?;
        // 分數有最高分一半的都是候選；挑整體對不上的比例最低的。
        let close = |index: usize| usable(index) && totals[index].2 * 2 >= top && totals[index].2 > 0;
        let misses = |index: usize| (u64::from(totals[index].1 - totals[index].0), u64::from(totals[index].1));
        let fewer = |a: usize, b: usize| {
            let ((miss_a, seen_a), (miss_b, seen_b)) = (misses(a), misses(b));
            (miss_a * seen_b, totals[b].0) < (miss_b * seen_a, totals[a].0)
        };
        let mut best: Option<usize> = None;
        for index in (0..size).filter(|&index| close(index)) {
            if best.is_none_or(|current| fewer(index, current)) {
                best = Some(index);
            }
        }
        let best = best?;
        let (hit, seen, _) = totals[best];
        if hit < 24 || hit * 100 < seen * needed {
            return None;
        }
        // 離得遠的另一個候選，分數有它的四分之三、對不上的比例也差不多低（不到兩倍
        // 加百分之一）：重複的格線，分不出來，不猜。（只看對不上的比例不夠：滑鼠停留
        // 讓一大段變色時，真的位移也有三成對不上，隨便一個位移都「差不多」。）每一段只差幾個字的頁面，差一整段的位移會多出幾個
        // 百分點對不上，分得出來。
        let (miss, _) = misses(best);
        let score = u64::from(totals[best].2);
        let rival = (0..size).filter(|&index| close(index) && index.abs_diff(best) > 2).any(|index| {
            let (other, other_seen) = misses(index);
            u64::from(totals[index].2) * 4 >= score * 3
                && other * u64::from(seen) * 100 <= (miss * 200 + u64::from(seen)) * other_seen
        });
        if rival {
            return None;
        }
        let delta = best as i64 - limit;
        let mut reach = [u32::MAX, 0, u32::MAX, 0];
        for &(x, y) in &samples {
            let from = i64::from(y) + delta;
            if from < 1 || from >= height {
                continue;
            }
            let at = y as usize * stride + x as usize * 4;
            let from = from as usize * stride + x as usize * 4;
            if near(&now[at..], &then[from..], TOLERANCE)
                && near(&now[at - stride..], &then[from - stride..], TOLERANCE)
            {
                reach = [reach[0].min(x), reach[1].max(x), reach[2].min(y), reach[3].max(y)];
            }
        }
        Some((delta, reach))
    }

    /// 這一張相對上一張往下捲了幾列（負的是往上）。
    fn motion(&self, frame: &RgbaImage, previous: &RgbaImage) -> Motion {
        let (points, bands) = self.changed_edges(frame, previous);
        if let Some((delta, reach)) = self.best_shift(frame, previous, &points, false, 35) {
            // 很小的一塊自己在跑（跑馬燈、一行字的動畫）不算整頁捲動。
            let overlap = self.frame_height - delta.unsigned_abs() as u32;
            // 靠邊的一欄自己在捲（滾輪落在瀏覽器的直式分頁欄、頁面裡的動態牆）也不算：
            // 跟著走的範圍不到框的 5/16 寬、又沒跨過框的正中間時，旁邊不能有一堆
            // 「有形狀、原地沒變、跟這個位移對不起來」的東西（沒動的頁面）。
            let across = reach[1].saturating_sub(reach[0]);
            let wide = across >= 48.min(self.width / 4)
                && (across * 16 >= self.width * 5
                    || (reach[0]..=reach[1]).contains(&(self.width / 2))
                    || !self.contradicted(frame, previous, delta, |x, _| x < reach[0] || x > reach[1]));
            // 上下也一樣：頁面中間一塊橫幅自己在跑，上下都是沒動的內容。跟著走的範圍
            // 不到重疊部分的一半高時，它上下不能有那種東西。
            let down = reach[3].saturating_sub(reach[2]);
            let tall = down >= 48.min(overlap / 4)
                && (down * 2 >= overlap || !self.contradicted(frame, previous, delta, |_, y| y < reach[2] || y > reach[3]));
            return if wide && tall { Motion::Moved(delta) } else { Motion::Still };
        }
        // 沒有說得通的位移。變的地方上下只占一小段：原地的動畫、跳出來的預覽；
        // 會捲的那一塊上下 8 段有 5 段都變了：跟丟了（一次跳太遠、分不出來的格線）。
        if bands >= 5 {
            Motion::Unknown
        } else {
            Motion::Still
        }
    }

    /// `outside` 指的地方有沒有夠多「有形狀、原地沒變、照這個位移應該要變」的點。
    fn contradicted(
        &self,
        frame: &RgbaImage,
        previous: &RgbaImage,
        delta: i64,
        outside: impl Fn(u32, u32) -> bool,
    ) -> bool {
        let width = self.width as usize;
        let stride = width * 4;
        let height = i64::from(self.frame_height);
        let (now, before) = (frame.as_raw(), previous.as_raw());
        let mut count = 0;
        for y in 1.max(-delta)..height.min(height - delta) {
            let (at, from) = (y as usize * stride, (y + delta) as usize * stride);
            if now[at..at + stride] == before[from..from + stride] {
                continue;
            }
            for x in (0..width).filter(|&x| outside(x as u32, y as u32)) {
                let (at, from) = (at + x * 4, from + x * 4);
                if !near(&now[at..], &now[at - stride..], CHANGED)
                    && near(&now[at..], &before[at..], TOLERANCE)
                    && !near(&now[at..], &before[from..], TOLERANCE)
                {
                    count += 1;
                    if count >= 24 {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// 在最下面、最上面那一張附近找這一張的位置。
    fn relocate(&self, frame: &RgbaImage) -> Option<i64> {
        let points = self.content_edges(frame);
        [&self.bottom_frame, &self.top_frame].into_iter().flatten().find_map(|(position, anchor)| {
            let (delta, _) = self.best_shift(frame, anchor, &points, true, 60)?;
            Some(position + delta).filter(|&found| found != self.viewport_top)
        })
    }

    /// 在整份文件裡找這一張的位置：每隔三分之二個畫面取一段存出來的樣子來對。
    /// 對得上的位置不只一個（重複的內容）就不猜。
    fn relocate_anywhere(&self, frame: &RgbaImage) -> Option<i64> {
        let points = self.content_edges(frame);
        if points.len() < 24 {
            return None;
        }
        let height = i64::from(self.frame_height);
        let stride = self.width as usize * 4;
        let mut window = RgbaImage::new(self.width, self.frame_height);
        let last = self.bottom() - height;
        let mut found: Option<i64> = None;
        let mut top = self.top();
        loop {
            for (y, out) in (top..top + height).zip(window.chunks_exact_mut(stride)) {
                self.render_row(y, out);
            }
            if let Some((delta, _)) = self.best_shift(frame, &window, &points, true, 60) {
                let position = top + delta;
                if (self.top()..=last).contains(&position) {
                    if found.is_some_and(|other| (other - position).abs() > 2) {
                        return None;
                    }
                    found = Some(position);
                }
            }
            if top >= last {
                break;
            }
            top = (top + height * 2 / 3).min(last);
        }
        found.filter(|&position| position != self.viewport_top)
    }

    /// 從「頁面捲了 `delta` 列」學每個螢幕位置是固定的還是跟著捲的。
    fn learn(&mut self, frame: &RgbaImage, previous: &RgbaImage, delta: i64) {
        let width = self.width as usize;
        let stride = width * 4;
        let height = i64::from(self.frame_height);
        let (now, before) = (frame.as_raw(), previous.as_raw());
        self.seen.fill(0);
        let rows = 0.max(-delta)..height.min(height - delta);
        let mut moving = vec![0_u32; width];
        let mut edges = vec![0_u32; width];
        let mut odd = vec![0_u32; width];
        let mut changed = false;
        let mut span_changed = false;
        for y in rows.clone() {
            let y = y as usize;
            let line = &now[y * stride..(y + 1) * stride];
            let stayed = &before[y * stride..(y + 1) * stride];
            let from = (y as i64 + delta) as usize;
            let moved = &before[from * stride..(from + 1) * stride];
            if line == stayed && line == moved {
                continue;
            }
            let to = y as i64 - delta;
            let onward = (0..height).contains(&to).then(|| &now[to as usize * stride..(to as usize + 1) * stride]);
            let mut any_moving = false;
            for x in 0..width {
                let at = x * 4;
                let still = near(&line[at..], &stayed[at..], TOLERANCE);
                let follows = near(&line[at..], &moved[at..], TOLERANCE);
                let index = y * width + x;
                match (still, follows) {
                    // 原地沒變、又跟位移對不起來，像是固定的東西。但如果它原本的樣子也
                    // 出現在往上 delta 列的地方，那它是跟著捲的內容（一片留白），只是
                    // 它捲過來之前被固定的東西蓋著（內容從浮動按鈕下面出來）。
                    (true, false) if onward.is_some_and(|onward| near(&stayed[at..], &onward[at..], TOLERANCE)) => {}
                    (true, false) => {
                        self.seen[index] = SEEN_FIXED;
                        if self.fixed[index] < 3 {
                            self.fixed[index] += 1;
                            if self.fixed[index] == FIXED {
                                changed = true;
                                self.recheck = true;
                            }
                        }
                    }
                    (false, true) => {
                        self.seen[index] = SEEN_MOVING;
                        changed |= self.fixed[index] >= FIXED;
                        self.fixed[index] = 0;
                        moving[x] += 1;
                        any_moving = true;
                        // 上面那一點顏色不同、也跟著走：一段有形狀的東西在捲。
                        if y > 0 && from > 0 {
                            let above = &now[(y - 1) * stride + at..];
                            edges[x] += u32::from(
                                !near(&line[at..], above, CHANGED)
                                    && near(above, &before[(from - 1) * stride + at..], TOLERANCE),
                            );
                        }
                    }
                    (false, false) => {
                        self.seen[index] = SEEN_ODD;
                        odd[x] += 1;
                    }
                    (true, true) => {}
                }
            }
            if any_moving {
                let span = self.moved_rows.map_or((y, y), |(first, last)| (first.min(y), last.max(y)));
                if self.moved_rows != Some(span) {
                    self.moved_rows = Some(span);
                    span_changed = true;
                }
            }
        }
        // 剛捲進畫面的那幾列沒有上一張可以對：會捲的直行上有一排點變了，就是新捲進來
        // 的內容，會捲的那一塊至少到這一列（下面不動的工作列、狀態列不會變）。
        for y in (0..height).filter(|y| !rows.contains(y)) {
            let y = y as usize;
            let line = &now[y * stride..(y + 1) * stride];
            let stayed = &before[y * stride..(y + 1) * stride];
            if line == stayed {
                continue;
            }
            let fresh = (0..width)
                .filter(|&x| moving[x] != 0 && !near(&line[x * 4..], &stayed[x * 4..], CHANGED))
                .take(8)
                .count();
            if fresh >= 8 {
                let span = self.moved_rows.map_or((y, y), |(first, last)| (first.min(y), last.max(y)));
                span_changed |= self.moved_rows != Some(span);
                self.moved_rows = Some(span);
            }
        }
        self.pairs += 1;
        // 整條沒有東西在捲的直行：記下它現在的樣子；還看得到固定花紋的另外記一次。
        let (first, last) = self.span();
        let inside = |y: &i64| (first as i64..last as i64).contains(y);
        let lines = rows.clone().filter(inside).count();
        for x in 0..width {
            // 這條直行有東西在捲：有形狀的東西跟著走，或一大片跟著走（照片的漸層）。
            // 固定的小動畫變回底色也「像是跟著走」，但沒有形狀、也只有一小塊。
            if edges[x] >= 2 || moving[x] as usize >= 48.max(lines / 8) {
                self.column_moved[x] = true;
            }
            if moving[x] != 0 || odd[x] as usize * 50 > lines.max(1) {
                continue;
            }
            let textured =
                rows.clone().filter(inside).filter(|&y| self.seen[y as usize * width + x] == SEEN_FIXED).count();
            self.column_clean[x] += u32::from(textured >= 8.max(lines / 50));
            for y in 0..self.frame_height as usize {
                let at = y * stride + x * 4;
                if self.backdrop[at..at + 4] != now[at..at + 4] {
                    self.backdrop[at..at + 4].copy_from_slice(&now[at..at + 4]);
                    self.column_look[x] = None;
                }
            }
        }
        if span_changed {
            self.column_look.fill(None);
        }
        changed |= span_changed | self.refresh_fills();
        if changed {
            // 哪裡算固定變了：先前記下的缺口重新看一次。
            let stale: Vec<i64> = self.unresolved.iter().copied().filter(|&y| !self.row_has_gap(y)).collect();
            for y in stale {
                self.unresolved.remove(&y);
            }
        }
        self.content_revision += u64::from(changed);
    }

    /// 哪些直行整條固定、要怎麼補。回傳有沒有變。
    ///
    /// 整條固定的直行有兩種：在會捲的那一塊左右兩邊以外的（瀏覽器的側欄）；還有
    /// 過半的時候整條沒有東西在捲、又看得到固定花紋的（網頁的固定背景、固定選單）。
    /// 一片留白的直行不算：它跟著捲也是同一個顏色，當成內容照抄就對了。
    fn refresh_fills(&mut self) -> bool {
        let width = self.width as usize;
        let stride = width * 4;
        let (first, last) = self.span();
        let reach = match (self.column_moved.iter().position(|&moved| moved), self.column_moved.iter().rposition(|&moved| moved))
        {
            (Some(left), Some(right)) => left..right + 1,
            _ => return false,
        };
        let mut side = vec![false; width];
        let mut colors: Vec<u32> = Vec::with_capacity(last - first);
        for x in 0..width {
            side[x] = !reach.contains(&x) || (self.column_clean[x] >= 2 && self.column_clean[x] * 2 >= self.pairs);
            if side[x] && self.column_look[x].is_none() {
                // 最常見的顏色是什麼、占多少。側欄的底是同一個顏色，上面零星有字和圖示；
                // 背景圖每一點都差一點點，沒有哪個顏色占得多。
                colors.clear();
                colors.extend((first..last).map(|y| {
                    let pixel = &self.backdrop[y * stride + x * 4..];
                    u32::from_be_bytes([0, pixel[0] >> 2, pixel[1] >> 2, pixel[2] >> 2])
                }));
                colors.sort_unstable();
                let (mut common, mut most) = (colors[0], 0);
                for run in colors.chunk_by(|a, b| a == b) {
                    if run.len() > most {
                        (common, most) = (run[0], run.len());
                    }
                }
                // 那一組裡面最多的那個確切顏色（陰影邊緣只差一兩階，不能拿它來補）。
                let mut exact: Vec<[u8; 4]> = (first..last)
                    .map(|y| &self.backdrop[y * stride + x * 4..y * stride + x * 4 + 4])
                    .filter(|pixel| u32::from_be_bytes([0, pixel[0] >> 2, pixel[1] >> 2, pixel[2] >> 2]) == common)
                    .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
                    .collect();
                exact.sort_unstable();
                let (mut sample, mut count) = (exact[0], 0);
                for run in exact.chunk_by(|a, b| a == b) {
                    if run.len() > count {
                        (sample, count) = (run[0], run.len());
                    }
                }
                self.column_look[x] = Some((sample, most * 10 >= colors.len() * 4));
            }
        }
        // 一段相連的固定直行裡，零星幾條不一樣的跟著旁邊走（前後各 4 條取多數）。
        let mut fills = vec![Fill::None; width];
        for x in (0..width).filter(|&x| side[x]) {
            let (common, plain) = self.column_look[x].expect("side columns were measured");
            let (mut flat, mut total) = (0, 0);
            for other in (x.saturating_sub(4)..(x + 5).min(width)).filter(|&other| side[other]) {
                total += 1;
                flat += usize::from(self.column_look[other].is_some_and(|look| look.1));
            }
            fills[x] = if flat * 2 > total || (flat * 2 == total && plain) { Fill::Flat(common) } else { Fill::Tile };
        }
        let changed = fills != self.fills;
        self.fills = fills;
        changed
    }

    /// 螢幕上這個位置是不是固定的東西：在會捲的那一塊上下以外，或看過它不跟著捲。
    /// （整條固定的直行另外看 `fills`。）
    #[inline]
    fn blocked(&self, span: (usize, usize), x: usize, y: usize) -> bool {
        y < span.0 || y >= span.1 || self.fixed[y * self.width as usize + x] >= FIXED
    }

    /// 把這一張看到的內容記進文件。還沒在另一個位置確認過的像素，以最新看到的為準
    /// （晚一點才畫出來的圖片）；在兩個不同位置看到一樣就確定，之後不再改
    /// （滑鼠停留跳出來的東西蓋不掉已確定的內容）。固定的東西不記。
    fn observe(&mut self, frame: &RgbaImage, position: i64, classified: bool) {
        let width = self.width as usize;
        let stride = width * 4;
        let (first, last) = self.span();
        let Self { down, up, fixed, seen, fills, .. } = self;
        let gone = |x: usize, y: usize| y < first || y >= last || fixed[y * width + x] >= FIXED;
        let mut changed = false;
        for (y, line) in frame.as_raw().chunks_exact(stride).enumerate() {
            let target = position + y as i64;
            let inside = (first..last).contains(&y);
            // 會捲的那一塊以外（還沒看過它捲的列、底下的狀態列）：只有停在同一個位置
            // 又拍到一張時，把當初在這個位置抄的像素換成新的（上一張還沒畫完）。
            if !inside && classified {
                continue;
            }
            let row = if target >= 0 { &mut down[target as usize] } else { &mut up[(-target - 1) as usize] };
            if !inside {
                for x in 0..width {
                    let at = x * 4;
                    if usize::from(row.state[x]) == y && row.pixels[at..at + 4] != line[at..at + 4] {
                        row.pixels[at..at + 4].copy_from_slice(&line[at..at + 4]);
                        changed = true;
                    }
                }
                continue;
            }
            for x in 0..width {
                let index = y * width + x;
                if fills[x] != Fill::None {
                    continue;
                }
                let at = x * 4;
                let state = row.state[x];
                let source = usize::from(state & SOURCE_MASK);
                // 這個位置看起來是固定的東西：不記。例外是存著的那一點本身就是在可疑的
                // 位置抄的（浮動按鈕蓋著的時候加進來的列）：內容從按鈕下面出來的那一步，
                // 留白的地方「原地沒變、又跟位移對不起來」，看起來像固定的，其實是內容。
                let fixed_here = fixed[index] >= FIXED || (classified && seen[index] == SEEN_FIXED);
                if fixed_here && !(gone(x, source) || fixed[source * width + x] != 0) {
                    continue;
                }
                if !gone(x, source) {
                    if state & CONFIRMED != 0 {
                        continue;
                    }
                    if near(&line[at..], &row.pixels[at..], TOLERANCE) {
                        // 看得出它是跟著捲過來的（原地變了、又跟位移對得上）才算確定：
                        // 一整塊同一個顏色的浮動按鈕在兩個位置看起來也一樣，那不算。
                        if source != y && classified && seen[index] == SEEN_MOVING {
                            row.state[x] |= CONFIRMED;
                        }
                        continue;
                    }
                }
                changed |= row.pixels[at..at + 4] != line[at..at + 4];
                row.pixels[at..at + 4].copy_from_slice(&line[at..at + 4]);
                row.state[x] = y as u16;
            }
        }
        self.content_revision += u64::from(changed);
    }

    /// 這一張超出文件的部分加進來。回傳上面、下面各加了幾列。
    fn append_rows(&mut self, frame: &RgbaImage, position: i64) -> (u32, u32) {
        let stride = self.width as usize * 4;
        let (mut added_top, mut added_bottom) = (0, 0);
        let row_at = |y: usize| Row {
            pixels: frame.as_raw()[y * stride..(y + 1) * stride].to_vec(),
            state: vec![y as u16; self.width as usize],
        };
        for y in 0..self.frame_height as usize {
            if position + y as i64 == self.down.len() as i64 {
                self.down.push(row_at(y));
                added_bottom += 1;
            }
        }
        for y in (0..self.frame_height as usize).rev() {
            if position + y as i64 == -(self.up.len() as i64) - 1 {
                self.up.push(row_at(y));
                added_top += 1;
            }
        }
        (added_top, added_bottom)
    }

    /// 輸出圖的一整列：存的內容，加上始終只看得到固定東西的地方怎麼補。
    fn render_row(&self, y: i64, out: &mut [u8]) {
        let width = self.width as usize;
        let stride = width * 4;
        let row = self.row(y);
        out.copy_from_slice(&row.pixels);
        let (first, last) = self.span();
        let height = i64::from(self.frame_height);
        let top = self.top_frame.as_ref().filter(|(position, _)| (*position..position + last as i64).contains(&y));
        let bottom =
            self.bottom_frame.as_ref().filter(|(position, _)| (position + first as i64..position + height).contains(&y));
        // 中間的列：背景從第一個畫面的下緣接著往下，上下來回鋪，接起來沒有縫。
        let tiled = self.top_frame.as_ref().map(|(position, _)| {
            let period = (last - first) as i64;
            let turn = (period + (y - position - last as i64)).rem_euclid(period * 2);
            first + if turn < period { turn } else { period * 2 - 1 - turn } as usize
        });
        // 固定的直行上，這一列哪幾點跟固定的樣子不一樣；連著不到 48 點的不算（轉圈
        // 動畫、游標留下的零星幾點），當成沒有。
        let mut passing: Vec<bool> = (0..width)
            .map(|x| {
                let source = usize::from(row.state[x] & SOURCE_MASK);
                let behind = source * stride + x * 4;
                self.fills[x] != Fill::None
                    && (first..last).contains(&source)
                    && !near(&row.pixels[x * 4..], &self.backdrop[behind..behind + 4], TOLERANCE)
            })
            .collect();
        let mut x = 0;
        while x < width {
            let run = passing[x..].iter().take_while(|&&on| on).count();
            if run < PASSING_RUN {
                passing[x..x + run].fill(false);
            }
            x += run.max(1);
        }
        for x in 0..width {
            let source = usize::from(row.state[x] & SOURCE_MASK);
            let at = x * 4;
            if self.fills[x] != Fill::None {
                // 整條固定的直行。第一個畫面照螢幕上的樣子（側欄的字、頁首）；最下面
                // 不會捲的那幾列（狀態列）照最後一個畫面；其他的列：加進來那時候跟固定
                // 的樣子不一樣，就是有內容正好經過（全寬的頁尾、橫幅），留著；一樣就補。
                if let Some((position, frame)) = top {
                    let from = (y - position) as usize * stride + at;
                    out[at..at + 4].copy_from_slice(&frame.as_raw()[from..from + 4]);
                    continue;
                }
                if let Some((position, frame)) = bottom.filter(|(position, _)| y >= position + last as i64) {
                    let from = (y - position) as usize * stride + at;
                    out[at..at + 4].copy_from_slice(&frame.as_raw()[from..from + 4]);
                    continue;
                }
                if passing[x] {
                    continue;
                }
                match (self.fills[x], tiled) {
                    (Fill::Flat(color), _) => out[at..at + 4].copy_from_slice(&color),
                    (Fill::Tile, Some(from)) => {
                        let from = from * stride + at;
                        out[at..at + 4].copy_from_slice(&self.backdrop[from..from + 4]);
                    }
                    _ => {}
                }
                continue;
            }
            // 在兩個位置看到一樣的就是內容，不管抄的那個位置後來算不算固定。
            if row.state[x] & CONFIRMED != 0 || !self.blocked((first, last), x, source) {
                continue;
            }
            // 內容被固定的東西擋住、始終沒看到：第一個、最後一個畫面照螢幕上的樣子
            // （頁首在最上面出現一次，浮動按鈕、頁尾在最下面出現一次）。
            if let Some((position, frame)) = top.or(bottom) {
                let from = (y - position) as usize * stride + at;
                out[at..at + 4].copy_from_slice(&frame.as_raw()[from..from + 4]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::scroll_stitch::ScrollStitcher;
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
    fn text(x: u32, y: u32) -> Rgba<u8> {
        let line = y / 24;
        if y % 24 < 12 && noise(line, x / 6) % 3 == 0 {
            let v = noise(line * 7 + y % 24 / 4, x / 6);
            Rgba([(v & 0x7F) as u8, (v >> 8 & 0x7F) as u8, (v >> 16 & 0x7F) as u8, 255])
        } else {
            Rgba([255, 255, 255, 255])
        }
    }

    fn page(height: u32) -> RgbaImage {
        RgbaImage::from_fn(W, height, text)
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

    fn close(a: &Rgba<u8>, b: &Rgba<u8>, tolerance: u8) -> bool {
        near(&a.0, &b.0, tolerance)
    }

    const STEPS: [u32; 12] = [0, 37, 120, 121, 260, 300, 455, 520, 700, 810, 811, 1000];

    // ---- 真實情境的縮小版：整個瀏覽器視窗、固定背景、半透明內容卡 ----

    const BAR: u32 = 30;
    const SIDE: u32 = 80;
    const CARD: (u32, u32) = (200, 500);
    const SIDE_COLOR: Rgba<u8> = Rgba([40, 42, 46, 255]);

    /// 固定在畫面上的星空背景。
    fn star(x: u32, y: u32) -> Rgba<u8> {
        let v = noise(x / 3 + 5000, y / 3);
        if v % 61 == 0 {
            return Rgba([230, 225, 250, 255]);
        }
        Rgba([40 + (v & 0x1F) as u8, 20 + (v >> 8 & 0x1F) as u8, 90 + (v >> 16 & 0x3F) as u8, 255])
    }

    /// 上面 30 列工具列、左邊 80 px 直式分頁欄（都不動）；網頁是固定的星空，中間
    /// 一張內容卡跟著捲。`opacity` 是內容卡的不透明度（百分比）：azu-cat.com 是 96。
    fn browser(scroll: u32, opacity: u32) -> RgbaImage {
        RgbaImage::from_fn(W, H, |x, y| {
            if y < BAR {
                let v = noise(900 + x / 8, y / 6);
                return Rgba([60 + (v & 0x3F) as u8, 60 + (v >> 8 & 0x3F) as u8, 70, 255]);
            }
            if x < SIDE {
                // 每 24 列一個分頁：一小塊圖示和一段字。
                let tab = (y - BAR) / 24;
                if (y - BAR) % 24 < 10 && (8..70).contains(&x) && noise(tab + 300, x / 5) % 2 == 0 {
                    return Rgba([200, 200, 210, 255]);
                }
                return SIDE_COLOR;
            }
            let behind = star(x, y);
            if !(CARD.0..CARD.1).contains(&x) {
                return behind;
            }
            let front = text(x - CARD.0, scroll + y - BAR);
            let mix = |a: u8, b: u8| ((u32::from(a) * opacity + u32::from(b) * (100 - opacity) + 50) / 100) as u8;
            Rgba([mix(front[0], behind[0]), mix(front[1], behind[1]), mix(front[2], behind[2]), 255])
        })
    }

    /// 2027-01-01 使用者在 azu-cat.com/me 用前三版都接不上。原因：內容卡 96% 不透明，
    /// 固定的星空透上來一點點，每捲一次整張卡的像素都差幾階。
    #[test]
    fn a_translucent_card_over_a_fixed_backdrop_is_stitched() {
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in STEPS {
            let update = weaver.push(browser(y, 96)).unwrap();
            assert_ne!(update, ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(weaver.added_rows(), 1000);
        assert_eq!(weaver.dimensions(), (W, H + 1000));
        assert!(!weaver.has_unresolved_patches());
        let image = weaver.image().unwrap();
        // 內容卡：每一列都是那一列的字（背景透上來的那幾階以內）。
        for y in BAR..H + 1000 {
            for x in CARD.0..CARD.1 {
                let wanted = text(x - CARD.0, y - BAR);
                assert!(close(image.get_pixel(x, y), &wanted, 16), "card {x},{y}");
            }
        }
    }

    /// 同一批畫面，第三版（像素要一模一樣）一列都接不上：這就是使用者看到的。
    #[test]
    fn the_exact_match_stitcher_cannot_stitch_the_translucent_card() {
        let mut stitcher = ScrollStitcher::new(W, H).unwrap();
        for y in STEPS {
            stitcher.push(browser(y, 96)).unwrap();
        }
        assert_eq!(stitcher.added_rows(), 0);
    }

    #[test]
    fn browser_chrome_appears_once_and_the_backdrop_has_no_seams() {
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in STEPS {
            weaver.push(browser(y, 96)).unwrap();
        }
        let image = weaver.image().unwrap();
        let first = browser(0, 96);
        // 第一個畫面：工具列、分頁欄、背景照螢幕上的樣子。
        assert_region_equals(&image, &first, 0, W, 0, BAR);
        assert_region_equals(&image, &first, 0, SIDE, BAR, H);
        for x in (SIDE..CARD.0).chain(CARD.1..W) {
            for y in BAR..H {
                assert_eq!(image.get_pixel(x, y), &star(x, y), "backdrop {x},{y}");
            }
        }
        for y in H..H + 1000 {
            // 往下：分頁欄只留底色，分頁的字不重複出現。
            for x in 0..SIDE {
                assert_eq!(image.get_pixel(x, y), &SIDE_COLOR, "side {x},{y}");
            }
            // 背景每一列都是完整的一列星空（左右兩邊同一列），不是東拼西湊的。
            let from = (BAR..H)
                .find(|&s| (SIDE..SIDE + 24).all(|x| image.get_pixel(x, y) == &star(x, s)))
                .unwrap_or_else(|| panic!("row {y} is not a backdrop row"));
            for x in (SIDE..CARD.0).chain(CARD.1..W) {
                assert_eq!(image.get_pixel(x, y), &star(x, from), "backdrop {x},{y}");
            }
        }
        // 背景上下相鄰的列在原圖裡也相鄰（來回鋪，沒有跳接的縫）。
        // （星空每 3 列一格，所以比格子。）
        let source = |y: u32| (BAR..H).find(|&s| (SIDE..SIDE + 24).all(|x| image.get_pixel(x, y) == &star(x, s)));
        for y in H..H + 999 {
            let (a, b) = (source(y).unwrap() / 3, source(y + 1).unwrap() / 3);
            assert!(a.abs_diff(b) <= 1, "seam between rows {y} and {}", y + 1);
        }
    }

    /// 不透明的內容卡（一般網頁）也一樣要對。
    #[test]
    fn an_opaque_card_inside_browser_chrome_is_stitched_exactly() {
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in STEPS {
            assert_ne!(weaver.push(browser(y, 100)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(weaver.added_rows(), 1000);
        let image = weaver.image().unwrap();
        for y in BAR..H + 1000 {
            for x in CARD.0..CARD.1 {
                assert_eq!(image.get_pixel(x, y), &text(x - CARD.0, y - BAR), "card {x},{y}");
            }
        }
    }

    /// 自動捲動一步將近半個畫面。
    #[test]
    fn large_steps_still_connect_the_translucent_card() {
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        let mut y = 0;
        while y <= 1440 {
            assert_ne!(weaver.push(browser(y, 96)).unwrap(), ScrollUpdate::Unmatched, "{y}");
            y += 160;
        }
        assert_eq!(weaver.added_rows(), 1440);
        let image = weaver.image().unwrap();
        for y in BAR..H + 1440 {
            for x in CARD.0..CARD.1 {
                assert!(close(image.get_pixel(x, y), &text(x - CARD.0, y - BAR), 16), "card {x},{y}");
            }
        }
    }

    // ---- 一般網頁 ----

    #[test]
    fn a_plain_page_is_stitched_exactly() {
        let source = page(1400);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in STEPS {
            let update = weaver.push(view(&source, y)).unwrap();
            assert_ne!(update, ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(weaver.added_rows(), 1000);
        assert_eq!(weaver.image().unwrap(), source);
        assert_eq!(weaver.viewport(), (1000, H));
        assert!(!weaver.has_unresolved_patches());
    }

    /// 成品總覽那種頁面：深色底、字少。
    #[test]
    fn a_dark_page_is_stitched_exactly() {
        let dark = |x: u32, y: u32| {
            let line = y / 40;
            if y % 40 < 10 && (60..60 + 40 + noise(line, 7) % 300).contains(&x) && noise(line * 3 + y % 40 / 5, x / 7) % 2 == 0 {
                Rgba([210, 214, 220, 255])
            } else {
                Rgba([24, 26, 30, 255])
            }
        };
        let source = RgbaImage::from_fn(W, 1400, dark);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in STEPS {
            assert_ne!(weaver.push(view(&source, y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(weaver.added_rows(), 1000);
        assert_eq!(weaver.image().unwrap(), source);
    }

    #[test]
    fn scrolling_up_grows_the_image_at_the_top() {
        let source = page(1400);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in [600, 520, 380, 379, 200, 90, 0] {
            assert_ne!(weaver.push(view(&source, y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(weaver.origin(), -600);
        assert_eq!(weaver.viewport(), (0, H));
        assert_eq!(weaver.image().unwrap(), image::imageops::crop_imm(&source, 0, 0, W, 1000).to_image());
    }

    #[test]
    fn going_back_over_seen_content_adds_nothing() {
        let source = page(1400);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in [0, 100, 250, 400] {
            weaver.push(view(&source, y)).unwrap();
        }
        assert_eq!(weaver.push(view(&source, 300)).unwrap(), ScrollUpdate::Located);
        assert_eq!(weaver.push(view(&source, 130)).unwrap(), ScrollUpdate::Located);
        assert_eq!(weaver.added_rows(), 400);
        assert_eq!(weaver.viewport(), (130, H));
        assert_eq!(weaver.image().unwrap(), image::imageops::crop_imm(&source, 0, 0, W, 800).to_image());
    }

    /// 固定的頁首、側欄：頁首在最上面出現一次，下面的內容一列不少。
    #[test]
    fn a_sticky_header_and_a_fixed_sidebar_stay_out_of_the_content() {
        let source = page(1400);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in STEPS {
            let mut frame = view(&source, y);
            cover(&mut frame, 0, 0, W, 40, 1);
            cover(&mut frame, 0, 40, 110, H - 40, 2);
            assert_ne!(weaver.push(frame).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(weaver.added_rows(), 1000);
        let image = weaver.image().unwrap();
        let mut first = view(&source, 0);
        cover(&mut first, 0, 0, W, 40, 1);
        assert_region_equals(&image, &first, 0, W, 0, 40);
        assert_region_equals(&image, &source, 110, W, 40, 1400);
        assert!(!weaver.has_unresolved_patches());
    }

    /// 右下角的浮動按鈕：經過它下面的內容之後在別的位置看得到，不能留下一串按鈕。
    #[test]
    fn a_floating_button_does_not_smear_down_the_page() {
        let source = page(1400);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in STEPS {
            let mut frame = view(&source, y);
            cover(&mut frame, 560, 330, 48, 48, 9);
            assert_ne!(weaver.push(frame).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(weaver.added_rows(), 1000);
        let image = weaver.image().unwrap();
        // 最後一個畫面裡按鈕還在原位；其他地方都是內容。
        assert_region_equals(&image, &source, 0, W, 0, 1000);
        assert_region_equals(&image, &source, 0, 560, 1000, 1400);
        assert_region_equals(&image, &source, 608, W, 1000, 1400);
        let mut last = view(&source, 1000);
        cover(&mut last, 560, 330, 48, 48, 9);
        for y in 330..378 {
            for x in 560..608 {
                assert_eq!(image.get_pixel(x, 1000 + y), last.get_pixel(x, y), "button {x},{y}");
            }
        }
    }

    /// 一整塊同一個顏色的浮動按鈕，自動捲動每一步一樣大：一樣不能留下一串按鈕。
    #[test]
    fn a_solid_floating_button_does_not_smear_with_even_steps() {
        let source = page(1800);
        let button = |frame: &mut RgbaImage| {
            for y in 330..378 {
                for x in 560..608 {
                    frame.put_pixel(x, y, Rgba([220, 50, 50, 255]));
                }
            }
        };
        for step in [37, 160] {
            let mut weaver = ScrollWeaver::new(W, H).unwrap();
            let mut y = 0;
            while y <= step * 8 {
                let mut frame = view(&source, y);
                button(&mut frame);
                assert_ne!(weaver.push(frame).unwrap(), ScrollUpdate::Unmatched, "{y}");
                y += step;
            }
            let end = step * 8;
            assert_eq!(weaver.added_rows(), u64::from(end));
            let image = weaver.image().unwrap();
            assert_region_equals(&image, &source, 0, W, 0, end + 330);
            assert_region_equals(&image, &source, 0, 560, end + 330, end + H);
            assert_region_equals(&image, &source, 608, W, end + 330, end + H);
        }
    }

    /// 固定在角落一直轉的小動畫：不能在長圖留下一點一點的殘影。
    #[test]
    fn a_spinning_indicator_leaves_no_specks() {
        // 內容只在左邊；右邊留白，小動畫浮在留白上。
        let source = RgbaImage::from_fn(W, 1400, |x, y| if x < 520 { text(x, y) } else { Rgba([255, 255, 255, 255]) });
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for (step, y) in STEPS.into_iter().enumerate() {
            let mut frame = view(&source, y);
            for sy in 40..64 {
                for sx in 590..614 {
                    let v = noise(step as u32 * 31 + sy / 3, sx / 3);
                    let shade = [255, 235, 200, 120][(v % 4) as usize];
                    frame.put_pixel(sx, sy, Rgba([shade, shade, 255, 255]));
                }
            }
            assert_ne!(weaver.push(frame).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(weaver.added_rows(), 1000);
        let image = weaver.image().unwrap();
        assert_region_equals(&image, &source, 0, 520, 0, 1400);
        assert_region_equals(&image, &source, 520, W, 64, 1400);
    }

    /// 滑鼠停在頁面上，游標下面那一段一直是反白的；反白跟著游標留在畫面同一個位置。
    #[test]
    fn a_hover_highlight_under_the_cursor_does_not_break_matching() {
        let source = page(1400);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in STEPS {
            let mut frame = view(&source, y);
            for sy in 150..198 {
                for sx in 60..580 {
                    if frame.get_pixel(sx, sy) == &Rgba([255, 255, 255, 255]) {
                        frame.put_pixel(sx, sy, Rgba([255, 251, 204, 255]));
                    }
                }
            }
            assert_ne!(weaver.push(frame).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(weaver.added_rows(), 1000);
        let image = weaver.image().unwrap();
        // 反白沒碰到的地方一點不差。
        assert_region_equals(&image, &source, 0, 60, 0, 1400);
        assert_region_equals(&image, &source, 580, W, 0, 1400);
        assert_region_equals(&image, &source, 0, W, 0, 150);
    }

    /// 只有一小塊在原地變（跑馬燈、跳出來的提示）：不是捲動，不能長。
    #[test]
    fn a_small_change_in_place_is_not_a_scroll() {
        let source = page(1400);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        weaver.push(view(&source, 0)).unwrap();
        weaver.push(view(&source, 100)).unwrap();
        for seed in 0..6 {
            let mut frame = view(&source, 100);
            cover(&mut frame, 300, 200, 40, 30, 50 + seed);
            assert_eq!(weaver.push(frame).unwrap(), ScrollUpdate::Unchanged, "{seed}");
        }
        assert_eq!(weaver.added_rows(), 100);
        assert_eq!(weaver.viewport(), (100, H));
    }

    /// 整頁都是同一個圖樣一直重複：捲了多少分不出來，不猜（猜錯會多長或少長）。
    #[test]
    fn a_perfectly_repeating_pattern_is_not_guessed() {
        let source = RgbaImage::from_fn(W, 1400, |x, y| {
            if y % 40 < 14 && x % 50 < 30 { Rgba([30, 90, 160, 255]) } else { Rgba([255, 255, 255, 255]) }
        });
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        weaver.push(view(&source, 0)).unwrap();
        assert_eq!(weaver.push(view(&source, 100)).unwrap(), ScrollUpdate::Unmatched);
        assert_eq!(weaver.push(view(&source, 220)).unwrap(), ScrollUpdate::Unmatched);
        assert_eq!(weaver.dimensions(), (W, H));
        assert_eq!(weaver.added_rows(), 0);
    }

    /// 清單每一項長得幾乎一樣（框、按鈕都一樣，只有一行小字不同）：要量到真正的位移，
    /// 不能差一整項。azu-cat.com/me 的檔案清單每項 177 px 就是這樣。
    #[test]
    fn a_list_of_look_alike_items_is_stitched_exactly() {
        let source = RgbaImage::from_fn(W, 1600, |x, y| {
            let (item, row) = (y / 59, y % 59);
            if row == 0 || (row > 40 && row < 54 && (500..600).contains(&x) && (row == 41 || row == 53 || x == 500 || x == 599)) {
                return Rgba([120, 90, 200, 255]);
            }
            if (8..20).contains(&row) && (90..260).contains(&x) && noise(item + 40, x / 5) % 2 == 0 {
                return Rgba([50, 50, 60, 255]);
            }
            if (8..50).contains(&row) && (20..70).contains(&x) {
                return Rgba([180, 150, 230, 255]);
            }
            Rgba([250, 247, 255, 255])
        });
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in [0, 59, 118, 180, 355, 531, 590, 767, 944, 1003, 1180] {
            assert_ne!(weaver.push(view(&source, y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(weaver.added_rows(), 1180);
        assert_eq!(weaver.image().unwrap(), image::imageops::crop_imm(&source, 0, 0, W, 1580).to_image());
    }

    /// 圖片晚一點才畫出來：以後來看到的為準。
    #[test]
    fn content_painted_late_replaces_the_placeholder() {
        let source = page(1400);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        weaver.push(view(&source, 0)).unwrap();
        // 捲到 150 的那一張，下面新露出來的一塊還是灰的；再捲下去才畫好。
        let mut early = view(&source, 150);
        for y in 280..380 {
            for x in 200..440 {
                early.put_pixel(x, y, Rgba([228, 228, 228, 255]));
            }
        }
        assert_ne!(weaver.push(early).unwrap(), ScrollUpdate::Unmatched);
        for y in [150, 260, 400, 520] {
            assert_ne!(weaver.push(view(&source, y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert_eq!(weaver.image().unwrap(), image::imageops::crop_imm(&source, 0, 0, W, 920).to_image());
    }

    /// 整個畫面變成一片（切到別的視窗、頁面重新載入的空白）：接不上，已經拼好的不能動。
    #[test]
    fn a_blank_frame_is_unmatched_and_changes_nothing() {
        let source = page(1400);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in [0, 120, 260] {
            weaver.push(view(&source, y)).unwrap();
        }
        let before = weaver.image().unwrap();
        for color in [[0, 0, 0, 255], [255, 255, 255, 255], [40, 44, 52, 255]] {
            assert_eq!(weaver.push(RgbaImage::from_pixel(W, H, Rgba(color))).unwrap(), ScrollUpdate::Unmatched);
        }
        assert_eq!(weaver.image().unwrap(), before);
        assert_eq!(weaver.viewport(), (260, H));
        assert_eq!(weaver.push(view(&source, 300)).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 40 });
    }

    /// 捲完那一張下面幾列還是舊的（還沒重畫），下一張同一個位置才畫好：以後來的為準。
    #[test]
    fn rows_not_repainted_yet_are_fixed_by_the_next_frame_at_the_same_place() {
        let source = page(1400);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        weaver.push(view(&source, 300)).unwrap();
        let mut torn = view(&source, 420);
        let stale = view(&source, 300);
        for y in 330..H {
            for x in 0..W {
                torn.put_pixel(x, y, *stale.get_pixel(x, y));
            }
        }
        assert_eq!(weaver.push(torn).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 120 });
        let revision = weaver.content_revision();
        assert_eq!(weaver.push(view(&source, 420)).unwrap(), ScrollUpdate::Unchanged);
        assert!(weaver.content_revision() > revision, "the preview has to redraw");
        assert_eq!(weaver.image().unwrap(), image::imageops::crop_imm(&source, 0, 300, W, H + 120).to_image());
        let revision = weaver.content_revision();
        assert_eq!(weaver.push(view(&source, 420)).unwrap(), ScrollUpdate::Unchanged);
        assert_eq!(weaver.content_revision(), revision);
    }

    // ---- Codex 審查（第四版第一輪）：舊拼接器擋得住的情況，新的也要擋 ----

    /// 頁面沒動，左邊 160 px 寬、整個高度的一欄自己往上跑（嵌在頁面裡的動態牆；
    /// 或滾輪落在瀏覽器的直式分頁欄上，捲的是分頁清單）：不是整頁捲動，不能長。
    #[test]
    fn a_side_column_scrolling_on_its_own_is_not_a_page_scroll() {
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
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        weaver.push(shot(0)).unwrap();
        for tick in 1..30 {
            let update = weaver.push(shot(tick)).unwrap();
            assert!(!matches!(update, ScrollUpdate::Extended { .. }), "tick {tick}: {update:?}");
        }
        assert_eq!(weaver.added_rows(), 0);
        assert_eq!(weaver.dimensions(), (W, H));
    }

    /// 不動的頁面中間有一塊全寬、占三分之一高的區塊自己往上跑，上下都是沒動的
    /// 內容：不是整頁捲動。
    #[test]
    fn a_banner_moving_between_still_content_is_not_a_page_scroll() {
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
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        weaver.push(shot(0)).unwrap();
        for tick in 1..20 {
            let update = weaver.push(shot(tick)).unwrap();
            assert!(!matches!(update, ScrollUpdate::Extended { .. }), "tick {tick}: {update:?}");
        }
        assert_eq!(weaver.added_rows(), 0);
    }

    /// 浮動按鈕是後來才認出來的：之前在它底下加進來、已經離開畫面的列也要算缺口；
    /// 捲回去看到了才解除。
    #[test]
    fn rows_that_left_before_the_floating_button_was_learned_are_reported() {
        let source = page(1800);
        let shot = |y: u32| {
            let mut frame = view(&source, y);
            cover(&mut frame, 560, 320, 48, 48, 9);
            frame
        };
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        weaver.push(shot(0)).unwrap();
        // 兩次都是跳的（只重疊 50 列），沒有機會認出按鈕。
        assert_eq!(weaver.push(shot(350)).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 350 });
        assert_eq!(weaver.push(shot(700)).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 350 });
        // 連續捲：認出按鈕。第 670～699 列帶著按鈕、已經不在畫面裡。
        for y in [760, 820, 900] {
            assert!(matches!(weaver.push(shot(y)).unwrap(), ScrollUpdate::Extended { .. }), "{y}");
        }
        assert!(weaver.has_unresolved_patches());
        for y in [800, 700, 600, 500, 380, 260, 200] {
            assert_ne!(weaver.push(shot(y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        for y in [400, 620, 840, 900] {
            assert_ne!(weaver.push(shot(y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        assert!(!weaver.has_unresolved_patches());
        let image = weaver.image().unwrap();
        assert_region_equals(&image, &source, 0, W, 400, 1220);
    }

    /// 重疊區裡冒出游標大小的一塊、只出現一張：那幾列之後再被拍到就換回乾淨的。
    /// （之後沒再拍到的話會留著，是已知限制：第三版要第二次一樣的觀察才換，這一版
    /// 以最新看到的為準，純色的浮動按鈕才不會留下一串。）
    #[test]
    fn a_patch_seen_once_is_replaced_when_the_rows_are_seen_again() {
        let source = page(1400);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        weaver.push(view(&source, 100)).unwrap();
        let mut incoming = view(&source, 300);
        for y in 60..68 {
            for x in 80..88 {
                incoming.put_pixel(x, y, Rgba([0, 0, 0, 255]));
            }
        }
        assert_eq!(weaver.push(incoming).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 200 });
        assert_eq!(weaver.push(view(&source, 330)).unwrap(), ScrollUpdate::Extended { top: 0, bottom: 30 });
        assert!(weaver.image().unwrap() == image::imageops::crop_imm(&source, 0, 100, W, 630).to_image());
    }

    /// 固定背景中間的內容卡旁邊有一段留白，上面只有一條細細的分隔線跟著捲。
    /// 留白不是背景，分隔線不能不見、也不能重複。
    #[test]
    fn a_thin_divider_in_a_blank_margin_beside_a_backdrop_is_kept() {
        let white = Rgba([255, 255, 255, 255]);
        let line = Rgba([120, 120, 120, 255]);
        let shot = |y: u32| {
            let mut frame = browser(y, 100);
            for row in BAR..H {
                for x in 160..200 {
                    frame.put_pixel(x, row, if y + row == 900 { line } else { white });
                }
            }
            frame
        };
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in STEPS {
            assert_ne!(weaver.push(shot(y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
        }
        let image = weaver.image().unwrap();
        for y in BAR..H + 1000 {
            for x in 160..200 {
                assert_eq!(*image.get_pixel(x, y), if y == 900 { line } else { white }, "pixel {x},{y}");
            }
        }
    }

    /// 拍了好幾個畫面長之後，一下子跳回中間某個拍過的地方（跟最上面、最下面那一張
    /// 都沒有重疊）：畫面停住之後在整份文件裡找到它，接著捲也接得上。
    #[test]
    fn a_jump_back_into_the_middle_of_the_document_is_found_once_the_view_rests() {
        let source = page(3000);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        let mut y = 0;
        while y <= 2100 {
            assert_ne!(weaver.push(view(&source, y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
            y += 150;
        }
        assert_eq!(weaver.added_rows(), 2100);
        // 還在動的那一張先不找（整份找比較慢）；停住的下一張才找。
        assert_eq!(weaver.push(view(&source, 1000)).unwrap(), ScrollUpdate::Unmatched);
        assert_eq!(weaver.push(view(&source, 1000)).unwrap(), ScrollUpdate::Located);
        assert_eq!(weaver.viewport(), (1000, H));
        assert_eq!(weaver.push(view(&source, 1100)).unwrap(), ScrollUpdate::Located);
        assert_eq!(weaver.added_rows(), 2100);
        assert_eq!(weaver.image().unwrap(), image::imageops::crop_imm(&source, 0, 0, W, 2500).to_image());
    }

    /// 同樣的內容在文件裡出現兩次：分不出是哪一個，不猜。
    #[test]
    fn a_view_that_matches_two_places_in_the_document_is_not_guessed() {
        let unique = page(3000);
        // 第 400～800 列和第 1600～2000 列一模一樣。
        let source = RgbaImage::from_fn(W, 3000, |x, y| {
            *unique.get_pixel(x, if (1600..2000).contains(&y) { y - 1200 } else { y })
        });
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        let mut y = 0;
        while y <= 2550 {
            assert_ne!(weaver.push(view(&source, y)).unwrap(), ScrollUpdate::Unmatched, "{y}");
            y += 150;
        }
        let before = weaver.image().unwrap();
        for _ in 0..3 {
            assert_eq!(weaver.push(view(&source, 400)).unwrap(), ScrollUpdate::Unmatched);
        }
        assert_eq!(weaver.image().unwrap(), before);
    }

    /// 一下子跳太遠，跟前面沒有重疊：接不上就說接不上；捲回來又接得上。
    #[test]
    fn a_jump_with_no_overlap_is_unmatched_until_the_view_returns() {
        let source = page(3000);
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        weaver.push(view(&source, 0)).unwrap();
        weaver.push(view(&source, 150)).unwrap();
        assert_eq!(weaver.push(view(&source, 1500)).unwrap(), ScrollUpdate::Unmatched);
        assert_eq!(weaver.added_rows(), 150);
        assert_ne!(weaver.push(view(&source, 300)).unwrap(), ScrollUpdate::Unmatched);
        assert_eq!(weaver.added_rows(), 300);
        assert_eq!(weaver.image().unwrap(), image::imageops::crop_imm(&source, 0, 0, W, 700).to_image());
    }

    #[test]
    fn the_image_stops_growing_at_the_size_limit() {
        let height = 2000;
        let source = RgbaImage::from_fn(64, 40_000, |x, y| {
            let v = noise(y / 3, x / 4);
            Rgba([(v & 0xFF) as u8, (v >> 8 & 0xFF) as u8, (v >> 16 & 0xFF) as u8, 255])
        });
        let at = |y: u32| image::imageops::crop_imm(&source, 0, y, 64, height).to_image();
        let mut weaver = ScrollWeaver::new(64, height).unwrap();
        let mut y = 0;
        let mut last = ScrollUpdate::Started;
        while y + height <= 40_000 && last != ScrollUpdate::LimitReached {
            last = weaver.push(at(y)).unwrap();
            y += 900;
        }
        assert_eq!(last, ScrollUpdate::LimitReached);
        assert!(weaver.dimensions().1 <= MAX_SCROLL_HEIGHT);
        let kept = weaver.dimensions().1;
        assert_eq!(weaver.image().unwrap(), image::imageops::crop_imm(&source, 0, 0, 64, kept).to_image());
    }

    #[test]
    fn the_preview_shows_what_will_be_saved() {
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        for y in STEPS {
            weaver.push(browser(y, 96)).unwrap();
        }
        let image = weaver.image().unwrap();
        let region = weaver.preview_region(100, 350, 300, 500).unwrap();
        assert_eq!(region, image::imageops::crop_imm(&image, 100, 350, 300, 500).to_image());
        assert!(weaver.preview_region(W, 0, 10, 10).is_none());
        assert!(weaver.preview_region(0, 0, 0, 10).is_none());
        // 超出去的部分裁掉。
        assert_eq!(weaver.preview_region(600, 1390, 100, 100).unwrap().dimensions(), (40, 10));
    }

    #[test]
    fn frames_of_another_size_are_rejected() {
        let mut weaver = ScrollWeaver::new(W, H).unwrap();
        weaver.push(RgbaImage::new(W, H)).unwrap();
        assert!(weaver.push(RgbaImage::new(W, H + 1)).is_err());
        assert!(ScrollWeaver::new(8, 8).is_err());
    }
}
