//! The text box.

use crate::style::width;

#[derive(Default)]
pub struct Input {
    pub text: String,
    /// Byte position in `text`.
    pub at: usize,
    history: Vec<String>,
    /// Position while browsing, and the draft that was being written.
    browsing: Option<(usize, String)>,
}

impl Input {
    /// Something to draw with `view`, such as dots in place of a key.
    pub fn shown(text: String, at: usize) -> Input {
        Input { text, at, ..Default::default() }
    }

    pub fn set(&mut self, s: &str) {
        self.text = s.into();
        self.at = s.len();
    }

    pub fn insert(&mut self, s: &str) {
        self.text.insert_str(self.at, s);
        self.at += s.len();
        self.browsing = None;
    }

    pub fn take(&mut self) -> String {
        self.at = 0;
        self.browsing = None;
        let t = std::mem::take(&mut self.text);
        if !t.trim().is_empty() && self.history.last() != Some(&t) {
            self.history.push(t.clone());
        }
        t
    }

    fn before(&self) -> usize {
        self.text[..self.at].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn after(&self) -> usize {
        self.text[self.at..].chars().next().map_or(self.at, |c| self.at + c.len_utf8())
    }

    pub fn left(&mut self) {
        self.at = self.before();
    }
    pub fn right(&mut self) {
        self.at = self.after();
    }

    pub fn word_left(&mut self) {
        let t = self.text[..self.at].trim_end();
        self.at = t.rfind(char::is_whitespace).map_or(0, |i| i + t[i..].chars().next().unwrap().len_utf8());
    }
    pub fn word_right(&mut self) {
        let rest = &self.text[self.at..];
        let skip = rest.len() - rest.trim_start().len();
        self.at += skip + rest[skip..].find(char::is_whitespace).unwrap_or(rest.len() - skip);
    }

    pub fn home(&mut self) {
        self.at = self.text[..self.at].rfind('\n').map_or(0, |i| i + 1);
    }
    pub fn end(&mut self) {
        self.at += self.text[self.at..].find('\n').unwrap_or(self.text.len() - self.at);
    }

    fn cut(&mut self, from: usize, to: usize) {
        self.text.replace_range(from..to, "");
        self.at = from;
    }
    pub fn backspace(&mut self) {
        self.cut(self.before(), self.at);
    }
    pub fn delete(&mut self) {
        self.cut(self.at, self.after());
    }
    pub fn cut_word(&mut self) {
        let to = self.at;
        self.word_left();
        self.cut(self.at, to);
    }
    pub fn cut_to_start(&mut self) {
        let to = self.at;
        self.home();
        self.cut(self.at, to);
    }
    pub fn cut_to_end(&mut self) {
        let from = self.at;
        self.end();
        self.cut(from, self.at);
    }

    /// Up: the line above, or the previous message from the first line.
    pub fn up(&mut self) {
        let start = self.text[..self.at].rfind('\n').map_or(0, |i| i + 1);
        if start > 0 {
            let column = self.text[start..self.at].chars().count();
            let above = self.text[..start - 1].rfind('\n').map_or(0, |i| i + 1);
            self.at = nth(&self.text, above, start - 1, column);
            return;
        }
        let next = match &self.browsing {
            None if !self.history.is_empty() => self.history.len() - 1,
            Some((i, _)) if *i > 0 => i - 1,
            _ => return,
        };
        let draft = self.browsing.take().map_or_else(|| self.text.clone(), |b| b.1);
        self.set(&self.history[next].clone());
        self.browsing = Some((next, draft));
    }

    pub fn down(&mut self) {
        if let Some(i) = self.text[self.at..].find('\n') {
            let start = self.text[..self.at].rfind('\n').map_or(0, |i| i + 1);
            let column = self.text[start..self.at].chars().count();
            let below = self.at + i + 1;
            let end = self.text[below..].find('\n').map_or(self.text.len(), |i| below + i);
            self.at = nth(&self.text, below, end, column);
            return;
        }
        let Some((i, draft)) = self.browsing.take() else { return };
        match self.history.get(i + 1).cloned() {
            Some(h) => {
                self.set(&h);
                self.browsing = Some((i + 1, draft));
            }
            None => self.set(&draft),
        }
    }

    /// The word being typed, and where it starts.
    pub fn word(&self) -> (usize, &str) {
        let start = self.text[..self.at]
            .rfind(char::is_whitespace)
            .map_or(0, |i| i + self.text[i..].chars().next().unwrap().len_utf8());
        (start, &self.text[start..self.at])
    }

    pub fn replace_word(&mut self, with: &str) {
        let start = self.word().0;
        self.cut(start, self.at);
        self.insert(with);
    }

    /// Lines as shown in `cols` columns, and the cursor's row and column.
    pub fn view(&self, cols: usize) -> (Vec<String>, (usize, usize)) {
        let cols = cols.max(4);
        let mut rows = vec![String::new()];
        let (mut w, mut cursor) = (0, (0, 0));
        for (i, c) in self.text.char_indices().chain([(self.text.len(), '\0')]) {
            let mut buf = [0; 4];
            let cw = if c == '\0' || c == '\n' { 0 } else { width(c.encode_utf8(&mut buf)) };
            if w + cw > cols || (c == '\0' && w == cols) {
                rows.push(String::new());
                w = 0;
            }
            if i == self.at {
                cursor = (rows.len() - 1, w);
            }
            match c {
                '\0' => {}
                '\n' => {
                    rows.push(String::new());
                    w = 0;
                }
                c => {
                    rows.last_mut().unwrap().push(c);
                    w += cw;
                }
            }
        }
        (rows, cursor)
    }
}

fn nth(s: &str, from: usize, to: usize, column: usize) -> usize {
    s[from..to].char_indices().nth(column).map_or(to, |(i, _)| from + i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_like_a_shell() {
        let mut i = Input::default();
        i.insert("héllo wörld");
        i.word_left();
        i.backspace();
        i.insert("\n");
        assert_eq!(i.text, "héllo\nwörld");
        i.up();
        assert_eq!(i.at, 0);
        i.right();
        i.right();
        i.down();
        assert_eq!(&i.text[i.at..], "rld");
        i.cut_to_start();
        assert_eq!(i.text, "héllo\nrld");
        i.end();
        i.cut_word();
        assert_eq!(i.text, "héllo\n");
        i.take();
        i.insert("draft");
        i.up();
        assert_eq!(i.text, "héllo\n");
        i.at = i.text.len();
        i.down();
        assert_eq!(i.text, "draft");
        let (rows, c) = i.view(5);
        assert_eq!((rows.len(), c), (2, (1, 0)));
    }
}
