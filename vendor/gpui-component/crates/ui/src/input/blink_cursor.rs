use gpui::{Context, Pixels, Task, px};
use instant::Duration;

static INTERVAL: Duration = Duration::from_millis(500);
static PAUSE_DELAY: Duration = Duration::from_millis(300);

#[cfg(not(target_os = "macos"))]
pub(super) const CURSOR_WIDTH: Pixels = px(2.);
#[cfg(target_os = "macos")]
pub(super) const CURSOR_WIDTH: Pixels = px(1.5);

/// A focused, active input owns one blink timer. Inactive inputs own none.
pub(crate) struct BlinkCursor {
    visible: bool,
    paused: bool,
    running: bool,
    epoch: usize,
    _task: Task<()>,
}
impl BlinkCursor {
    pub fn new() -> Self {
        Self {
            visible: false,
            paused: false,
            running: false,
            epoch: 0,
            _task: Task::ready(()),
        }
    }
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        self.running = true;
        self.paused = false;
        self.visible = true;
        self.epoch = self.epoch.wrapping_add(1);
        cx.notify();
        self.schedule(INTERVAL, cx);
    }
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if !self.running && !self.paused && !self.visible {
            return;
        }
        self.running = false;
        self.paused = false;
        self.visible = false;
        self.epoch = self.epoch.wrapping_add(1);
        self._task = Task::ready(());
        cx.notify();
    }
    fn schedule(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let epoch = self.epoch;
        self._task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            _ = this.update(cx, |cursor, cx| {
                if !cursor.running || cursor.epoch != epoch {
                    return;
                }
                cursor.paused = false;
                cursor.visible = !cursor.visible;
                cx.notify();
                cursor.schedule(INTERVAL, cx);
            });
        });
    }
    pub fn visible(&self) -> bool {
        self.paused || self.visible
    }
    pub fn pause(&mut self, cx: &mut Context<Self>) {
        // Programmatic edits in an inactive input cannot restart its blink loop.
        if !self.running {
            return;
        }
        self.paused = true;
        self.visible = true;
        self.epoch = self.epoch.wrapping_add(1);
        cx.notify();
        self.schedule(PAUSE_DELAY, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, TestAppContext};

    #[gpui::test]
    fn stopped_and_paused_timers_cannot_restart_and_focus_can_resume(cx: &mut TestAppContext) {
        let cursor = cx.new(|_| BlinkCursor::new());
        cursor.update(cx, |cursor, cx| cursor.start(cx));
        cx.run_until_parked();
        let epoch = cursor.read_with(cx, |v, _| v.epoch);
        cursor.update(cx, |cursor, cx| cursor.start(cx));
        assert_eq!(
            cursor.read_with(cx, |v, _| v.epoch),
            epoch,
            "repeated focus must not restart a running timer"
        );
        cx.background_executor
            .advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
        assert!(!cursor.read_with(cx, |v, _| v.visible()));
        cursor.update(cx, |cursor, cx| cursor.pause(cx));
        cursor.update(cx, |cursor, cx| cursor.stop(cx));
        let stopped = cursor.read_with(cx, |v, _| v.epoch);
        cx.background_executor.advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        assert!(
            !cursor.read_with(cx, |v, _| v.running) && !cursor.read_with(cx, |v, _| v.visible())
        );
        assert_eq!(cursor.read_with(cx, |v, _| v.epoch), stopped);
        cursor.update(cx, |cursor, cx| cursor.pause(cx));
        cx.background_executor.advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert!(
            !cursor.read_with(cx, |v, _| v.visible()),
            "programmatic edits cannot wake an inactive input"
        );
        cursor.update(cx, |cursor, cx| cursor.start(cx));
        assert!(cursor.read_with(cx, |v, _| v.visible()));
        cx.run_until_parked();
        cx.background_executor
            .advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
        assert!(
            !cursor.read_with(cx, |v, _| v.visible()),
            "reactivation must resume blinking"
        );
        cursor.update(cx, |cursor, cx| cursor.stop(cx));
    }
}
