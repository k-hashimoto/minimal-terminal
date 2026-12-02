//! The group-tab bar's mascot (`ui.mascot`): a sitting cat in 12x11 dots, kept as text in the code.
//! Painted as a few solid rectangles at whole-pixel positions (`SCALE` px per dot), so the dots stay
//! sharp; it is a still picture, so it never asks for a redraw.

/// `#` = body, `.` = nothing, `o` = eye (the background shows through).
pub const ART: [&str; 11] = [
    "#.#......#.#",
    "############",
    "############",
    "##o######o##",
    "##o######o##",
    "############",
    ".##########.",
    ".##########.",
    ".##########.",
    "..##....##.#",
    "..##....##.#",
];

/// Pixels per dot.
pub const SCALE: f32 = 2.0;
pub const WIDTH: usize = 12;
pub const HEIGHT: usize = 11;
/// Below this window width (px) the tabs get the room and the mascot is hidden.
pub const MIN_WINDOW_PX: f32 = 700.0;

/// Horizontal runs of `ch` per row: `(row, first column, length)`.
pub fn runs(ch: char) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    for (y, row) in ART.iter().enumerate() {
        let cells: Vec<char> = row.chars().collect();
        let mut x = 0;
        while x < cells.len() {
            if cells[x] == ch {
                let start = x;
                while x < cells.len() && cells[x] == ch {
                    x += 1;
                }
                out.push((y, start, x - start));
            } else {
                x += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn art_is_a_rectangle_of_known_chars() {
        assert_eq!(ART.len(), HEIGHT);
        for r in ART {
            assert_eq!(r.chars().count(), WIDTH, "{r}");
            assert!(r.chars().all(|c| "#.o".contains(c)));
        }
    }

    #[test]
    fn runs_merge_neighbours_per_row() {
        let body = runs('#');
        assert!(body.contains(&(1, 0, 12)));
        assert!(body.contains(&(0, 0, 1)) && body.contains(&(0, 2, 1)));
        let dots: usize = ART.iter().map(|r| r.chars().filter(|c| *c == '#').count()).sum();
        assert_eq!(body.iter().map(|r| r.2).sum::<usize>(), dots, "every dot is covered once");
        assert_eq!(runs('o').len(), 4);
    }
}
