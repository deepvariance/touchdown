//! Finds the text an edit means, and says where the closest text is when it does not match.

/// Matches whole lines while ignoring spaces at line ends and a shared difference in indentation.
/// `None` when it is not certain which lines are meant or how far in the new ones belong.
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
    // Some files mix both kinds of line ends, so the replaced lines decide. The last one may have none.
    let crlf = lines[at].ends_with("\r\n") || !lines[at].ends_with('\n') && text.contains("\r\n");
    let end = if crlf { "\r\n" } else { "\n" };
    let mut middle = String::new();
    let breaks = |s: &str| s.matches('\n').count();
    // Blank lines around the text are not part of the match, so only additional ones are written.
    let around = |s: &str| {
        let rest = s.trim_start_matches(ENDS);
        (breaks(&s[..s.len() - rest.len()]), breaks(&rest[rest.trim_end_matches(ENDS).len()..]))
    };
    let (was, now) = (around(old), around(new));
    middle += &end.repeat(now.0.saturating_sub(was.0));
    for l in new.trim_matches(ENDS).lines() {
        if !l.trim().is_empty() {
            middle += &shifted(l, gave, have)?;
        }
        middle += end;
    }
    middle += &end.repeat(now.1.saturating_sub(was.1));
    let after = at + want.len();
    if !lines[after - 1].ends_with('\n') {
        middle.truncate(middle.len().saturating_sub(end.len()));
    }
    Some(lines[..at].concat() + &middle + &lines[after..].concat())
}

/// Moves a line as far as the first line has to move: from the indentation `gave` to `have`.
fn shifted(line: &str, gave: &str, have: &str) -> Option<String> {
    let (space, words) = line.split_at(line.len() - line.trim_start().len());
    if let Some(deeper) = space.strip_prefix(gave) {
        // Tabs after spaces, or spaces after tabs, would put the line at a level nobody meant. One
        // space is common in comments.
        let mixed = |a: char, b: char| have.contains(a) && deeper.contains(b);
        if deeper != " " && (mixed('\t', ' ') || mixed(' ', '\t')) {
            return None;
        }
        return Some(format!("{have}{deeper}{words}"));
    }
    // Further out than the first line: the same step out from where the file has it.
    let step = gave.strip_prefix(space)?;
    Some(format!("{}{words}", have.strip_suffix(step)?))
}

/// The lines, from 1, on which `old` begins. Places that overlap count as two.
pub(crate) fn places(text: &str, old: &str) -> Vec<usize> {
    let (mut out, mut from, mut line) = (vec![], 0, 1);
    let Some(first) = old.chars().next() else { return out };
    while let Some(i) = text[from..].find(old) {
        line += text[from..from + i].matches('\n').count();
        out.push(line);
        from += i + first.len_utf8();
        line += (first == '\n') as usize;
    }
    out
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
    fn loose_edits_move_every_line_by_the_same_step() {
        // The model left out four spaces everywhere; `else` stands further out than the first line.
        let text = "def f():\n    if a:\n        x()\n    y()\n";
        let got = loose_replace(text, "    x()\ny()", "    x()\nelse:\n    z()\ny()").unwrap();
        assert_eq!(got, "def f():\n    if a:\n        x()\n    else:\n        z()\n    y()\n");
        // Too many spaces are taken away again.
        assert_eq!(loose_replace("  a\nb\n", "    a\n  b", "    c\n  d").unwrap(), "  c\nd\n");
        // No place is that far out, so nothing is guessed.
        assert!(loose_replace("a\n", "    a", "    a\nb").is_none());
        assert!(loose_replace("\ta\n", "a", "a\n    b").is_none(), "spaces in a file with tabs");
        assert_eq!(loose_replace("\t/** a\n", "/** a", "/** a\n * b").unwrap(), "\t/** a\n\t * b\n");
    }

    #[test]
    fn a_shifted_edit_gives_what_the_exact_one_gives() {
        let mut seed = 7_u64;
        let mut roll = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let mut moved = 0;
        for _ in 0..20_000 {
            let unit = if roll(2) == 0 { "    " } else { "\t" };
            // Every line is unlike all others, so there is one place only.
            let mut block = |name: &str, n: u64| -> Vec<String> {
                (0..n).map(|i| format!("{}{name}{i}", unit.repeat(1 + roll(4) as usize))).collect()
            };
            let (file, new) = (block("line", 6), block("new", 4));
            let text = file.join("\n") + "\n";
            let (old, new) = (file[2..4].join("\n"), new.join("\n"));
            let right = text.replacen(&old, &new, 1);
            assert_eq!(loose_replace(&text, &old, &new).unwrap(), right);
            // The same edit, one level too far out or in.
            let out = |s: &str| s.lines().map(|l| &l[unit.len()..]).collect::<Vec<_>>().join("\n");
            let into = |s: &str| s.lines().map(|l| format!("{unit}{l}")).collect::<Vec<_>>().join("\n");
            for (old, new) in [(out(&old), out(&new)), (into(&old), into(&new))] {
                if let Some(got) = loose_replace(&text, &old, &new) {
                    assert_eq!(got, right, "{text}\n--\n{old}\n--\n{new}");
                    moved += 1;
                }
            }
        }
        assert!(moved > 30_000, "{moved}");
    }

    #[test]
    fn blank_lines_around_an_edit_stay() {
        assert_eq!(loose_replace("a \nb\n", "a\n", "x\n\n").unwrap(), "x\n\nb\n");
        assert_eq!(loose_replace("a \nb\n", "a\n", "\nx\n").unwrap(), "\nx\nb\n");
        assert_eq!(loose_replace("a \nb\n", "\na\n", "\nx\n").unwrap(), "x\nb\n");
    }

    #[test]
    fn overlapping_places_are_counted() {
        assert_eq!(places("a\na\na\n", "a\na"), [1, 2]);
        assert_eq!(places("\n\n\nx", "\n\n"), [1, 2]);
        assert_eq!(places("éé é", "é"), [1, 1, 1]);
    }

    #[test]
    fn loose_edits_keep_the_files_line_ends() {
        assert_eq!(loose_replace("a\r\n  b", "b", "x\ny").unwrap(), "a\r\n  x\r\n  y");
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
