//! The group-tab bar's mascot (`ui.mascot`): a sitting cat in 9x8 dots, kept as text in the code.
//! Painted as a few solid rectangles at whole-pixel positions (`SCALE` px per dot), so the dots stay
//! sharp. It only moves now and then (a blink, a flick of the tail) from one single-shot timer;
//! between those moments nothing is redrawn.

/// Frames: `#` = body, `.` = nothing, `o` = eye (the background shows through).
pub const FRAMES: [[&str; 8]; 3] = [
    // 0: resting (the tail lies along the floor)
    ["#....#...", "######...", "#o##o#...", "######...", "######...", "######...", "#########", ".#..#...."],
    // 1: eyes closed
    ["#....#...", "######...", "######...", "######...", "######...", "######...", "#########", ".#..#...."],
    // 2: tail up (five dots tall)
    ["#....#...", "######...", "#o##o#..#", "######..#", "######..#", "######..#", "#########", ".#..#...."],
];
pub const REST: usize = 0;

/// Pixels per dot.
pub const SCALE: f32 = 2.0;
pub const WIDTH: usize = 9;
pub const HEIGHT: usize = 8;
/// Below this window width (px) the tabs get the room and the mascot is hidden.
pub const MIN_WINDOW_PX: f32 = 700.0;

/// One movement: which frame to show, and for how long (ms).
pub fn next_event(seed: u64) -> (u64, usize, u64) {
    let wait_secs = 2 + (seed / 4) % 4; // 2..=5
    if seed % 4 == 0 { (wait_secs, 2, 250) } else { (wait_secs, 1, 150) }
}

/// Horizontal runs of `ch` in a frame: `(row, first column, length)`.
pub fn runs(frame: usize, ch: char) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    for (y, row) in FRAMES[frame.min(FRAMES.len() - 1)].iter().enumerate() {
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
    fn frames_share_one_size_and_known_chars() {
        for f in FRAMES {
            assert_eq!(f.len(), HEIGHT);
            for r in f {
                assert_eq!(r.chars().count(), WIDTH, "{r}");
                assert!(r.chars().all(|c| "#.o".contains(c)));
            }
        }
    }

    #[test]
    fn runs_merge_neighbours_per_row() {
        let body = runs(REST, '#');
        assert!(body.contains(&(1, 0, 6)));
        let dots: usize = FRAMES[REST].iter().map(|r| r.chars().filter(|c| *c == '#').count()).sum();
        assert_eq!(body.iter().map(|r| r.2).sum::<usize>(), dots, "every dot is covered once");
        assert_eq!(runs(REST, 'o').len(), 2);
        assert_eq!(runs(1, 'o').len(), 0, "eyes closed");
    }

    #[test]
    fn events_are_rare_and_short() {
        for seed in 0..1000u64 {
            let (wait, frame, hold) = next_event(seed);
            assert!((2..=5).contains(&wait));
            assert!(frame != REST && frame < FRAMES.len());
            assert!((100..=300).contains(&hold));
        }
    }
}
