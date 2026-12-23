//! The whole window: the conversation above, the input below. Everything is laid out again when the size changes.

use crate::style::{cut, dim, fit, width, wrap};
use std::io::Write;

/// Own page, no automatic line breaks, and the mouse for scrolling and copying.
const ENTER: &str = "\x1b[?1049h\x1b[?7l\x1b[?1000h\x1b[?1002h\x1b[?1006h";
/// Gives the terminal back as it was.
pub const LEAVE: &str = "\x1b[?1006l\x1b[?1002l\x1b[?1000l\x1b[?7h\x1b[?25h\x1b[?1049l";

/// Lays out one part of the conversation for a window of this many columns and rows.
type Layout = Box<dyn Fn(usize, usize) -> Vec<String>>;

struct Part {
    layout: Layout,
    lines: Vec<String>,
}

type Spot = (usize, usize);

pub struct Screen<W: Write> {
    out: W,
    /// Columns of the conversation, without the panel.
    pub cols: usize,
    pub rows: usize,
    /// Columns of the whole window, and of the panel at its right; 0 without one.
    pub full: usize,
    pub side: usize,
    log: Vec<Part>,
    /// Lines in `log`.
    count: usize,
    /// How many lines the view is above the newest one.
    pub up: usize,
    /// What the terminal shows now; empty when unknown.
    frame: Vec<String>,
    /// The same without the panel, for copying.
    page: Vec<String>,
    cursor: Spot,
    entered: bool,
    /// Lines above everything else, for the tabs.
    pub top: usize,
    /// Text marked with the mouse: where it began and where it ends, as row and column.
    mark: Option<(Spot, Spot)>,
}

/// A conversation that is not on the screen now.
#[derive(Default)]
pub struct Page {
    log: Vec<Part>,
    count: usize,
    up: usize,
    side: usize,
    /// The window it was laid out for.
    window: Spot,
}

impl<W: Write> Screen<W> {
    pub fn new(out: W, (cols, rows): (u16, u16)) -> Self {
        Screen {
            out,
            cols: cols.max(20) as usize,
            rows: rows.max(3) as usize,
            full: cols.max(20) as usize,
            side: 0,
            log: vec![],
            count: 0,
            up: 0,
            frame: vec![],
            page: vec![],
            cursor: (0, 0),
            entered: false,
            top: 0,
            mark: None,
        }
    }

    /// Shows another conversation and puts the one that was here into `page`.
    pub fn swap(&mut self, page: &mut Page) {
        let window = (self.full, self.rows);
        std::mem::swap(&mut self.log, &mut page.log);
        std::mem::swap(&mut self.count, &mut page.count);
        std::mem::swap(&mut self.up, &mut page.up);
        std::mem::swap(&mut self.side, &mut page.side);
        let before = std::mem::replace(&mut page.window, window);
        self.cols = self.full.saturating_sub(self.side).max(20);
        if before != window {
            self.lay_out();
        }
    }

    /// Adds a part that knows how to lay itself out. It appears with the next `draw`.
    pub fn add(&mut self, layout: impl Fn(usize, usize) -> Vec<String> + 'static) {
        let lines = layout(self.cols, self.rows);
        self.count += lines.len();
        // Someone reading further up stays where they are.
        if self.up > 0 {
            self.up += lines.len();
        }
        self.log.push(Part { layout: Box::new(layout), lines });
    }

    /// Text that wraps, with `lead` before its first line.
    pub fn text(&mut self, lead: &str, text: &str) {
        let (lead, text) = (lead.to_string(), text.to_string());
        self.add(move |cols, _| {
            let lines = text.split('\n').flat_map(|l| wrap(l, cols.saturating_sub(4)));
            let lead = |i| if i == 0 { lead.as_str() } else { "  " };
            lines.enumerate().map(|(i, l)| format!("{}{l}", lead(i)).trim_end().to_string()).collect()
        });
    }

    /// One empty line, unless there is one already.
    pub fn gap(&mut self) {
        if self.log.last().and_then(|p| p.lines.last()).is_some_and(|l| !l.is_empty()) {
            self.add(|_, _| vec![String::new()]);
        }
    }

    pub fn clear(&mut self) {
        self.log.clear();
        (self.count, self.up) = (0, 0);
    }

    pub fn scroll(&mut self, lines: isize) {
        self.up = self.up.saturating_add_signed(lines);
        self.mark = None;
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        (self.full, self.rows) = (cols.max(20) as usize, rows.max(3) as usize);
        self.cols = self.full.saturating_sub(self.side).max(20);
        self.lay_out();
    }

    /// Makes room for a panel this wide, or takes it away with 0.
    pub fn set_side(&mut self, side: usize) {
        if side != self.side {
            self.side = side;
            self.cols = self.full.saturating_sub(side).max(20);
            self.lay_out();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.log.is_empty()
    }

    fn lay_out(&mut self) {
        for p in &mut self.log {
            p.lines = (p.layout)(self.cols, self.rows);
        }
        self.count = self.log.iter().map(|p| p.lines.len()).sum();
        self.frame.clear();
        self.mark = None;
    }

    /// `head` comes before the conversation and `live` after it; `footer` stays at the bottom.
    pub fn draw(
        &mut self,
        head: &[String],
        live: &[String],
        footer: &[String],
        cursor: Spot,
        side: &[String],
        tabs: &[String],
    ) {
        self.top = tabs.len();
        let rows = self.rows - self.top;
        let skip = footer.len().saturating_sub(rows);
        let footer = &footer[skip..];
        let space = rows - footer.len();
        let total = head.len() + self.count + live.len();
        self.up = self.up.min(total.saturating_sub(space));

        let mut page: Vec<String> = Vec::with_capacity(self.rows);
        if self.log.is_empty() && tabs.is_empty() && head.len() + live.len() <= space {
            // Nothing said yet: the start screen stands in the middle.
            let wide = head.iter().map(|l| width(l)).max().unwrap_or(0);
            let left = " ".repeat(self.cols.saturating_sub(wide + 2) / 2);
            page.resize((space - head.len()).saturating_sub(live.len().max(2)) / 2, String::new());
            let lines = head.iter().chain(live);
            page.extend(lines.map(|l| if l.is_empty() { String::new() } else { format!("{left}{l}") }));
        } else {
            let mut first = total.saturating_sub(space + self.up);
            for lines in std::iter::once(head).chain(self.log.iter().map(|p| &p.lines[..])).chain([live]) {
                let from = first.min(lines.len());
                first -= from;
                page.extend(lines[from..].iter().take(space - page.len()).cloned());
                if page.len() == space {
                    break;
                }
            }
        }
        page.resize(space, String::new());
        page.extend(footer.iter().cloned());
        let mut page: Vec<String> = page.iter().map(|l| fit(l, self.cols)).collect();
        for (row, from, to) in self.marked() {
            if let Some(l) = row.checked_sub(self.top).and_then(|r| page.get_mut(r)) {
                *l = cut(l, from, to).0;
            }
        }
        if self.side > 0 {
            let blank = String::new();
            let full = page.iter().enumerate().map(|(i, l)| {
                let room = " ".repeat(self.cols.saturating_sub(width(l)));
                let s = fit(side.get(i).unwrap_or(&blank), self.side.saturating_sub(4));
                format!("{l}{room}{}  {s}", dim("│")).trim_end().to_string()
            });
            let full = full.collect();
            self.page = std::mem::replace(&mut page, full);
        } else {
            self.page = page.clone();
        }
        if self.top > 0 {
            let tabs: Vec<String> = tabs.iter().map(|l| fit(l, self.full)).collect();
            self.page.splice(0..0, tabs.iter().cloned());
            page.splice(0..0, tabs);
        }
        let row = (self.top + space + cursor.0.saturating_sub(skip)).min(self.rows - 1);
        let cursor = (row, cursor.1.min(self.cols - 1));
        if page == self.frame && cursor == self.cursor {
            return;
        }

        // The terminal shows everything between the first and last mark at once, so nothing flickers.
        let mut s = String::from("\x1b[?2026h\x1b[?25l");
        if !std::mem::replace(&mut self.entered, true) {
            s += ENTER;
        }
        let new = self.frame.len() != page.len();
        if new {
            s += "\x1b[2J";
        }
        // Only lines that changed are sent: typing rewrites one.
        for (i, l) in page.iter().enumerate() {
            if new && !l.is_empty() || !new && *l != self.frame[i] {
                s += &format!("\x1b[{};1H{l}\x1b[K", i + 1);
            }
        }
        s += &format!("\x1b[{};{}H\x1b[?25h\x1b[?2026l", cursor.0 + 1, cursor.1 + 1);
        let _ = self.out.write_all(s.as_bytes());
        let _ = self.out.flush();
        (self.frame, self.cursor) = (page, cursor);
    }

    // ---- marking text with the mouse --------------------------------------------------------

    pub fn mark_from(&mut self, at: Spot) {
        self.mark = Some((at, at));
    }

    pub fn mark_to(&mut self, at: Spot) {
        if let Some(m) = &mut self.mark {
            m.1 = at;
        }
    }

    pub fn unmark(&mut self) {
        self.mark = None;
    }

    /// Row, first column and last column of every marked line.
    fn marked(&self) -> Vec<(usize, usize, usize)> {
        let Some((a, b)) = self.mark.filter(|(a, b)| a != b) else { return vec![] };
        let (a, b) = (a.min(b), a.max(b));
        let from = |r| if r == a.0 { a.1 } else { 0 };
        let to = |r| if r == b.0 { b.1 + 1 } else { usize::MAX };
        (a.0..=b.0).map(|r| (r, from(r), to(r))).collect()
    }

    pub fn marked_text(&self) -> Option<String> {
        let lines: Vec<String> = self
            .marked()
            .into_iter()
            .filter_map(|(r, from, to)| Some(cut(self.page.get(r)?, from, to).1.trim_end().to_string()))
            .collect();
        let text = lines.join("\n").trim_matches('\n').to_string();
        (!text.trim().is_empty()).then_some(text)
    }

    /// For the terminal itself, such as putting text on the clipboard.
    pub fn send(&mut self, code: &str) {
        let _ = self.out.write_all(code.as_bytes());
        let _ = self.out.flush();
    }

    /// Leaves the page and writes a last line where the user started.
    pub fn finish(&mut self, last: Option<String>) {
        if std::mem::take(&mut self.entered) {
            self.send(LEAVE);
        }
        if let Some(l) = last {
            self.send(&format!("{l}\r\n"));
        }
    }
}

/// Window sizes for the test terminal, which cannot be empty.
#[cfg(test)]
pub(crate) fn size(n: u16) -> std::num::NonZero<u16> {
    std::num::NonZero::new(n).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn see(s: &mut Screen<Vec<u8>>, t: &mut vt100::Parser) -> String {
        t.process(&std::mem::take(&mut s.out));
        t.screen().contents()
    }

    fn footer(n: &str) -> Vec<String> {
        vec!["---".into(), format!("> {n}")]
    }

    #[test]
    fn input_stays_at_the_bottom_and_the_rest_scrolls() {
        let mut t = vt100::Parser::new(size(8), size(30), 0);
        t.process(b"old text");
        let mut s = Screen::new(Vec::new(), (30, 8));
        s.draw(&["LOGO".into()], &[], &footer("a"), (1, 3), &[], &[]);
        let c = see(&mut s, &mut t);
        assert!(!c.contains("old text") && c.contains("            LOGO"), "{c}");
        assert_eq!(t.screen().cursor_position(), (7, 3));
        s.draw(&["LOGO".into()], &[], &footer("ab"), (1, 4), &[], &[]);
        assert!(s.out.len() < 60, "typing sends little: {}", s.out.len());
        for i in 0..20 {
            s.text("", &format!("line {i}"));
        }
        s.draw(&["LOGO".into()], &["working".into()], &footer(""), (1, 2), &[], &[]);
        assert_eq!(see(&mut s, &mut t), "line 15\nline 16\nline 17\nline 18\nline 19\nworking\n---\n> ");
        // Reading further up is not disturbed by news.
        s.scroll(4);
        s.draw(&[], &[], &footer(""), (1, 2), &[], &[]);
        assert!(see(&mut s, &mut t).starts_with("line 10\n"));
        s.text("", "line 20");
        s.draw(&[], &[], &footer(""), (1, 2), &[], &[]);
        assert!(see(&mut s, &mut t).starts_with("line 10\n"));
        s.scroll(500);
        s.draw(&["LOGO".into()], &[], &footer(""), (1, 2), &[], &[]);
        assert!(see(&mut s, &mut t).starts_with("LOGO\nline 0\n"));
        s.finish(Some("bye".into()));
        let c = see(&mut s, &mut t);
        assert!(c.contains("old text") && c.contains("bye") && !c.contains("line"), "{c}");
    }

    #[test]
    fn everything_follows_the_window() {
        let mut t = vt100::Parser::new(size(10), size(40), 0);
        let mut s = Screen::new(Vec::new(), (40, 10));
        s.text("• ", "one two three four five six seven");
        for (cols, rows) in [(40, 10), (24, 6), (60, 20), (21, 4)] {
            s.resize(cols, rows);
            t.screen_mut().set_size(size(rows), size(cols));
            s.draw(&[], &[], &footer("hi"), (1, 4), &[], &[]);
            let c = see(&mut s, &mut t);
            assert!(c.ends_with("---\n> hi"), "{c}");
            assert_eq!(t.screen().cursor_position(), (rows - 1, 4));
            assert!(c.contains("seven"), "{c}");
            assert_eq!(c.contains("• one two three four five six seven"), cols >= 40, "{c}");
        }
    }

    #[test]
    fn copying_leaves_the_panel_out() {
        let mut t = vt100::Parser::new(size(5), size(40), 0);
        let mut s = Screen::new(Vec::new(), (40, 5));
        s.text("", "one two three four five six seven");
        s.set_side(18);
        s.draw(&[], &[], &footer(""), (1, 2), &["PANEL".into()], &[]);
        let c = see(&mut s, &mut t);
        assert!(c.lines().next().unwrap().ends_with("│  PANEL"), "{c}");
        s.mark_from((0, 0));
        s.mark_to((1, 39));
        assert_eq!(s.marked_text().unwrap(), "one two three\n  four five six");
        s.set_side(0);
        s.draw(&[], &[], &footer(""), (1, 2), &[], &[]);
        assert!(see(&mut s, &mut t).starts_with("one two three four five six seven\n"));
    }

    #[test]
    fn marked_text_can_be_copied() {
        let mut s = Screen::new(Vec::new(), (30, 6));
        s.text("", "hello \x1b[1mbig\x1b[0m world");
        s.text("", "second");
        s.draw(&[], &[], &footer(""), (1, 2), &[], &[]);
        assert_eq!(s.marked_text(), None);
        s.mark_from((1, 2));
        s.mark_to((0, 6));
        assert_eq!(s.marked_text().unwrap(), "big world\nsec");
        s.draw(&[], &[], &footer(""), (1, 2), &[], &[]);
        let mut t = vt100::Parser::new(size(6), size(30), 0);
        t.process(&s.out);
        let marked = |r, c| t.screen().cell(r, c).unwrap().inverse();
        assert_eq!((marked(0, 5), marked(0, 6), marked(1, 2), marked(1, 3)), (false, true, true, false));
    }
}
