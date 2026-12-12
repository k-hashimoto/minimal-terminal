//! Pure decisions behind `mt-edit` (no GUI types, so they can be unit tested):
//! where a requested file goes, and the bookkeeping of `--wait` requests.

use std::{cell::Cell, collections::HashMap, hash::Hash, rc::Rc};

use crate::{pane::ipc_proto::Reply, settings::config::OpenSplit};

/// Direction of the split that makes room for a new editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitAxis {
    /// New editor to the right of the calling pane (panes side by side).
    Right,
    /// New editor below the calling pane.
    Down,
    /// New editor to the left of the calling pane.
    Left,
    /// New editor above the calling pane.
    Up,
}

/// `editor.open_split` resolved for one request. `in_side_by_side`: the calling pane has
/// an ancestor split whose panes sit side by side (separated by a vertical line), i.e. the
/// window is already divided horizontally. `Auto` then opens *below* (so the width is not
/// narrowed further) and otherwise to the right; `Right` / `Down` are always that direction.
pub fn split_axis(setting: OpenSplit, in_side_by_side: bool) -> SplitAxis {
    match setting {
        OpenSplit::Right => SplitAxis::Right,
        OpenSplit::Down => SplitAxis::Down,
        OpenSplit::Left => SplitAxis::Left,
        OpenSplit::Up => SplitAxis::Up,
        OpenSplit::Auto if in_side_by_side => SplitAxis::Down,
        OpenSplit::Auto => SplitAxis::Right,
    }
}

/// What to do with the first requested file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dest<T> {
    /// Some editor pane already shows this file: focus it (wins over everything).
    Focus(T),
    /// Swap this editor pane's buffer for the file.
    Replace(T),
    /// The tab has no editor pane: split a new one next to the calling pane.
    Split,
}

/// The editor of `tab_editors` (the calling tab's editor panes) that had the focus last.
/// `mru` lists editors by focus, most recent LAST; an editor never focused falls back
/// to the first one of the tab.
pub fn pick_target<T: Copy + PartialEq>(tab_editors: &[T], mru: &[T]) -> Option<T> {
    mru.iter().rev().find(|m| tab_editors.contains(m)).or(tab_editors.first()).copied()
}

/// `existing`: an editor (anywhere) that already has the file; `target`: see [`pick_target`].
pub fn decide<T: Copy + PartialEq>(existing: Option<T>, target: Option<T>) -> Dest<T> {
    match (existing, target) {
        (Some(e), _) => Dest::Focus(e),
        (None, Some(t)) => Dest::Replace(t),
        (None, None) => Dest::Split,
    }
}

/// Record that `id` was focused (moves it to the end; the list stays short).
pub fn touch<T: Copy + PartialEq>(mru: &mut Vec<T>, id: T) {
    mru.retain(|m| *m != id);
    mru.push(id);
    if mru.len() > 64 {
        mru.remove(0);
    }
}

/// A `mt-edit --wait` request: answers `closed` once every editor pane it opened has
/// been closed (or its file replaced).
pub struct WaitGroup {
    left: Cell<usize>,
    reply: smol::channel::Sender<Reply>,
}

/// Pending `--wait` requests by the editor pane they wait for.
pub struct Waiters<K: Hash + Eq + Copy>(HashMap<K, Vec<Rc<WaitGroup>>>);

impl<K: Hash + Eq + Copy> Default for Waiters<K> {
    fn default() -> Self {
        Waiters(HashMap::new())
    }
}

impl<K: Hash + Eq + Copy> Waiters<K> {
    /// Wait for `ids` (distinct); with none, answer `closed` right away.
    pub fn add(&mut self, ids: Vec<K>, reply: smol::channel::Sender<Reply>) {
        if ids.is_empty() {
            let _ = reply.try_send(Reply::closed());
            return;
        }
        let wg = Rc::new(WaitGroup { left: Cell::new(ids.len()), reply });
        for id in ids {
            self.0.entry(id).or_default().push(wg.clone());
        }
    }

    /// Everything waiting on a key for which `gone` holds is released (a whole pane closed).
    pub fn release_where(&mut self, gone: impl Fn(&K) -> bool) {
        let keys: Vec<K> = self.0.keys().copied().filter(|k| gone(k)).collect();
        self.release(&keys);
    }

    /// The files in panes `ids` are gone (pane closed, or another file loaded into it).
    pub fn release(&mut self, ids: &[K]) {
        for id in ids {
            for wg in self.0.remove(id).unwrap_or_default() {
                wg.left.set(wg.left.get().saturating_sub(1));
                if wg.left.get() == 0 {
                    let _ = wg.reply.try_send(Reply::closed());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_is_the_last_focused_editor_of_the_calling_tab() {
        // tab has editors 1, 2, 3; 2 was focused most recently (7 is in another tab).
        assert_eq!(pick_target(&[1, 2, 3], &[3, 2, 7]), Some(2));
        assert_eq!(pick_target(&[1, 2, 3], &[2, 3]), Some(3));
        // editors of other tabs are never targets, however recent
        assert_eq!(pick_target(&[1], &[1, 9]), Some(1));
        assert_eq!(pick_target(&[1, 2], &[9]), Some(1), "never focused: first editor of the tab");
        assert_eq!(pick_target::<u32>(&[], &[1, 2]), None, "no editor in the tab");
    }

    #[test]
    fn touch_moves_to_the_end_without_duplicates() {
        let mut m = vec![1, 2, 3];
        touch(&mut m, 1);
        assert_eq!(m, [2, 3, 1]);
        for i in 0..100 {
            touch(&mut m, i + 10);
        }
        assert_eq!(m.len(), 64);
        assert_eq!(*m.last().unwrap(), 109);
    }

    #[test]
    fn destination_prefers_focus_then_replace_then_split() {
        assert_eq!(decide(Some(5), Some(2)), Dest::Focus(5), "already open wins over reuse");
        assert_eq!(decide(None, Some(2)), Dest::Replace(2));
        assert_eq!(decide::<u32>(None, None), Dest::Split);
        assert_eq!(decide(Some(5), None), Dest::Focus(5));
    }

    #[test]
    fn split_axis_auto_goes_down_only_inside_a_side_by_side_split() {
        // auto: no split / only stacked (top-bottom) splits above the pane => right
        assert_eq!(split_axis(OpenSplit::Auto, false), SplitAxis::Right);
        // auto: some ancestor has panes side by side => below the calling pane
        assert_eq!(split_axis(OpenSplit::Auto, true), SplitAxis::Down);
        // right/down never depend on the layout
        for sbs in [false, true] {
            assert_eq!(split_axis(OpenSplit::Right, sbs), SplitAxis::Right);
            assert_eq!(split_axis(OpenSplit::Down, sbs), SplitAxis::Down);
            assert_eq!(split_axis(OpenSplit::Left, sbs), SplitAxis::Left);
            assert_eq!(split_axis(OpenSplit::Up, sbs), SplitAxis::Up);
        }
    }

    /// The ancestor-axis scan the workspace does, on a plain tree.
    enum T {
        Leaf(u32),
        Split { side_by_side: bool, kids: Vec<T> },
    }
    fn in_sbs(t: &T, id: u32, above: bool) -> Option<bool> {
        match t {
            T::Leaf(i) => (*i == id).then_some(above),
            T::Split { side_by_side, kids } => kids.iter().find_map(|k| in_sbs(k, id, above || *side_by_side)),
        }
    }

    #[test]
    fn chained_files_follow_the_direction_of_the_first_decision() {
        // calling pane 1 in a left|right split: auto => down, and the chain stays down
        let mut tree = T::Split { side_by_side: true, kids: vec![T::Leaf(1), T::Leaf(2)] };
        let first = split_axis(OpenSplit::Auto, in_sbs(&tree, 1, false).unwrap());
        assert_eq!(first, SplitAxis::Down);
        // the workspace decides once per request, so later files reuse `first` even though
        // the new editor 3 now sits in a stacked split inside a side-by-side one
        if let T::Split { kids, .. } = &mut tree {
            kids[0] = T::Split { side_by_side: false, kids: vec![T::Leaf(1), T::Leaf(3)] };
        }
        assert_eq!(in_sbs(&tree, 3, false), Some(true));
        // a lone pane: right; after the first right split the chain stays right (decided once)
        let lone = T::Leaf(1);
        assert_eq!(split_axis(OpenSplit::Auto, in_sbs(&lone, 1, false).unwrap()), SplitAxis::Right);
        // only stacked splits above the pane: right
        let stacked = T::Split { side_by_side: false, kids: vec![T::Leaf(1), T::Leaf(2)] };
        assert_eq!(split_axis(OpenSplit::Auto, in_sbs(&stacked, 1, false).unwrap()), SplitAxis::Right);
        // nested: stacked inside side-by-side counts
        let nested = T::Split {
            side_by_side: true,
            kids: vec![T::Leaf(9), T::Split { side_by_side: false, kids: vec![T::Leaf(1), T::Leaf(2)] }],
        };
        assert_eq!(split_axis(OpenSplit::Auto, in_sbs(&nested, 1, false).unwrap()), SplitAxis::Down);
    }

    fn closed(rx: &smol::channel::Receiver<Reply>) -> bool {
        matches!(rx.try_recv(), Ok(r) if r.event.as_deref() == Some("closed"))
    }

    #[test]
    fn wait_ends_when_every_pane_is_gone_and_a_replaced_file_counts_as_closed() {
        let mut w = Waiters::<u32>::default();
        let (tx, rx) = smol::channel::unbounded();
        w.add(vec![1, 2], tx);
        w.release(&[1]);
        assert!(rx.try_recv().is_err(), "still waiting for pane 2");
        w.release(&[1]); // releasing again does nothing
        assert!(rx.try_recv().is_err());
        w.release(&[2]); // pane 2 got another file: the old file is closed
        assert!(closed(&rx));

        // another waiter for the same pane is released too, the new one keeps waiting
        let (a, ra) = smol::channel::unbounded();
        let (b, rb) = smol::channel::unbounded();
        w.add(vec![3], a);
        w.release(&[3]);
        w.add(vec![3], b);
        assert!(closed(&ra));
        assert!(rb.try_recv().is_err(), "the newly opened file is waited for");
        w.release(&[3]);
        assert!(closed(&rb));
    }

    #[test]
    fn wait_is_per_file_tab_and_a_closing_pane_releases_all_its_tabs() {
        // keys are (pane, file tab id)
        let mut w = Waiters::<(u32, u64)>::default();
        let (tx, rx) = smol::channel::unbounded();
        w.add(vec![(1, 10), (1, 11)], tx);
        w.release(&[(1, 10)]); // one tab closed, the other file is still open
        assert!(rx.try_recv().is_err());
        w.release(&[(1, 11)]);
        assert!(closed(&rx));

        let (tx, rx) = smol::channel::unbounded();
        let (other_tx, other_rx) = smol::channel::unbounded();
        w.add(vec![(1, 12), (1, 13)], tx);
        w.add(vec![(2, 20)], other_tx);
        w.release_where(|(pane, _)| *pane == 1); // pane 1 closed
        assert!(closed(&rx));
        assert!(other_rx.try_recv().is_err(), "pane 2 is untouched");
    }

    #[test]
    fn waiting_for_nothing_answers_at_once() {
        let mut w = Waiters::<u32>::default();
        let (tx, rx) = smol::channel::unbounded();
        w.add(vec![], tx);
        assert!(closed(&rx));
    }
}
