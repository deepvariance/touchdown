//! A small list to choose from, and lines to fill in, before the app starts.

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, read};
use std::io::Write;
use touchdown_tui::style::{accent, bold, clean, dim, fit, selected};

const ROWS: usize = 12;

struct Raw;
impl Raw {
    fn on() -> Result<Raw, String> {
        crossterm::terminal::enable_raw_mode().map_err(|e| e.to_string())?;
        Ok(Raw)
    }
}
impl Drop for Raw {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

fn put(s: &str) {
    print!("{s}");
    let _ = std::io::stdout().flush();
}

/// Which entries match every typed word.
fn matching(items: &[(String, String)], filter: &str) -> Vec<usize> {
    let words: Vec<String> = filter.to_lowercase().split_whitespace().map(String::from).collect();
    let has = |(name, about): &(String, String)| {
        let t = format!("{name} {about}").to_lowercase();
        words.iter().all(|w| t.contains(w))
    };
    (0..items.len()).filter(|i| has(&items[*i])).collect()
}

/// Arrow keys or typing choose one of `items` (name, explanation). Returns its place.
pub fn choose(title: &str, items: &[(String, String)]) -> Result<usize, String> {
    let wide = items.iter().map(|i| i.0.chars().count()).max().unwrap_or(0).min(44);
    let (mut filter, mut at, mut drawn) = (String::new(), 0usize, 0usize);
    let raw = Raw::on()?;
    let chosen = loop {
        let cols = crossterm::terminal::size().map_or(80, |s| s.0 as usize);
        let shown = matching(items, &filter);
        at = at.min(shown.len().saturating_sub(1));
        let first = at.saturating_sub(ROWS - 1);
        let mut lines = vec![
            format!("{} {}  {}", accent("┃"), bold(title), clean(&filter))
                + &dim(&format!("  {} of {}", (at + 1).min(shown.len()), shown.len())),
            String::new(),
        ];
        for (n, i) in shown.iter().enumerate().skip(first).take(ROWS) {
            let (name, about) = &items[*i];
            let name = format!("{:<wide$}", clean(name));
            let name = if n == at { selected(&name) } else { name };
            let mark = if n == at { accent("›") } else { " ".into() };
            lines.push(format!("  {mark} {name}  {}", dim(&clean(about))));
        }
        if shown.is_empty() {
            lines.push(dim("    nothing matches"));
        }
        lines.push(String::new());
        lines.push(dim("    ↑↓ choose · type to search · enter"));
        let up = if drawn > 1 { format!("\x1b[{}A", drawn - 1) } else { String::new() };
        let text: Vec<String> = lines.iter().map(|l| fit(l, cols - 1)).collect();
        put(&format!("{up}\r\x1b[J{}", text.join("\r\n")));
        drawn = lines.len();
        match read().map_err(|e| e.to_string())? {
            Event::Key(k) if k.kind != KeyEventKind::Release => match k.code {
                KeyCode::Char('c' | 'd') if k.modifiers.contains(KeyModifiers::CONTROL) => break None,
                KeyCode::Esc => break None,
                KeyCode::Enter if !shown.is_empty() => break Some(shown[at]),
                KeyCode::Up => at = at.saturating_sub(1),
                KeyCode::Down => at += 1,
                KeyCode::PageUp => at = at.saturating_sub(10),
                KeyCode::PageDown => at += 10,
                KeyCode::Backspace => {
                    filter.pop();
                }
                KeyCode::Char(c) => {
                    filter.push(c);
                    at = 0;
                }
                _ => {}
            },
            Event::Paste(p) => filter += &p,
            _ => {}
        }
    };
    put(&format!("\x1b[{}A\r\x1b[J", drawn - 1));
    drop(raw);
    chosen.ok_or("Cancelled.".into())
}

/// Reads one line. A secret shows only dots.
pub fn ask(question: &str, secret: bool) -> Result<String, String> {
    put(&format!("{} {question} ", accent("›")));
    let raw = Raw::on()?;
    let mut s = String::new();
    let r = loop {
        let before = s.chars().count();
        match read() {
            Ok(Event::Key(k)) if k.kind != KeyEventKind::Release => match k.code {
                KeyCode::Enter => break Ok(()),
                KeyCode::Char('c' | 'd') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                    break Err("Cancelled.".to_string());
                }
                KeyCode::Esc => break Err("Cancelled.".into()),
                KeyCode::Char('u') if k.modifiers.contains(KeyModifiers::CONTROL) => s.clear(),
                KeyCode::Char(c) => s.push(c),
                KeyCode::Backspace => {
                    s.pop();
                }
                _ => {}
            },
            Ok(Event::Paste(p)) => s += p.trim(),
            Ok(_) => {}
            Err(e) => break Err(e.to_string()),
        }
        // Dots stop at a width that never wraps; they only show that something arrived.
        let seen = |n: usize| if secret { n.min(24) } else { n };
        let (old, new) = (seen(before), seen(s.chars().count()));
        if new > old {
            put(&if secret { "•".repeat(new - old) } else { s.chars().skip(old).collect() });
        } else {
            put(&"\x08 \x08".repeat(old - new));
        }
    };
    drop(raw);
    println!();
    r.map(|_| s.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_narrows_the_list() {
        let items: Vec<(String, String)> =
            [("OpenAI", "key"), ("Ollama", "models on this computer"), ("OpenRouter", "key")]
                .map(|(a, b)| (a.into(), b.into()))
                .into();
        assert_eq!(matching(&items, ""), [0, 1, 2]);
        assert_eq!(matching(&items, "open"), [0, 2]);
        assert_eq!(matching(&items, "computer ol"), [1]);
        assert!(matching(&items, "zzz").is_empty());
    }
}
