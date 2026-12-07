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

#[cfg(test)]
mod tests {
    use super::*;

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
