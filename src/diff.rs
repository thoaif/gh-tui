//! One file's unified patch, as GitHub sends it.

use std::ops::Range;

use similar::{ChangeTag, EditAction, EditScript, TextDiff};

#[derive(Clone, Debug)]
pub struct Hunk {
    pub header: String,
    pub lines: Vec<DiffLine>,
    /// Indices into `lines` for the left and right columns. Context uses one line twice.
    pub split: Vec<(Option<usize>, Option<usize>)>,
}

#[derive(Clone, Debug)]
pub struct DiffLine {
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
    pub no_newline: bool,
    /// Byte ranges of the words that differ from the paired line.
    pub changed: Vec<Range<usize>>,
}

/// The patch can start with file metadata. Only a hunk header starts numbering.
pub fn parse(patch: &str) -> Vec<Hunk> {
    let mut hunks = Vec::new();
    let mut lines = patch.lines().peekable();
    while let Some(header) = lines.next() {
        let Some((mut old, mut new)) = starts(header) else {
            continue;
        };
        let mut hunk = Hunk {
            header: clean(header),
            lines: Vec::new(),
            split: Vec::new(),
        };
        while let Some(line) = lines.next_if(|s| !s.starts_with("@@")) {
            if line == r"\ No newline at end of file" {
                if let Some(last) = hunk.lines.last_mut() {
                    last.no_newline = true;
                }
                continue;
            }
            let (left, right) = match line.as_bytes().first() {
                Some(b' ') => (Some(old), Some(new)),
                Some(b'-') => (Some(old), None),
                Some(b'+') => (None, Some(new)),
                _ => break,
            };
            hunk.lines.push(DiffLine {
                old: left,
                new: right,
                text: clean(&line[1..]),
                no_newline: false,
                changed: Vec::new(),
            });
            old = old.saturating_add(u32::from(left.is_some()));
            new = new.saturating_add(u32::from(right.is_some()));
        }
        hunk.align();
        hunks.push(hunk);
    }
    hunks
}

fn starts(header: &str) -> Option<(u32, u32)> {
    let (ranges, _) = header.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let start = |range: &str| range.split(',').next()?.parse().ok();
    Some((start(old)?, start(new)?))
}

// Expand tabs before calculating byte ranges so they agree with the syntax colours.
fn clean(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' => clean.push_str("    "),
            c if c.is_control() => clean.push('�'),
            c => clean.push(c),
        }
    }
    clean
}

impl Hunk {
    fn align(&mut self) {
        let mut i = 0;
        while i < self.lines.len() {
            if self.lines[i].old.is_some() && self.lines[i].new.is_some() {
                self.split.push((Some(i), Some(i)));
                i += 1;
                continue;
            }
            let start = i;
            while i < self.lines.len() && self.lines[i].new.is_none() {
                i += 1;
            }
            let middle = i;
            while i < self.lines.len() && self.lines[i].old.is_none() {
                i += 1;
            }

            // Keep each side in source order. Align similar lines first, then pair
            // the gaps by position, leaving an empty cell beside each extra line.
            let (mut old, mut new) = (start, middle);
            for (a, b) in updates(&self.lines[start..middle], &self.lines[middle..i]) {
                let (left, right) = (start + a, middle + b);
                self.pair(old..left, new..right);
                self.pair(left..left + 1, right..right + 1);
                (old, new) = (left + 1, right + 1);
            }
            self.pair(old..middle, new..i);
        }
    }

    fn pair(&mut self, mut old: Range<usize>, mut new: Range<usize>) {
        while !old.is_empty() || !new.is_empty() {
            let pair = (old.next(), new.next());
            if let (Some(a), Some(b)) = pair {
                let (before, after) = self.lines.split_at_mut(b);
                changed_words(&mut before[a], &mut after[0]);
            }
            self.split.push(pair);
        }
    }
}

// Bound the matching cost for generated code. Oversize blocks still pair in order.
const MAX_LINE: usize = 1024;

fn updates(old: &[DiffLine], new: &[DiffLine]) -> Vec<(usize, usize)> {
    if old.is_empty()
        || new.is_empty()
        || old.len() + new.len() == 2
        || old.len().saturating_mul(new.len()) > 4096
        || old.iter().chain(new).any(|l| l.text.len() > MAX_LINE)
    {
        return Vec::new();
    }
    let old: Vec<_> = old.iter().map(|l| l.text.as_str()).collect();
    let new: Vec<_> = new.iter().map(|l| l.text.as_str()).collect();
    let script = EditScript::configure()
        .context_lines(0)
        .moves(false)
        .copies(false)
        .splits(false)
        .build(&TextDiff::from_slices(&old, &new));
    script
        .into_actions()
        .into_iter()
        .filter_map(|action| match action {
            EditAction::Update {
                old_index,
                new_index,
            } => Some((old_index, new_index)),
            _ => None,
        })
        .collect()
}

fn changed_words(old: &mut DiffLine, new: &mut DiffLine) {
    if old.text.len().max(new.text.len()) > MAX_LINE {
        return;
    }
    let diff = TextDiff::from_unicode_words(&old.text, &new.text);
    let (mut left, mut right) = (0, 0);
    for change in diff.iter_all_changes() {
        let len = change.value().len();
        match change.tag() {
            ChangeTag::Delete => old.changed.push(left..left + len),
            ChangeTag::Insert => new.changed.push(right..right + len),
            ChangeTag::Equal => {}
        }
        if change.old_index().is_some() {
            left += len;
        }
        if change.new_index().is_some() {
            right += len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_and_deleted_files_have_only_one_set_of_line_numbers() {
        let added = parse("@@ -0,0 +1,2 @@\n+one\n+two");
        assert_eq!(numbers(&added[0]), [(None, Some(1)), (None, Some(2))]);
        let deleted = parse("@@ -1 +0,0 @@\n-one");
        assert_eq!(numbers(&deleted[0]), [(Some(1), None)]);
    }

    fn numbers(hunk: &Hunk) -> Vec<(Option<u32>, Option<u32>)> {
        hunk.lines.iter().map(|line| (line.old, line.new)).collect()
    }

    #[test]
    fn a_rename_without_edits_has_no_hunks() {
        assert!(parse("similarity index 100%\nrename from old.rs\nrename to new.rs").is_empty());
    }

    #[test]
    fn each_hunk_starts_numbering_again_and_newline_markers_take_no_number() {
        let hunks = parse(
            "@@ -9,2 +10 @@ fn old()\n-a\n b\n@@ -42 +42 @@ fn new()\n-last\n\\ No newline at end of file\n+more",
        );
        assert_eq!(hunks.len(), 2);
        assert_eq!(numbers(&hunks[0]), [(Some(9), None), (Some(10), Some(10))]);
        assert_eq!(hunks[1].header, "@@ -42 +42 @@ fn new()");
        assert_eq!(numbers(&hunks[1]), [(Some(42), None), (None, Some(42))]);
        assert!(hunks[1].lines[0].no_newline);
        assert!(!hunks[1].lines[1].no_newline);
    }

    #[test]
    fn large_replacements_keep_both_sides_in_order() {
        let patch = format!(
            "@@ -1,100 +1,101 @@\n{}{}",
            "-old\n".repeat(100),
            "+new\n".repeat(101)
        );
        let hunks = parse(&patch);
        let h = &hunks[0];
        assert_eq!(h.split.len(), 101);
        assert_eq!(h.split[99], (Some(99), Some(199)));
        assert_eq!(h.split[100], (None, Some(200)));
    }

    #[test]
    fn a_new_line_before_a_replacement_gets_no_partner() {
        let hunks =
            parse("@@ -8,2 +8,3 @@\n-let value = f(café);\n+log();\n+let value = f(thé);\n done");
        let h = &hunks[0];
        assert_eq!(
            h.split,
            [(None, Some(1)), (Some(0), Some(2)), (Some(3), Some(3))]
        );
        let changed = |line: &DiffLine| {
            line.changed
                .iter()
                .map(|r| &line.text[r.clone()])
                .collect::<String>()
        };
        assert_eq!(changed(&h.lines[0]), "café");
        assert_eq!(changed(&h.lines[2]), "thé");
        assert!(h.lines[1].changed.is_empty());
    }
}
