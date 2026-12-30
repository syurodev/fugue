//! Where rows stand in the code view when blank rows are made for removed lines (FUG-496): plain
//! counting, with no GPUI. Buffer lines and content rows count from 0; a content row counts the
//! blank rows too.
//!
//! Owner: the Kit layer. Callers: `code_layer`.

/// A place removed lines can be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub id: u32,
    /// The buffer line the blank rows are made above; the number of lines for those below the last.
    pub row: usize,
    /// The blank rows made for them this frame.
    pub rows: u32,
    pub open: bool,
}

/// The blank rows above buffer line `row`. `places` are in the order of the text.
pub(crate) fn rows_before(places: &[Place], row: usize) -> u32 {
    places.iter().take_while(|place| place.row <= row).fold(0, |all, place| all.saturating_add(place.rows))
}

/// The buffer line at content row `row`; a blank row belongs to the line after it.
pub(crate) fn line_at(places: &[Place], row: u32) -> u32 {
    let mut above = 0;
    for place in places {
        let start = u32::try_from(place.row).unwrap_or(u32::MAX).saturating_add(above);
        if row < start {
            break;
        }
        if row < start.saturating_add(place.rows) {
            return start - above;
        }
        above += place.rows;
    }
    row - above
}

/// The scroll offset (negative downwards, as the editor's) that keeps what is looked at still while
/// the blocks that start above the top of the view go from `was` to `now`.
pub(crate) fn held_scroll(scroll_y: f32, row_height: f32, was: &[Place], now: &[Place]) -> f32 {
    let mut above = 0;
    let mut y = scroll_y;
    for place in was {
        let top = (place.row as f32 + above as f32) * row_height;
        above += place.rows;
        if top >= -scroll_y {
            break;
        }
        if let Some(after) = now.iter().find(|after| after.id == place.id) {
            y -= (after.rows as f32 - place.rows as f32) * row_height;
        }
    }
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(id: u32, row: usize, rows: u32) -> Place {
        Place { id, row, rows, open: rows > 0 }
    }

    #[test]
    fn blank_rows_stand_above_their_line_and_belong_to_it() {
        let places = [place(1, 0, 2), place(2, 3, 1)];
        assert_eq!([0, 2, 3, 9].map(|row| rows_before(&places, row)), [2, 2, 3, 3]);
        assert_eq!([0, 1, 2, 3, 4, 5, 6, 7].map(|row| line_at(&places, row)), [0, 0, 0, 1, 2, 3, 3, 4]);
    }

    #[test]
    fn the_view_follows_a_block_above_it_and_not_one_in_or_below_it() {
        let shut = [place(1, 2, 0), place(2, 50, 0)];
        let open = [place(1, 2, 3), place(2, 50, 4)];
        // Row 10 is at the top: the first block is above it, the second below.
        assert_eq!(held_scroll(-200.0, 20.0, &shut, &open), -260.0);
        assert_eq!(held_scroll(-260.0, 20.0, &open, &shut), -200.0);
        // At the top of the file, and a block that starts at the top of the view, nothing moves.
        assert_eq!(held_scroll(0.0, 20.0, &shut, &open), 0.0);
        assert_eq!(held_scroll(-40.0, 20.0, &shut, &open), -40.0);
    }
}
