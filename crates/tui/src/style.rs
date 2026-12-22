//! Colours, widths and wrapping for text that contains colour codes.

use std::sync::OnceLock;
use unicode_width::UnicodeWidthChar;

fn colour() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    use std::io::IsTerminal;
    *ON.get_or_init(|| {
        let wanted = std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
        wanted && (cfg!(test) || std::io::stdout().is_terminal() && std::io::stderr().is_terminal())
    })
}

fn paint(code: &str, s: &str) -> String {
    if colour() && !s.is_empty() { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
}

/// The logo's purple. A fixed colour that reads equally well on black and on white, whatever the theme.
pub fn accent(s: &str) -> String {
    paint("38;5;98", s)
}
pub fn bold(s: &str) -> String {
    paint("1", s)
}
pub fn dim(s: &str) -> String {
    paint("2", s)
}
pub fn italic(s: &str) -> String {
    paint("3", s)
}
pub fn red(s: &str) -> String {
    paint("31", s)
}
pub fn green(s: &str) -> String {
    paint("32", s)
}
pub fn yellow(s: &str) -> String {
    paint("33", s)
}
pub fn code(s: &str) -> String {
    paint("36", s)
}
pub fn selected(s: &str) -> String {
    paint("1;38;5;98", s)
}

/// Makes text from models, files and programs safe to print: no escape codes, no control characters.
pub fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\t' => out.push_str("    "),
            '\n' => out.push('\n'),
            // Direction overrides can make code look different from what it is.
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => out.push('�'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Splits into printable characters and colour codes.
fn parts(s: &str) -> impl Iterator<Item = (Option<char>, &str)> {
    let mut rest = s;
    std::iter::from_fn(move || {
        let c = rest.chars().next()?;
        let len = if c == '\x1b' { rest.find('m').map_or(rest.len(), |i| i + 1) } else { c.len_utf8() };
        let (now, later) = rest.split_at(len);
        rest = later;
        Some(((c != '\x1b').then_some(c), now))
    })
}

pub fn width(s: &str) -> usize {
    parts(s).filter_map(|(c, _)| c?.width()).sum()
}

/// Cuts to a width, with `…` when something was lost.
pub fn fit(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    let (mut out, mut w, mut coloured) = (String::new(), 0, false);
    for (c, raw) in parts(s) {
        match c {
            None => coloured = true,
            Some(c) => {
                w += c.width().unwrap_or(0);
                if w + 1 > max {
                    break;
                }
            }
        }
        out += raw;
    }
    if max > 0 {
        out.push('…');
    }
    if coloured {
        out += "\x1b[0m";
    }
    out
}

/// The line with columns `from..to` highlighted, and the plain text of those columns.
pub fn cut(s: &str, from: usize, to: usize) -> (String, String) {
    let (mut out, mut text, mut active) = (String::new(), String::new(), String::new());
    let (mut at, mut inside) = (0, false);
    for (c, raw) in parts(s) {
        let Some(c) = c else {
            if raw == "\x1b[0m" {
                active.clear()
            } else {
                active += raw
            }
            if !inside {
                out += raw;
            }
            continue;
        };
        let now = at >= from && at < to;
        if now != inside {
            out += if now { "\x1b[0m\x1b[7m" } else { "\x1b[0m" };
            if !now {
                out += &active;
            }
            inside = now;
        }
        out.push(c);
        if now {
            text.push(c);
        }
        at += c.width().unwrap_or(0);
    }
    if inside {
        out += "\x1b[0m";
    }
    (out, text)
}

/// Wraps at spaces where possible. Colours continue on the next line.
pub fn wrap(s: &str, max: usize) -> Vec<String> {
    let max = max.max(4);
    let mut lines = vec![];
    let (mut line, mut w) = (String::new(), 0);
    let mut active = String::new();
    // Where the last space was: length of `line`, and the colours active there.
    let mut space: Option<(usize, String)> = None;
    for (c, raw) in parts(s) {
        let Some(c) = c else {
            if raw == "\x1b[0m" {
                active.clear()
            } else {
                active += raw
            }
            line += raw;
            continue;
        };
        let cw = c.width().unwrap_or(0);
        if w + cw > max {
            let (at, colours) = match space.take().filter(|(at, _)| !line[..*at].trim().is_empty()) {
                Some(x) => x,
                None => (line.len(), active.clone()),
            };
            let rest = line.split_off(at);
            let mut done = line.trim_end_matches(' ').to_string();
            if !colours.is_empty() {
                done += "\x1b[0m";
            }
            lines.push(done);
            line = colours + rest.trim_start_matches(' ');
            w = width(&line);
            if c == ' ' && w == 0 {
                continue;
            }
        }
        line.push(c);
        w += cw;
        if c == ' ' {
            space = Some((line.len(), active.clone()));
        }
    }
    lines.push(line);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_and_cuts_by_what_is_seen() {
        assert_eq!(wrap("one two three", 8), ["one two", "three"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("", 5), [""]);
        let w = wrap("\x1b[1mone two\x1b[0m", 4);
        assert_eq!(w, ["\x1b[1mone\x1b[0m", "\x1b[1mtwo\x1b[0m"]);
        assert_eq!(width("\x1b[31m日本\x1b[0m"), 4);
        assert_eq!(fit("hello world", 6), "hello…");
        for l in wrap("日本語のテキスト and some more words here", 7) {
            assert!(width(&l) <= 7, "{l}");
        }
        assert_eq!(clean("a\x1b]0;evil\x07b\u{202e}\t."), "a]0;evilb�    .");
    }
}
