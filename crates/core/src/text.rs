/// Cuts at a character boundary.
pub fn head(s: &str, max: usize) -> &str {
    let mut i = max.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    &s[..i]
}

pub fn tail(s: &str, max: usize) -> &str {
    let mut i = s.len().saturating_sub(max);
    while !s.is_char_boundary(i) {
        i += 1;
    }
    &s[i..]
}

/// Keeps the start and the end, where errors usually are.
pub fn middle_cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let (a, b) = (head(s, max / 3), tail(s, max - max / 3));
    format!("{a}\n… {} characters left out …\n{b}", s.len() - a.len() - b.len())
}

pub fn one_line(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        s
    } else {
        s.chars().take(max.saturating_sub(1)).collect::<String>() + "…"
    }
}

/// Names in a sentence, without letting a long list fill it.
pub fn some(names: &[String]) -> String {
    let more = names.len().saturating_sub(10);
    let list = names.iter().take(10).map(|n| one_line(n, 120)).collect::<Vec<_>>().join(", ");
    if more > 0 { format!("{list} and {more} more") } else { list }
}

pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Words back into one line a shell would read the same way.
pub fn join_words(words: &[String]) -> String {
    let plain =
        |w: &str| !w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || "-_./:=@%+,~$<>&".contains(c));
    words.iter().map(|w| if plain(w) { w.clone() } else { quote(w) }).collect::<Vec<_>>().join(" ")
}
