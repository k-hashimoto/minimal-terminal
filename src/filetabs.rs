//! Bookkeeping of the file tabs inside one editor pane (pure index math, unit-tested).

/// Index of the active tab after the tab at `closed` was removed from a list that now has `len_after` tabs
/// (`len_after >= 1`). Closing the active tab activates its right neighbour (the last one when it was last).
pub fn active_after_close(active: usize, closed: usize, len_after: usize) -> usize {
    debug_assert!(len_after >= 1);
    if closed < active {
        active - 1
    } else if closed == active {
        closed.min(len_after - 1)
    } else {
        active
    }
}

/// Index of the active tab after the tab at `from` was moved to position `to` (the tab it was dropped on:
/// `Vec::remove(from)` then `insert(to)`).
pub fn active_after_move(active: usize, from: usize, to: usize) -> usize {
    if active == from {
        to
    } else if from < active && to >= active {
        active - 1
    } else if from > active && to <= active {
        active + 1
    } else {
        active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_active_tab_follows_a_move() {
        // [a b c d]: apply the move to a list of names and look at where the active one went
        for (active, from, to) in (0..4).flat_map(|a| (0..4).flat_map(move |f| (0..4).map(move |t| (a, f, t)))) {
            let mut v = vec!['a', 'b', 'c', 'd'];
            let name = v[active];
            let x = v.remove(from);
            v.insert(to, x);
            assert_eq!(v[active_after_move(active, from, to)], name, "active {active}, {from} -> {to}");
        }
    }

    #[test]
    fn closing_keeps_the_active_tab_or_picks_a_neighbour() {
        // [a b c d], active b(1)
        assert_eq!(active_after_close(1, 3, 3), 1); // close d: b stays
        assert_eq!(active_after_close(1, 0, 3), 0); // close a: b shifts left
        assert_eq!(active_after_close(1, 1, 3), 1); // close b itself: c takes its place
        // active is the last tab and is closed: the new last one
        assert_eq!(active_after_close(3, 3, 3), 2);
        assert_eq!(active_after_close(0, 0, 1), 0);
    }
}
