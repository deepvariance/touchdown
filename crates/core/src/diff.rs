//! A small line diff for showing edits.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Same,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiffLine {
    pub change: Change,
    pub line: usize,
    pub text: String,
}

const AROUND: usize = 2;

pub fn diff(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (am, bm) = (&a[start..a.len() - end], &b[start..b.len() - end]);
    let mut all = Vec::new();
    let mut put =
        |change, line: usize, text: &str| all.push(DiffLine { change, line: line + 1, text: text.into() });

    for (i, l) in a.iter().enumerate().take(start).skip(start.saturating_sub(AROUND)) {
        put(Change::Same, i, l);
    }
    if am.len() * bm.len() <= 4_000_000 {
        // Longest common subsequence, from the end.
        let w = bm.len() + 1;
        let mut t = vec![0u32; (am.len() + 1) * w];
        for i in (0..am.len()).rev() {
            for j in (0..bm.len()).rev() {
                t[i * w + j] = if am[i] == bm[j] {
                    t[(i + 1) * w + j + 1] + 1
                } else {
                    t[(i + 1) * w + j].max(t[i * w + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < am.len() || j < bm.len() {
            if i < am.len() && j < bm.len() && am[i] == bm[j] {
                put(Change::Same, start + j, bm[j]);
                (i, j) = (i + 1, j + 1);
            } else if i < am.len() && (j == bm.len() || t[(i + 1) * w + j] >= t[i * w + j + 1]) {
                put(Change::Removed, start + i, am[i]);
                i += 1;
            } else {
                put(Change::Added, start + j, bm[j]);
                j += 1;
            }
        }
    } else {
        am.iter().enumerate().for_each(|(i, l)| put(Change::Removed, start + i, l));
        bm.iter().enumerate().for_each(|(i, l)| put(Change::Added, start + i, l));
    }
    let after = b.len() - end;
    for (i, l) in b.iter().enumerate().skip(after).take(AROUND) {
        put(Change::Same, i, l);
    }
    near_changes(all)
}

/// Drops long unchanged stretches between changes.
fn near_changes(all: Vec<DiffLine>) -> Vec<DiffLine> {
    let changed: Vec<usize> =
        all.iter().enumerate().filter(|(_, d)| d.change != Change::Same).map(|(i, _)| i).collect();
    all.into_iter()
        .enumerate()
        .filter(|(i, _)| {
            let next = changed.partition_point(|c| c < i);
            changed.get(next).is_some_and(|c| c - i <= AROUND)
                || next.checked_sub(1).is_some_and(|p| i - changed[p] <= AROUND)
        })
        .map(|(_, d)| d)
        .collect()
}

pub fn counts(d: &[DiffLine]) -> (usize, usize) {
    let n = |c| d.iter().filter(|l| l.change == c).count();
    (n(Change::Added), n(Change::Removed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_only_what_changed() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        let new = "a\nb\nX\nd\ne\nf\ng\nh\ni\nj\nk\n";
        let d = diff(old, new);
        assert_eq!(counts(&d), (2, 1));
        assert!(d.iter().all(|l| l.text != "f"));
        assert!(diff(old, old).is_empty());
        assert_eq!(counts(&diff("", "x\ny")), (2, 0));
    }
}
