//! Just enough Markdown for a terminal, one line at a time so it can be shown while it streams.

use crate::style::{accent, bold, code, dim, italic};

#[derive(Default)]
pub struct Markdown {
    fence: Option<String>,
}

impl Markdown {
    pub fn line(&mut self, l: &str) -> String {
        let t = l.trim_start();
        let indent = &l[..l.len() - t.len()];
        if let Some(mark) = &self.fence {
            if t.trim_end() == mark {
                self.fence = None;
                return String::new();
            }
            return format!("  {}", code(l));
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            let n = t.chars().take_while(|c| *c == t.chars().next().unwrap()).count();
            self.fence = Some(t[..n].to_string());
            return dim(t[n..].trim());
        }
        let hashes = t.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
            return bold(&inline(t[hashes..].trim()).replace("\x1b[0m", "\x1b[0;1m"));
        }
        if t.len() >= 3 && t.chars().all(|c| c == '-' || c == '*' || c == ' ') && !t.contains("- ") {
            return dim("────────");
        }
        if let Some(rest) =
            t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ "))
        {
            return format!("{indent}{} {}", accent("-"), inline(rest));
        }
        if let Some(rest) = t.strip_prefix("> ") {
            return format!("{indent}{} {}", dim("│"), italic(rest));
        }
        format!("{indent}{}", inline(t))
    }
}

fn inline(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(['`', '*', '[']) {
        out += &rest[..i];
        rest = &rest[i..];
        if let Some((inner, after)) = rest.strip_prefix('`').and_then(|r| r.split_once('`')) {
            out += &code(inner);
            rest = after;
        } else if let Some((inner, after)) = rest
            .strip_prefix("**")
            .and_then(|r| r.split_once("**"))
            .filter(|(i, _)| !i.is_empty() && !i.starts_with(' '))
        {
            out += &bold(&inner.replace('`', ""));
            rest = after;
        } else if let Some((text, after)) = rest.strip_prefix('[').and_then(|r| r.split_once("](")) {
            match after.split_once(')') {
                Some((url, after)) if !text.contains('[') => {
                    out += text;
                    if url != text {
                        out += &dim(&format!(" ({url})"));
                    }
                    rest = after;
                }
                _ => {
                    out.push('[');
                    rest = &rest[1..];
                }
            }
        } else {
            let c = rest.chars().next().unwrap();
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(s: &str) -> String {
        let mut out = String::new();
        let mut skip = false;
        for c in s.chars() {
            match c {
                '\x1b' => skip = true,
                'm' if skip => skip = false,
                c if !skip => out.push(c),
                _ => {}
            }
        }
        out
    }

    #[test]
    fn plain_reading_of_marks() {
        let mut m = Markdown::default();
        assert_eq!(seen(&m.line("## Hi `x`")), "Hi x");
        assert_eq!(seen(&m.line("- **bold** and 2 * 3 * 4")), "- bold and 2 * 3 * 4");
        assert_eq!(seen(&m.line("see [docs](https://a.b) or a[0]")), "see docs (https://a.b) or a[0]");
        m.line("```rust");
        assert_eq!(seen(&m.line("# not a heading")), "  # not a heading");
        assert_eq!(m.line("```"), "");
        assert_eq!(seen(&m.line("`open")), "`open");
    }
}
