//! Unified diffs between a document and its canonical form.
//!
//! `selagraph fmt --diff` prints the changes the formatter would make as a
//! unified diff with context lines instead of the whole formatted text. The
//! diff is a pure function of the two texts: a longest-common-subsequence line
//! diff grouped into hunks with [`CONTEXT`] unchanged lines around each
//! change.

/// The number of context lines around a change in a unified diff.
pub const CONTEXT: usize = 3;

/// One line of the edit script. Each line carries its own trailing newline
/// where the text has one, so texts that differ only in their final newline
/// compare as different lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line<'a> {
    Equal(&'a str),
    Delete(&'a str),
    Insert(&'a str),
}

/// The unified diff between `old` and `new`, labelled `old_label` and
/// `new_label`, with `context` unchanged lines around each change.
///
/// An empty string is returned when the texts are equal. Each hunk is headed
/// `@@ -old_start,old_count +new_start,new_count @@`; a line that has no
/// trailing newline is followed by `\ No newline at end of file`.
pub fn unified_diff(
    old: &str,
    new: &str,
    old_label: &str,
    new_label: &str,
    context: usize,
) -> String {
    if old == new {
        return String::new();
    }
    let old_lines = split_lines(old);
    let new_lines = split_lines(new);
    let script = diff_lines(&old_lines, &new_lines);
    let hunks = hunks(&script, context);
    if hunks.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    out.push_str(&format!("--- {old_label}\n"));
    out.push_str(&format!("+++ {new_label}\n"));
    let mut old_before = 0usize;
    let mut new_before = 0usize;
    let mut cursor = 0usize;
    for (start, end) in hunks {
        advance(&script[cursor..start], &mut old_before, &mut new_before);
        let (old_count, new_count) = counts(&script[start..=end]);
        let old_start = if old_count == 0 {
            old_before
        } else {
            old_before + 1
        };
        let new_start = if new_count == 0 {
            new_before
        } else {
            new_before + 1
        };
        out.push_str(&format!(
            "@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
        ));
        for line in &script[start..=end] {
            match line {
                Line::Equal(text) => push_line(&mut out, ' ', text),
                Line::Delete(text) => push_line(&mut out, '-', text),
                Line::Insert(text) => push_line(&mut out, '+', text),
            }
        }
        advance(&script[start..=end], &mut old_before, &mut new_before);
        cursor = end + 1;
    }
    out
}

fn split_lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn push_line(out: &mut String, prefix: char, line: &str) {
    out.push(prefix);
    out.push_str(line);
    if !line.ends_with('\n') {
        out.push_str("\n\\ No newline at end of file\n");
    }
}

fn advance(lines: &[Line<'_>], old: &mut usize, new: &mut usize) {
    for line in lines {
        match line {
            Line::Equal(_) => {
                *old += 1;
                *new += 1;
            }
            Line::Delete(_) => *old += 1,
            Line::Insert(_) => *new += 1,
        }
    }
}

fn counts(lines: &[Line<'_>]) -> (usize, usize) {
    let mut old = 0usize;
    let mut new = 0usize;
    advance(lines, &mut old, &mut new);
    (old, new)
}

/// The line diff of two texts: a longest common subsequence of their lines,
/// with the lines only one side has as deletions and insertions. Documents
/// large enough that the table would be expensive fall back to replacing the
/// whole text.
fn diff_lines<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Line<'a>> {
    let n = old.len();
    let m = new.len();
    if n.saturating_mul(m) > 4_000_000 {
        return old
            .iter()
            .map(|line| Line::Delete(line))
            .chain(new.iter().map(|line| Line::Insert(line)))
            .collect();
    }
    let width = m + 1;
    let mut table = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i * width + j] = if old[i] == new[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let mut script = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if old[i] == new[j] {
            script.push(Line::Equal(old[i]));
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            script.push(Line::Delete(old[i]));
            i += 1;
        } else {
            script.push(Line::Insert(new[j]));
            j += 1;
        }
    }
    while i < n {
        script.push(Line::Delete(old[i]));
        i += 1;
    }
    while j < m {
        script.push(Line::Insert(new[j]));
        j += 1;
    }
    script
}

/// Group the changed lines into hunks: each change with `context` unchanged
/// lines on either side, merged where two regions meet.
fn hunks(script: &[Line<'_>], context: usize) -> Vec<(usize, usize)> {
    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for (index, line) in script.iter().enumerate() {
        if matches!(line, Line::Equal(_)) {
            continue;
        }
        let start = index.saturating_sub(context);
        let end = (index + context).min(script.len().saturating_sub(1));
        match hunks.last_mut() {
            Some((_, last_end)) if start <= *last_end + 1 => {
                if end > *last_end {
                    *last_end = end;
                }
            }
            _ => hunks.push((start, end)),
        }
    }
    hunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_texts_have_no_diff() {
        assert_eq!(unified_diff("a\nb\n", "a\nb\n", "a", "b", CONTEXT), "");
    }

    #[test]
    fn a_changed_line_is_a_hunk_with_context() {
        let diff = unified_diff("a\nb\nc\n", "a\nB\nc\n", "doc.sel", "doc.sel", CONTEXT);
        assert_eq!(
            diff,
            "--- doc.sel\n+++ doc.sel\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n"
        );
    }

    #[test]
    fn changes_far_apart_are_separate_hunks() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n";
        let new = "one\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\nlast\n";
        let diff = unified_diff(old, new, "a", "b", CONTEXT);
        assert!(diff.contains("@@ -1,4 +1,4 @@"), "{diff}");
        assert!(diff.contains("@@ -9,4 +9,4 @@"), "{diff}");
        assert!(diff.contains("-1\n+one\n"), "{diff}");
        assert!(diff.contains("-12\n+last\n"), "{diff}");
    }

    #[test]
    fn a_dropped_final_newline_is_reported() {
        let diff = unified_diff("a\n", "a", "a", "b", CONTEXT);
        assert!(diff.contains("-a\n"), "{diff}");
        assert!(
            diff.contains("+a\n\\ No newline at end of file\n"),
            "{diff}"
        );
    }

    #[test]
    fn an_insertion_into_an_empty_text_has_a_zero_old_count() {
        let diff = unified_diff("", "x\n", "a", "b", CONTEXT);
        assert!(diff.contains("@@ -0,0 +1,1 @@"), "{diff}");
        assert!(diff.contains("+x\n"), "{diff}");
    }
}
