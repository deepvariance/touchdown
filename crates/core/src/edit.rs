//! Finds the text an edit means, and says where the closest text is when it does not match.

/// Matches whole lines while ignoring spaces at line ends and a shared difference in indentation.
pub(crate) fn loose_replace(text: &str, old: &str, new: &str) -> Option<String> {
    const ENDS: [char; 2] = ['\r', '\n'];
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let want: Vec<&str> = old.trim_matches(ENDS).lines().collect();
    if want.iter().all(|l| l.trim().is_empty()) || want.len() > lines.len() {
        return None;
    }
    let indent = |l: &str| l.len() - l.trim_start().len();
    let first = want.iter().position(|l| !l.trim().is_empty())?;
    let fits = |at: usize| {
        let shift = indent(lines[at + first]) as isize - indent(want[first]) as isize;
        want.iter().zip(&lines[at..]).all(|(w, l)| {
            w.trim() == l.trim() && (w.trim().is_empty() || indent(l) as isize - indent(w) as isize == shift)
        })
    };
    let mut hits = (0..=lines.len() - want.len()).filter(|i| fits(*i));
    let at = hits.next()?;
    if hits.next().is_some() {
        return None;
    }
    let have = &lines[at + first][..indent(lines[at + first])];
    let gave = &want[first][..indent(want[first])];
    // Some files mix both kinds of line ends, so the replaced lines decide.
    let end = if lines[at].ends_with("\r\n") { "\r\n" } else { "\n" };
    let mut middle: String = new
        .trim_matches(ENDS)
        .lines()
        .map(|l| match l.strip_prefix(gave) {
            _ if l.trim().is_empty() => end.to_string(),
            Some(rest) => format!("{have}{rest}{end}"),
            None => format!("{l}{end}"),
        })
        .collect();
    let after = at + want.len();
    if !lines[after - 1].ends_with('\n') {
        middle.truncate(middle.len().saturating_sub(end.len()));
    }
    Some(lines[..at].concat() + &middle + &lines[after..].concat())
}

/// The lines, from 1, on which `old` begins.
pub(crate) fn places(text: &str, old: &str) -> Vec<usize> {
    text.match_indices(old).map(|(i, _)| text[..i].matches('\n').count() + 1).collect()
}

/// How alike two lines are, from 0 to 1: the share of letter pairs they have in common.
fn alike(a: &[u16], b: &[u16]) -> f32 {
    let (mut i, mut j, mut same) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => (i, j, same) = (i + 1, j + 1, same + 1),
        }
    }
    2.0 * same as f32 / (a.len() + b.len()).max(1) as f32
}

fn pairs(line: &str) -> Vec<u16> {
    let b = crate::text::head(line.trim(), 200).as_bytes();
    let mut v: Vec<u16> = b.windows(2).map(|w| u16::from_be_bytes([w[0], w[1]])).collect();
    v.sort_unstable();
    v
}

/// The part of the file that is most like `old`, with line numbers, if anything comes close.
fn closest(text: &str, old: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let want: Vec<&str> = old.trim_matches(['\r', '\n']).lines().collect();
    if lines.len() > 20_000 || want.len() > 200 {
        return None;
    }
    let look: Vec<Vec<u16>> = want.iter().map(|l| pairs(l)).collect();
    let have: Vec<Vec<u16>> = lines.iter().map(|l| pairs(l)).collect();
    let weight: usize = look.iter().map(Vec::len).sum();
    if weight == 0 {
        return None;
    }
    // Long lines say more about the place than a lone bracket.
    let score = |at: usize| -> f32 {
        let both = look.iter().zip(&have[at..]);
        both.map(|(w, h)| alike(w, h) * w.len() as f32).sum::<f32>() / weight as f32
    };
    let (at, best) = (0..lines.len()).map(|i| (i, score(i))).max_by(|a, b| a.1.total_cmp(&b.1))?;
    if best < 0.5 {
        return None;
    }
    let (from, to) = (at.saturating_sub(1), (at + want.len() + 1).min(lines.len()));
    let part = lines[from..to].iter().enumerate();
    Some(part.map(|(i, l)| format!("{}\t{}\n", from + i + 1, crate::text::head(l, 500))).collect())
}

pub(crate) fn not_found(path: &str, text: &str, old: &str) -> String {
    match closest(text, old) {
        Some(part) => format!(
            "`old` was not found in {path}. The closest text is this, as it is now (the numbers are not part of the file):\n{}\nTry again with the exact text.",
            crate::text::middle_cut(&part, 6_000)
        ),
        None => format!("`old` was not found in {path}, and nothing in it comes close. Read the file again."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loose_edits_keep_the_files_indentation() {
        let text = "fn a() {\n    if x {\n        go();\n    }\n}\n";
        let got = loose_replace(text, "if x {\n    go();\n}", "if y {\n    stop();\n}").unwrap();
        assert_eq!(got, "fn a() {\n    if y {\n        stop();\n    }\n}\n");
        assert!(
            loose_replace("a \nb\na \nb\n", "a\nb", "c").is_none(),
            "two matches are not guessed between"
        );
        assert_eq!(loose_replace("a  \nb", "a\nb", "c\nd").unwrap(), "c\nd");
    }

    #[test]
    fn loose_edits_keep_the_files_line_ends() {
        assert_eq!(
            loose_replace("  a \r\n  b\r\nc\r\n", "a\r\nb", "x\r\n\r\ny").unwrap(),
            "  x\r\n\r\n  y\r\nc\r\n"
        );
        assert_eq!(loose_replace("a \r\nb", "a\r\nb", "x\r\ny").unwrap(), "x\r\ny");
    }

    #[test]
    fn shows_the_closest_text() {
        let text = "import os\n\ndef total(items, tax):\n    s = sum(i.price for i in items)\n    return s * tax\n\ndef other():\n    pass\n";
        let said =
            not_found("a.py", text, "def total(items):\n    s = sum(i.price for i in items)\n    return s");
        assert!(
            said.contains("3\tdef total(items, tax):") && said.contains("5\t    return s * tax"),
            "{said}"
        );
        assert!(!said.contains("def other"), "{said}");
        assert!(
            not_found("a.py", text, "class Zebra:\n    stripes = 12").contains("nothing in it comes close")
        );
        assert!(not_found("a.py", "", "x y z").contains("Read the file again"));
        assert_eq!(places("a\nb a\na", "a"), [1, 2, 3]);
        // A big file must not hold the agent up.
        let big = "let value = compute(some, words);\n".repeat(19_000);
        let began = std::time::Instant::now();
        not_found("a.rs", &big, &"let other = compute(any, words)\n".repeat(20));
        assert!(began.elapsed().as_secs() < 5, "too slow: {:?}", began.elapsed());
    }
}
