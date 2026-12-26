//! Layout that keeps content out of the first screen: blanks, near-empty lines, comment lines and
//! one line again and again. A long input of ordinary lines is not padding and is not found here;
//! it has to be scrolled.

/// This many lines in a row with at most three visible characters each.
const THIN_RUN: usize = 12;
/// This many lines in a row that are thin or a comment.
const IDLE_RUN: usize = 30;
/// This many times the same line in a row.
const SAME_RUN: usize = 16;
/// Past this many lines, more than half of them thin is padding too.
const MANY_LINES: usize = 40;
/// Blanks in wide gaps of one line that push its end to the right of the screen.
const BLANK_COLUMNS: usize = 80;
/// A gap this wide is no spacing between words.
const WIDE_GAP: usize = 8;

fn gap_columns(line: &str) -> usize {
    line.split(|c| !matches!(c, ' ' | '\t'))
        .map(|gap| gap.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>())
        .filter(|columns| *columns >= WIDE_GAP)
        .sum()
}

pub(crate) fn is_padded(text: &str) -> bool {
    let (mut thin_run, mut idle_run, mut same_run) = (0_usize, 0_usize, 0_usize);
    let (mut lines, mut thin_lines) = (0_usize, 0_usize);
    let mut last = "";
    for line in text.split('\n') {
        let trimmed = line.trim_matches([' ', '\t']);
        let thin = trimmed.chars().filter(|c| !matches!(c, ' ' | '\t')).take(4).count() <= 3;
        lines += 1;
        thin_lines += usize::from(thin);
        thin_run = if thin { thin_run + 1 } else { 0 };
        idle_run = if thin || trimmed.starts_with('#') { idle_run + 1 } else { 0 };
        same_run = if !trimmed.is_empty() && trimmed == last { same_run + 1 } else { 1 };
        last = trimmed;
        if thin_run >= THIN_RUN || idle_run >= IDLE_RUN || same_run >= SAME_RUN || gap_columns(line) >= BLANK_COLUMNS {
            return true;
        }
    }
    lines > MANY_LINES && thin_lines * 2 > lines
}
