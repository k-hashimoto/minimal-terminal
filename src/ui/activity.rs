//! What a Claude Code session is doing, as shown by the sidebar's activity dots.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    /// claude is generating / running tools.
    Working,
    /// claude is blocked on a permission prompt.
    Waiting,
    /// claude finished its turn and waits for the next input; cleared once the user looks at the pane.
    Done,
}
