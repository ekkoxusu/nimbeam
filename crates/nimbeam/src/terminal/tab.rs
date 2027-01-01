//! 一个终端标签在主程序这边的状态：可见的一屏、看回滚时缓存的历史行、选区、超链接和标题。

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use winc_pty::protocol::{Attrs, Cursor, Frame, Line, Modes, Size};
use winc_pty::width::cells;

use crate::runtime::Worker;

/// 看回滚时在可见范围上下各多缓存几屏的历史行（屏）。
const CACHE_SCREENS: usize = 2;

/// 沿软换行向上、向下各查看的显示行数上限。
const WRAP_ROWS: u64 = 1024;

/// 光标换到空行行首以后最多藏多久（250 ms）。
pub const SETTLE: Duration = Duration::from_millis(250);

/// 网格上的一个位置：绝对行号和第几格。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Point {
    pub line: u64,
    pub col: usize,
}

/// 选区按什么单位扩大：单击拖动按字，双击按词，三击按行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Char,
    Word,
    Line,
}

/// 选区。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Point,
    pub head: Point,
    pub unit: Unit,
}

/// 终端不能再用的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TabEnd {
    Exited(i32),
    Disconnected,
}

/// 一个终端标签。
pub struct TermTab {
    pub id: u16,
    pub rows: Vec<Line>,
    pub cursor: Cursor,
    pub modes: Modes,
    pub keyboard: u8,
    pub title: String,
    pub process: String,
    /// Whether a program other than the shell runs.
    pub busy: bool,
    /// The name of a shell on a host that tells what runs in it.
    pub shell: Option<String>,
    /// When the first command line was entered.
    pub entered: Option<Instant>,
    /// A question to the host about the shell, and whether another line was entered since.
    pub watch: Option<(Worker<Option<bool>>, bool)>,
    pub ended: Option<TabEnd>,
    pub typed: bool,
    pub size: Size,
    pub credit_due: bool,
    pub history: (u64, u64),
    pub cleared: u64,
    pub scroll: usize,
    pub scroll_frac: f32,
    pub scroll_rest: f32,
    pub slack: f32,
    cache: BTreeMap<u64, Line>,
    pub requested: Option<(u64, u64)>,
    pub selection: Option<Selection>,
    pub clear_after_copy: bool,
    pub shown: usize,
    pub resizing: Option<Instant>,
    pub settling: Option<(Size, Instant)>,
    pub ahead: bool,
    links: Vec<String>,
    pub cwd: Vec<u8>,
    pub settle: Option<Instant>,
    /// Set when the tab was opened for one command line.
    pub service: Option<super::service::Service>,
}

impl TermTab {
    /// 创建一个空的标签。
    pub fn new(id: u16, size: Size) -> TermTab {
        TermTab {
            id,
            rows: vec![Line::default(); usize::from(size.rows)],
            cursor: Cursor {
                visible: true,
                ..Cursor::default()
            },
            modes: Modes::default(),
            keyboard: 0,
            title: String::new(),
            process: String::new(),
            busy: false,
            shell: None,
            entered: None,
            watch: None,
            ended: None,
            typed: false,
            size,
            credit_due: false,
            history: (0, 0),
            cleared: 0,
            scroll: 0,
            scroll_frac: 0.0,
            scroll_rest: 0.0,
            slack: 0.0,
            cache: BTreeMap::new(),
            requested: None,
            selection: None,
            clear_after_copy: false,
            shown: 0,
            resizing: None,
            settling: None,
            ahead: false,
            links: Vec::new(),
            cwd: Vec::new(),
            settle: None,
            service: None,
        }
    }

    /// 应用一帧。
    pub fn apply(&mut self, frame: Frame) {
        let rows = usize::from(frame.rows);
        let same_screen = frame.modes.has(Modes::ALT_SCREEN) == self.modes.has(Modes::ALT_SCREEN);
        let scrolled = self.scroll > 0 || self.scroll_frac > 0.0;
        let height_changing = self.rows.len() != rows || self.grid_rows() != self.rows.len();
        let anchor =
            (scrolled && same_screen && !frame.full && height_changing).then(|| self.top());
        if frame.full || self.rows.len() != rows {
            self.rows = vec![Line::default(); rows];
        }
        if frame.full {
            self.cache.clear();
            self.requested = None;
            self.selection = None;
            let old = self.history.1.saturating_sub(self.history.0).max(1);
            let new = frame.history.1.saturating_sub(frame.history.0);
            self.scroll = if same_screen {
                (self.scroll as u128 * u128::from(new) / u128::from(old)) as usize
            } else {
                0
            };
            self.scroll_frac = 0.0;
        } else if !same_screen {
            self.selection = None;
            self.scroll = 0;
            self.scroll_frac = 0.0;
            self.scroll_rest = 0.0;
        } else if scrolled && anchor.is_none() {
            let grown = frame.history.1.saturating_sub(self.history.1);
            self.scroll += grown as usize;
        }
        self.rows.rotate_left(usize::from(frame.scroll).min(rows));
        for (row, line) in frame.lines {
            if let Some(slot) = self.rows.get_mut(usize::from(row)) {
                *slot = line;
            }
        }
        let moved = (frame.cursor.row, frame.cursor.col) != (self.cursor.row, self.cursor.col);
        self.cursor = frame.cursor;
        let blank = self.cursor.col == 0
            && !frame.modes.has(Modes::ALT_SCREEN)
            && self
                .rows
                .get(usize::from(self.cursor.row))
                .is_none_or(|line| line.text.trim().is_empty());
        self.settle = match self.settle {
            _ if !blank || frame.full => None,
            Some(at) => Some(at),
            None => moved.then(Instant::now),
        };
        self.modes = frame.modes;
        self.keyboard = frame.keyboard;
        self.history = frame.history;
        self.cleared = frame.cleared;
        if let Some(line) = anchor {
            self.scroll = self
                .max_scroll()
                .saturating_sub(self.display_of(line) as usize);
        }
        self.clamp_scroll();
        self.prune();
    }

    pub fn set_link(&mut self, id: u16, uri: String) {
        let index = usize::from(id).saturating_sub(1);
        if self.links.len() <= index {
            self.links.resize(index + 1, String::new());
        }
        self.links[index] = uri;
    }

    pub fn link(&self, id: u16) -> Option<&String> {
        let uri = self.links.get(usize::from(id).checked_sub(1)?)?;
        (!uri.is_empty()).then_some(uri)
    }

    /// 标签上显示的名字：程序设的标题、前台进程名，都没有时是 "Terminal"。
    pub fn label(&self) -> &str {
        if let Some(service) = &self.service {
            service.title.as_ref().unwrap_or(&service.command)
        } else if !self.title.is_empty() {
            &self.title
        } else if !self.process.is_empty() {
            &self.process
        } else {
            nimbeam_locale::t!("Terminal")
        }
    }

    pub fn grid_rows(&self) -> usize {
        if self.shown == 0 {
            self.rows.len()
        } else {
            self.shown
        }
    }

    pub fn set_view_size(&mut self, rows: usize, slack: f32) {
        let anchor = (self.grid_rows() != rows && (self.scroll > 0 || self.scroll_frac > 0.0))
            .then(|| self.view_top());
        self.shown = rows;
        self.slack = slack;
        if let Some(top) = anchor {
            self.scroll = self.max_scroll().saturating_sub(top as usize);
            self.clamp_scroll();
        }
    }

    pub fn top(&self) -> u64 {
        self.history.0 + self.view_top()
    }

    pub fn line(&self, line: u64) -> Option<&Line> {
        if line >= self.history.1 {
            self.rows.get((line - self.history.1) as usize)
        } else {
            self.cache.get(&line)
        }
    }

    pub fn max_scroll(&self) -> usize {
        if self.modes.has(Modes::ALT_SCREEN) {
            return 0;
        }
        self.preview_end().saturating_sub(self.grid_rows() as u64) as usize
    }

    pub fn clamp_scroll(&mut self) {
        let max = self.max_scroll();
        self.scroll = self.scroll.min(max);
        if self.scroll == max {
            self.scroll_frac = 0.0;
        }
    }

    pub fn scroll_position(&self) -> (f64, f64) {
        let max = self.max_scroll();
        let limit = (max as f64 - f64::from(self.slack)).max(0.0);
        let position = if self.scroll >= max {
            limit
        } else {
            self.scroll as f64 + f64::from(self.scroll_frac)
        };
        (position, limit)
    }

    pub fn set_scroll_position(&mut self, position: f64) {
        let max = self.max_scroll();
        let (_, limit) = self.scroll_position();
        let position = position.clamp(0.0, limit);
        if position >= limit {
            self.scroll = max;
            self.scroll_frac = 0.0;
        } else {
            self.scroll = position.floor() as usize;
            self.scroll_frac = (position - position.floor()) as f32;
        }
    }

    pub fn viewport(&self) -> (u64, f32) {
        let top = self.view_top();
        if top == 0 || self.modes.has(Modes::ALT_SCREEN) {
            return (top, 0.0);
        }
        let shift = self.scroll_frac + self.slack;
        if shift <= 0.0 {
            return (top, 0.0);
        }
        let above = shift.ceil();
        match top.checked_sub(above as u64) {
            Some(first) => (first, above - shift),
            None => (0, 0.0),
        }
    }

    pub fn store_history(&mut self, start: u64, lines: Vec<Line>) {
        for (i, line) in lines.into_iter().enumerate() {
            self.cache.insert(start + i as u64, line);
        }
        self.requested = None;
        self.prune();
    }

    fn wanted(&self, screens: u64) -> Vec<(u64, u64)> {
        let rows = self.grid_rows() as u64;
        let top = self.view_top();
        let margin = rows * screens;
        let from = top.saturating_sub(margin.max(2));
        let to = (top + rows + margin.max(1)).min(self.display_len());
        let first = (self.history.0 + from).max(self.history.0);
        let last = (self.history.0 + to).min(self.history.1);
        if first < last {
            vec![(first, last)]
        } else {
            Vec::new()
        }
    }

    pub fn missing(&self) -> Option<(u64, u64)> {
        let screens = if self.scroll > 0 || self.scroll_frac > 0.0 {
            CACHE_SCREENS as u64
        } else {
            u64::from(self.ahead)
        };
        self.wanted(screens).into_iter().find_map(|(start, end)| {
            let first = (start..end).find(|l| !self.cache.contains_key(l))?;
            let last = (first..end)
                .take_while(|l| !self.cache.contains_key(l))
                .last()?;
            Some((first, last + 1))
        })
    }

    fn prune(&mut self) {
        if self.cache.is_empty() {
            return;
        }
        let mut keep = self.wanted(CACHE_SCREENS as u64 + 1);
        if let Some(s) = self.selection {
            let (from, to) = (
                s.anchor.line.min(s.head.line),
                s.anchor.line.max(s.head.line),
            );
            keep.push((from, to.saturating_add(1)));
        }
        keep.sort_unstable();
        let mut stale = Vec::new();
        let mut from = 0;
        for (start, end) in keep {
            if start > from {
                stale.extend(self.cache.range(from..start).map(|(&line, _)| line));
            }
            from = from.max(end);
        }
        stale.extend(self.cache.range(from..).map(|(&line, _)| line));
        for line in stale {
            self.cache.remove(&line);
        }
    }

    fn preview_end(&self) -> u64 {
        let len = self.display_len();
        let grid = self.grid_rows() as u64;
        if grid == self.rows.len() as u64 || self.rows.is_empty() {
            return len;
        }
        let screen = self.history.1.saturating_sub(self.history.0);
        if self.modes.has(Modes::ALT_SCREEN) {
            return screen + grid;
        }
        let last_content = self
            .rows
            .iter()
            .rposition(|line| !line.text.is_empty() || line.wrapped);
        let cursor = usize::from(self.cursor.row);
        let cursor = last_content
            .filter(|_| !self.cursor.visible)
            .map_or(cursor, |last| cursor.min(last));
        let used = last_content
            .map_or(0, |i| i + 1)
            .max(cursor + 1)
            .min(self.rows.len());
        let last = screen + used as u64;
        let cursor = screen + cursor as u64;
        let floor = self
            .cleared
            .clamp(self.history.0, self.history.1)
            .saturating_sub(self.history.0);
        last.max(floor + grid).min(cursor + grid)
    }

    pub fn display_len(&self) -> u64 {
        self.history.1 + self.rows.len() as u64 - self.history.0
    }

    pub fn display_of(&self, line: u64) -> u64 {
        line.saturating_sub(self.history.0)
    }

    pub fn row_at(&self, d: u64) -> Option<u64> {
        (d < self.display_len()).then_some(self.history.0 + d)
    }

    pub fn view_top(&self) -> u64 {
        self.preview_end()
            .saturating_sub(self.grid_rows() as u64 + self.scroll as u64)
    }

    pub fn rows_from(&self, first: u64, count: u64) -> Vec<u64> {
        (first..first + count)
            .map_while(|d| self.row_at(d))
            .collect()
    }

    pub fn scroll_to(&mut self, line: u64, at: u64) {
        self.scroll_frac = 0.0;
        let rows = self.grid_rows() as u64;
        let target = self
            .display_of(line)
            .saturating_sub(at.min(rows.saturating_sub(1)));
        let bottom = self.preview_end().saturating_sub(rows);
        self.scroll = bottom.saturating_sub(target) as usize;
        self.clamp_scroll();
    }

    pub fn reveal(&mut self, line: u64) {
        let rows = self.grid_rows() as u64;
        let top = self.view_top();
        let d = self.display_of(line);
        if d < top || d >= top + rows {
            self.scroll_to(line, rows / 3);
        }
    }

    pub fn selection_range(&self) -> Option<(Point, Point)> {
        let s = self.selection?;
        let (from, to) = if s.anchor <= s.head {
            (s.anchor, s.head)
        } else {
            (s.head, s.anchor)
        };
        let range = match s.unit {
            Unit::Char => (from, to),
            Unit::Word => {
                let start = self.word_at(from).map_or_else(
                    || Point {
                        col: self
                            .char_span(from.line, from.col)
                            .map_or(from.col, |(s, _)| s),
                        ..from
                    },
                    |(start, _)| start,
                );
                let end = self.word_at(to).map_or_else(
                    || Point {
                        col: self
                            .char_span(to.line, to.col)
                            .map_or_else(|| to.col.saturating_add(1), |(_, e)| e),
                        ..to
                    },
                    |(_, end)| end,
                );
                (start, end)
            }
            Unit::Line => (
                Point {
                    line: self.logical_rows(from.line, WRAP_ROWS).0,
                    col: 0,
                },
                Point {
                    line: self.logical_rows(to.line, WRAP_ROWS).1,
                    col: usize::MAX,
                },
            ),
        };
        (range.0 < range.1).then_some(range)
    }

    pub fn selected_cols(&self, line: u64) -> Option<(usize, usize)> {
        let (from, to) = self.selection_range()?;
        if line < from.line || line > to.line {
            return None;
        }
        let start = if line == from.line { from.col } else { 0 };
        let end = if line == to.line { to.col } else { usize::MAX };
        (start < end).then_some((start, end))
    }

    pub fn char_boundary(&self, line: u64, at: f32) -> usize {
        if at <= 0.0 {
            return 0;
        }
        match self.char_span(line, at.floor() as usize) {
            Some((start, end)) if at < (start + end) as f32 * 0.5 => start,
            Some((_, end)) => end,
            None => at.round() as usize,
        }
    }

    fn char_span(&self, line: u64, col: usize) -> Option<(usize, usize)> {
        let row = self.line(line)?;
        let cells = cell_chars(&row.text);
        let &(start, width, _) = cells.iter().find(|&&(start, w, _)| col < start + w)?;
        Some((start, start + width))
    }

    pub fn selected_text(&self) -> Result<Option<String>, (u64, u64)> {
        self.text_of_selection(false)
    }

    pub fn selected_text_lossy(&self) -> Option<String> {
        self.text_of_selection(true).ok().flatten()
    }

    fn text_of_selection(&self, lossy: bool) -> Result<Option<String>, (u64, u64)> {
        let Some((mut from, to)) = self.selection_range() else {
            return Ok(None);
        };
        if to.line < self.history.0 {
            return Ok(None);
        }
        if from.line < self.history.0 {
            from = Point {
                line: self.history.0,
                col: 0,
            };
        }
        if !lossy {
            let mut missing = (from.line..=to.line).filter(|&l| self.line(l).is_none());
            if let Some(first) = missing.next() {
                let last = missing.next_back().unwrap_or(first);
                return Err((first, last + 1));
            }
        }
        let mut text = String::new();
        for l in from.line..=to.line {
            let Some(line) = self.line(l) else { continue };
            let start = if l == from.line { from.col } else { 0 };
            let end = if l == to.line { to.col } else { usize::MAX };
            let part = cells_text(line, start, end);
            if line.wrapped && l != to.line {
                let filler = line
                    .runs
                    .last()
                    .is_some_and(|r| r.style.attrs.has(Attrs::FILLER));
                let part = match filler {
                    true => part.strip_suffix(' ').unwrap_or(&part),
                    false => &part,
                };
                text.push_str(part);
            } else {
                text.push_str(part.trim_end_matches(' '));
                if l != to.line {
                    text.push('\n');
                }
            }
        }
        Ok(Some(text))
    }

    pub fn select_all(&mut self) {
        let last = (0..self.rows.len())
            .rev()
            .find(|&r| !self.rows[r].trimmed().is_empty())
            .unwrap_or(0);
        self.selection = Some(Selection {
            anchor: Point {
                line: self.history.0,
                col: 0,
            },
            head: Point {
                line: self.history.1 + last as u64,
                col: usize::MAX,
            },
            unit: Unit::Char,
        });
    }

    pub fn word_at(&self, point: Point) -> Option<(Point, Point)> {
        let line = self.line(point.line)?;
        let cells = cell_chars(&line.text);
        let at = cells.iter().position(|&(col, w, _)| point.col < col + w)?;
        if !is_word(cells[at].2) {
            return None;
        }
        let mut start = at;
        while start > 0 && is_word(cells[start - 1].2) {
            start -= 1;
        }
        let mut end = at;
        while end + 1 < cells.len() && is_word(cells[end + 1].2) {
            end += 1;
        }
        let mut from = Point {
            line: point.line,
            col: cells[start].0,
        };
        let (col, w, _) = cells[end];
        let mut to = Point {
            line: point.line,
            col: col + w,
        };
        let mut reached = start == 0;
        while reached && from.line > self.history.0 && point.line - from.line < WRAP_ROWS {
            let Some(above) = self.line(from.line - 1).filter(|line| line.wrapped) else {
                break;
            };
            let cells = cell_chars(&above.text);
            let word = cells
                .iter()
                .rev()
                .take_while(|cell| is_word(cell.2))
                .count();
            if word == 0 {
                break;
            }
            from = Point {
                line: from.line - 1,
                col: cells[cells.len() - word].0,
            };
            reached = word == cells.len();
        }
        let mut row = line;
        let mut reached = end + 1 == cells.len();
        while reached && row.wrapped && to.line - point.line < WRAP_ROWS {
            let Some(below) = self.line(to.line + 1) else {
                break;
            };
            let cells = cell_chars(&below.text);
            let word = cells.iter().take_while(|cell| is_word(cell.2)).count();
            if word == 0 {
                break;
            }
            let (col, w, _) = cells[word - 1];
            to = Point {
                line: to.line + 1,
                col: col + w,
            };
            reached = word == cells.len();
            row = below;
        }
        Some((from, to))
    }

    /// `line` 所在的软换行段落的首行和末行，向上、向下各最多查看 `cap` 行。
    pub fn logical_rows(&self, line: u64, cap: u64) -> (u64, u64) {
        let wraps = |l: u64| self.line(l).is_some_and(|row| row.wrapped);
        let mut first = line;
        while first > self.history.0 && line - first < cap && wraps(first - 1) {
            first -= 1;
        }
        let mut last = line;
        while last - line < cap && wraps(last) && self.line(last + 1).is_some() {
            last += 1;
        }
        (first, last)
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(
            c,
            '/' | '.' | '-' | '_' | '~' | ':' | '@' | '%' | '+' | '=' | '#'
        )
}

pub(crate) fn cell_chars(text: &str) -> Vec<(usize, usize, char)> {
    let mut out = Vec::with_capacity(text.len());
    let mut col = 0;
    for (c, w) in cells(text) {
        if w == 0 {
            continue;
        }
        out.push((col, w, c));
        col += w;
    }
    out
}

pub(crate) fn cells_text(line: &Line, start: usize, end: usize) -> String {
    let mut out = String::new();
    let mut col = 0;
    let mut inside = false;
    for (c, w) in cells(&line.text) {
        if w == 0 {
            if inside {
                out.push(c);
            }
            continue;
        }
        inside = col + w > start && col < end;
        if inside {
            out.push(c);
        }
        col += w;
    }
    out
}

pub(crate) fn logical_text(line: &Line) -> &str {
    let filler =
        line.wrapped && (line.runs.last()).is_some_and(|run| run.style.attrs.has(Attrs::FILLER));
    if filler {
        line.text.strip_suffix(' ').unwrap_or(&line.text)
    } else {
        &line.text
    }
}

pub(crate) fn col_at(text: &str, byte: usize) -> usize {
    let mut seen = 0;
    let mut col = 0;
    for (c, width) in cells(text) {
        if seen >= byte {
            break;
        }
        seen += c.len_utf8();
        col += width;
    }
    col
}

#[cfg(test)]
mod tests;
