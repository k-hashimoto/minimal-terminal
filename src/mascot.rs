//! The group-tab bar's mascot (`ui.mascot`): a sitting cat in 9x8 dots, kept as text in the code.
//! Painted as a few solid rectangles at whole-pixel positions (`SCALE` px per dot), so the dots stay
//! sharp. It only moves now and then (a blink, a flick of the tail) from one single-shot timer;
//! between those moments nothing is redrawn.

/// Frames: `#` = body, `.` = nothing, `o` = eye (the background shows through).
pub const FRAMES: [[&str; 8]; 3] = [
    // 0: resting
    ["#.....#..", "#######..", "#o###o#..", "#######..", ".######..", ".######..", ".########", ".##..##.."],
    // 1: eyes closed
    ["#.....#..", "#######..", "#######..", "#######..", ".######..", ".######..", ".########", ".##..##.."],
    // 2: tail up
    ["#.....#..", "#######..", "#o###o#..", "#######..", ".######.#", ".######.#", ".########", ".##..##.."],
];
pub const REST: usize = 0;

/// Pixels per dot.
pub const SCALE: f32 = 2.0;
pub const WIDTH: usize = 9;
pub const HEIGHT: usize = 8;
/// Below this window width (px) the tabs get the room and the mascot is hidden.
pub const MIN_WINDOW_PX: f32 = 700.0;

/// Width of the cat's yard at the right end of the bar, and how far the cat can walk in it (px).
pub const YARD_PX: f32 = 144.0;
pub const TRAVEL_PX: f32 = YARD_PX - WIDTH as f32 * SCALE;
/// A walk: one step every `STEP_MS`, `SCALE` px at a time (whole pixels, so the dots stay sharp).
pub const STEP_MS: u64 = 120;

/// The next walk: seconds to wait (30..=120) and where to (a multiple of `SCALE` within the yard).
pub fn next_walk(seed: u64) -> (u64, f32) {
    // Spread the seed's bits a little: it is a clock reading, its low bits are not very random.
    let h = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 20;
    let wait = 30 + h % 91;
    let stops = (TRAVEL_PX / SCALE) as u64 + 1;
    (wait, ((h / 91) % stops) as f32 * SCALE)
}

/// One step from `x` towards `target` (never past it).
pub fn step_towards(x: f32, target: f32) -> f32 {
    if (target - x).abs() <= SCALE { target } else { x + SCALE.copysign(target - x) }
}

/// One movement: which frame to show, and for how long (ms).
pub fn next_event(seed: u64) -> (u64, usize, u64) {
    let wait_secs = 4 + (seed / 4) % 6; // 4..=9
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
        assert!(body.contains(&(1, 0, 7)));
        let dots: usize = FRAMES[REST].iter().map(|r| r.chars().filter(|c| *c == '#').count()).sum();
        assert_eq!(body.iter().map(|r| r.2).sum::<usize>(), dots, "every dot is covered once");
        assert_eq!(runs(REST, 'o').len(), 2);
        assert_eq!(runs(1, 'o').len(), 0, "eyes closed");
    }

    #[test]
    fn walks_are_rare_and_stay_in_the_yard() {
        for seed in 0..5000u64 {
            let (wait, to) = next_walk(seed.wrapping_mul(7919));
            assert!((30..=120).contains(&wait));
            assert!((0.0..=TRAVEL_PX).contains(&to) && to % SCALE == 0.0, "{to}");
        }
        // Different seeds reach different places.
        let places: std::collections::HashSet<u32> = (0..200u64).map(|s| next_walk(s * 1_000_003).1 as u32).collect();
        assert!(places.len() > 10);
    }

    #[test]
    fn steps_arrive_exactly() {
        let (mut x, to) = (10.0_f32, 3.0 * SCALE);
        let mut n = 0;
        while x != to {
            x = step_towards(x, to);
            n += 1;
            assert!(n < 100);
        }
        assert_eq!(n, 2);
        assert_eq!(step_towards(0.0, 0.0), 0.0);
        assert_eq!(step_towards(0.0, 126.0), SCALE);
    }

    #[test]
    fn events_are_rare_and_short() {
        for seed in 0..1000u64 {
            let (wait, frame, hold) = next_event(seed);
            assert!((4..=9).contains(&wait));
            assert!(frame != REST && frame < FRAMES.len());
            assert!((100..=300).contains(&hold));
        }
    }
}
