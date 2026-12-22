//! Order in which windows close on quit. Independent of GPUI for testing.

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step<W> {
    /// No quit is running, or a window is still asking about its documents.
    Idle,
    /// The next window has an operation in progress. Try again later.
    Wait,
    Close(W),
    /// Windows opened during the quit remain.
    Stopped,
    Finish,
}
pub(super) struct Queue<W> {
    active: bool,
    pending: Vec<W>,
    current: Option<W>,
}
impl<W> Default for Queue<W> {
    fn default() -> Self {
        Self {
            active: false,
            pending: vec![],
            current: None,
        }
    }
}
impl<W: Copy + PartialEq> Queue<W> {
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn start(&mut self, windows: impl DoubleEndedIterator<Item = W>) {
        self.active = true;
        self.current = None;
        self.pending = windows.rev().collect();
    }
    pub fn cancel(&mut self) {
        *self = Self::default();
    }
    /// An operation finished and left its window open. Only the window that is being
    /// closed can cancel the quit; background work elsewhere, such as Auto Save, cannot.
    pub fn ended(&mut self, window: W) -> bool {
        let cancelled = self.active && self.current == Some(window);
        if cancelled {
            self.cancel();
        }
        cancelled
    }
    pub fn closed(&mut self, window: W) {
        if self.current == Some(window) {
            self.current = None;
        }
    }
    /// `open` lists the remaining windows and whether each one is busy.
    pub fn next(&mut self, open: &[(W, bool)]) -> Step<W> {
        if !self.active || self.current.is_some() {
            return Step::Idle;
        }
        while let Some(&window) = self.pending.last() {
            match open.iter().find(|(w, _)| *w == window) {
                None => _ = self.pending.pop(),
                Some((_, true)) => return Step::Wait,
                Some((_, false)) => {
                    self.pending.pop();
                    self.current = Some(window);
                    return Step::Close(window);
                }
            }
        }
        if open.is_empty() {
            Step::Finish
        } else {
            Step::Stopped
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn started(windows: &[u8]) -> Queue<u8> {
        let mut q = Queue::default();
        q.start(windows.iter().copied());
        q
    }
    #[test]
    fn auto_save_in_another_window_does_not_cancel_quit() {
        let mut q = started(&[1, 2]);
        assert_eq!(q.next(&[(1, false), (2, false)]), Step::Close(1));
        // Window 1 shows its prompt while window 2 saves in the background.
        assert!(!q.ended(2));
        assert!(q.active());
        q.closed(1);
        assert_eq!(q.next(&[(2, true)]), Step::Wait);
        assert_eq!(q.next(&[(2, false)]), Step::Close(2));
        q.closed(2);
        assert_eq!(q.next(&[]), Step::Finish);
    }
    #[test]
    fn cancelling_the_prompt_allows_another_quit() {
        let mut q = started(&[1, 2]);
        assert_eq!(q.next(&[(1, false), (2, false)]), Step::Close(1));
        assert!(q.ended(1));
        assert!(!q.active());
        assert_eq!(q.next(&[(1, false), (2, false)]), Step::Idle);
        q.start([1, 2].into_iter());
        assert_eq!(q.next(&[(1, false), (2, false)]), Step::Close(1));
    }
    #[test]
    fn windows_closed_or_opened_during_quit() {
        let mut q = started(&[1, 2, 3]);
        assert_eq!(
            q.next(&[(1, false), (2, false), (3, false)]),
            Step::Close(1)
        );
        // Closing window 2 by hand must not start another prompt beside the first.
        q.closed(2);
        assert_eq!(q.next(&[(1, true), (3, false)]), Step::Idle);
        q.closed(1);
        assert_eq!(q.next(&[(3, false), (4, false)]), Step::Close(3));
        q.closed(3);
        assert_eq!(q.next(&[(4, false)]), Step::Stopped);
    }
}
