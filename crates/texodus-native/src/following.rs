//! Synchronized scrolling of the editor and the preview in Split.
//!
//! Positions are compared in visual editor rows, wrapped lines included. Every preview block
//! covers the rows from its first line to the first line of the next block, so both directions
//! are continuous. Text of the same height moves together. Elsewhere the other pane approaches its target over several frames: one source line can
//! correspond to a tall image, and a long hidden fragment to nothing at all.
use super::*;
use gpui_component::RopeExt as _;
use std::{
    ops::Range,
    time::{Duration, Instant},
};

/// Stiffness of the spring that pulls the other pane, per second. A smaller value is smoother
/// and slower: the pane stays about 2 / SPRING seconds behind and stops in about 7 / SPRING.
const SPRING: f32 = 14.;
/// The other pane may move this much faster without smoothing.
const FASTER: f32 = 1.3;
/// Frames to wait for the height of a block that was never shown.
const MEASURE_FRAMES: u8 = 3;

/// A covered window receives no frames. Finish without them after this time.
const FRAME_TIMEOUT: Duration = Duration::from_millis(100);

/// The pane that is catching up with the scrolled one.
pub(super) struct Follow {
    preview_leads: bool,
    row: f32,
    target: f32,
    /// Rows per second.
    speed: f32,
    at: Instant,
    unmeasured: u8,
    _timeout: Option<Task<()>>,
}

/// Next position and speed of a critically damped spring: the pane gains and loses speed
/// gradually and does not swing around the target. At rest the position is exactly the target
/// and the speed is zero. Distances are in rows.
fn ease(
    (row, speed): (f32, f32),
    target: f32,
    seconds: f32,
    page: f32,
    precision: f32,
) -> (f32, f32) {
    let mut left = target - row;
    if left.abs() > page * 3. {
        // Do not run through a whole document after a distant jump.
        left = page.copysign(left);
    }
    let decay = (-SPRING * seconds).exp();
    let pull = SPRING * left - speed;
    let next = (left + pull * seconds) * decay;
    let speed = (speed + SPRING * pull * seconds) * decay;
    let passed = next * left < 0.;
    if passed || next.abs() <= precision && speed.abs() <= precision * SPRING {
        (target, 0.)
    } else {
        (target - next, speed)
    }
}
fn fraction(rows: &Range<f32>, row: f32) -> f32 {
    ((row - rows.start) / (rows.end - rows.start).max(1.)).clamp(0., 1.)
}
/// Visual rows that correspond to a preview block.
fn block_rows(pane: &Pane, state: &InputState, ix: usize) -> Range<f32> {
    let model = &pane.page.model;
    let row = |byte: usize| {
        let line = state.text().offset_to_position(byte).line as usize;
        state.line_to_visual_row(line) as f32
    };
    // Front matter and comments before the first block belong to it.
    let start = if ix == 0 {
        0.
    } else {
        row(model.blocks[ix].bytes.start)
    };
    let end = model
        .next_start(ix)
        .map_or(state.visual_row_count() as f32, row);
    start..end.max(start)
}
fn editor_row(state: &InputState) -> Option<f32> {
    let height = state.line_height().filter(|height| *height > px(0.))?;
    Some((-state.scroll_offset().y / height).max(0.))
}
fn preview_row(pane: &Pane, state: &InputState) -> Option<f32> {
    let top = pane.scroll.logical_scroll_top();
    pane.page.model.blocks.get(top.item_ix)?;
    let rows = block_rows(pane, state, top.item_ix);
    let part = item_height(&pane.scroll, top.item_ix)
        .filter(|height| *height > px(0.))
        .map_or(0., |height| (top.offset_in_item / height).clamp(0., 1.));
    Some(rows.start + (rows.end - rows.start) * part)
}
/// Preview block at a visual row and the scrolled part of it.
fn place(pane: &Pane, state: &InputState, row: f32) -> (usize, f32) {
    let line = state.visual_row_to_line(row as usize);
    // The end of the line also finds a block that starts after indentation.
    let end = state.text().line_end_offset(line);
    let ix = pane.page.model.anchor(end);
    (ix, fraction(&block_rows(pane, state, ix), row))
}
/// Known height of a block, also above the visible part.
fn item_height(scroll: &ListState, ix: usize) -> Option<Pixels> {
    let height = || scroll.bounds_for_item(ix).map(|b| b.size.height);
    let top = scroll.logical_scroll_top();
    if ix >= top.item_ix {
        return height();
    }
    // GPUI reports heights only from the current top downwards.
    scroll.scroll_to(ListOffset {
        item_ix: ix,
        offset_in_item: px(0.),
    });
    let height = height();
    scroll.scroll_to(top);
    height
}
/// Whether the other pane moves at most slightly faster than the scrolled one near a row.
fn is_even(pane: &Pane, state: &InputState, line: Pixels, row: f32, preview_leads: bool) -> bool {
    let (ix, _) = place(pane, state, row);
    let rows = block_rows(pane, state, ix);
    let source = line * (rows.end - rows.start);
    let Some(shown) = item_height(&pane.scroll, ix) else {
        return false;
    };
    if preview_leads {
        source <= shown * FASTER
    } else {
        shown <= source * FASTER
    }
}
/// Round to a physical pixel to keep the text sharp.
fn snap(distance: Pixels, scale: f32) -> Pixels {
    px((f32::from(distance) * scale).round() / scale)
}
/// Returns false while the height of the block is unknown.
fn scroll_preview(scroll: &ListState, (ix, part): (usize, f32), scale: f32) -> bool {
    let height = item_height(scroll, ix);
    scroll.scroll_to(ListOffset {
        item_ix: ix,
        offset_in_item: snap(height.unwrap_or_default() * part, scale),
    });
    height.is_some() || part == 0.
}

impl Desk {
    fn follows(&self) -> bool {
        let doc = self.tabs.current();
        self.prefs.sync
            && self.effective_layout() == Layout::Split
            && doc.view.rendered == Some(doc.stamp)
            && !doc.view.page.model.blocks.is_empty()
    }
    /// Move the preview after the editor unless the preview was scrolled last.
    pub(super) fn sync(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.active != id || !self.follows() {
            return;
        }
        let pane = &self.tabs.current().view;
        if pane.preview_drives {
            return;
        }
        let state = pane.input.read(cx);
        let Some(target) = editor_row(state) else {
            return;
        };
        if pane.placed == Some(place(pane, state, target)) {
            return;
        }
        let row = preview_row(pane, state).unwrap_or(target);
        self.follow(false, row, w, cx);
    }
    pub(super) fn preview_scrolled(
        &mut self,
        owner: &Entity<InputState>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.checkpoint_soon(cx);
        if &self.tabs.current().view.input != owner || !self.follows() {
            return;
        }
        let Some(row) = editor_row(owner.read(cx)) else {
            return;
        };
        let pane = &mut self.tabs.get_mut(self.tabs.active).unwrap().view;
        pane.preview_drives = true;
        pane.placed = None;
        self.follow(true, row, w, cx);
    }
    fn follow(&mut self, preview_leads: bool, row: f32, w: &mut Window, cx: &mut Context<Self>) {
        let pane = &mut self.tabs.get_mut(self.tabs.active).unwrap().view;
        // The next scheduled step reads the new target by itself.
        if pane
            .follow
            .as_ref()
            .is_some_and(|f| f.preview_leads == preview_leads)
        {
            return;
        }
        pane.follow = Some(Follow {
            preview_leads,
            row,
            target: row,
            speed: 0.,
            at: Instant::now() - Duration::from_millis(16),
            unmeasured: 0,
            _timeout: None,
        });
        self.follow_step(false, w, cx);
    }
    fn follow_step(&mut self, finish: bool, w: &mut Window, cx: &mut Context<Self>) {
        let follows = self.follows();
        // Whole points would make the slow end of the movement visibly stepped.
        let scale = w.scale_factor();
        let page = self.writing.editor_bounds.map(|b| b.size.height);
        let pane = &mut self.tabs.get_mut(self.tabs.active).unwrap().view;
        let Some(mut follow) = pane.follow.take() else {
            return;
        };
        if !follows || follow.preview_leads != pane.preview_drives {
            return;
        }
        let input = pane.input.clone();
        let state = input.read(cx);
        let Some(height) = state.line_height().filter(|height| *height > px(0.)) else {
            return;
        };
        let target = if follow.preview_leads {
            preview_row(pane, state)
        } else {
            editor_row(state)
        };
        let Some(target) = target else {
            return;
        };
        let page = page.map_or(30., |page| page / height).max(1.);
        let moved = target - follow.target;
        if moved.abs() <= page / 2.
            && [follow.target, target]
                .into_iter()
                .all(|row| is_even(pane, state, height, row, follow.preview_leads))
        {
            // Matching text moves together. Only a remaining difference is smoothed.
            follow.row += moved;
        }
        follow.target = target;
        let now = Instant::now();
        let (row, speed) = if finish {
            (target, 0.)
        } else {
            ease(
                (follow.row, follow.speed),
                target,
                (now - follow.at).as_secs_f32(),
                page,
                0.5 / f32::from(height),
            )
        };
        let mut done = row == target && speed == 0.;
        follow.row = row;
        follow.speed = speed;
        follow.at = now;
        if follow.preview_leads {
            input.update(cx, |state, cx| {
                let x = state.scroll_offset().x;
                state.set_scroll_offset(point(x, -snap(height * row, scale)), cx);
            });
        } else {
            let at = place(pane, state, row);
            if scroll_preview(&pane.scroll, at, scale) {
                follow.unmeasured = 0;
            } else if follow.unmeasured < MEASURE_FRAMES {
                follow.unmeasured += 1;
                done = false;
            }
            if done {
                pane.placed = Some(at);
            }
        }
        cx.notify();
        if done {
            return;
        }
        let id = self.tabs.active;
        let desk = cx.weak_entity();
        w.on_next_frame(move |w, cx| {
            _ = desk.update(cx, |d, cx| d.follow_scheduled(id, now, false, w, cx));
        });
        follow._timeout = Some(cx.spawn_in(w, async move |desk, cx| {
            cx.background_executor().timer(FRAME_TIMEOUT).await;
            _ = desk.update_in(cx, |d, w, cx| d.follow_scheduled(id, now, true, w, cx));
        }));
        self.tabs.get_mut(id).unwrap().view.follow = Some(follow);
    }
    /// Ignore a frame or a timeout that belongs to an earlier step.
    fn follow_scheduled(
        &mut self,
        id: Id,
        at: Instant,
        finish: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.tabs.active == id;
        let Some(doc) = self.tabs.get_mut(id) else {
            return;
        };
        if doc.view.follow.as_ref().is_none_or(|f| f.at != at) {
            return;
        }
        if active {
            self.follow_step(finish, w, cx);
        } else {
            // Another tab was opened meanwhile. Returning to this one starts again.
            doc.view.follow = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ease, fraction};

    #[test]
    fn following_pane_starts_and_stops_gradually() {
        for target in [0_f32, 40.] {
            let mut at = (20., 0.);
            let mut steps = vec![];
            while at != (target, 0.) {
                let next = ease(at, target, 1. / 60., 30., 0.02);
                // Always towards the target and never past it.
                assert!((target - next.0) * (target - at.0) >= 0.);
                assert!((target - next.0).abs() <= (target - at.0).abs());
                steps.push((next.0 - at.0).abs());
                at = next;
                assert!(steps.len() < 60);
            }
            let longest = steps.iter().copied().fold(0., f32::max);
            assert!(longest < 2., "{steps:?}");
            assert!(steps[0] < longest / 2., "{steps:?}");
            assert!(steps[steps.len() - 1] < 0.1, "{steps:?}");
        }
    }
    #[test]
    fn steady_scrolling_is_followed_at_the_same_speed() {
        // Wheel events every third frame, the pane moves in every frame.
        let (mut at, mut target, mut steps) = ((0., 0.), 0., vec![]);
        for frame in 0..180 {
            if frame % 3 == 0 {
                target += 1.5;
            }
            let next = ease(at, target, 1. / 60., 30., 0.02);
            if frame > 90 {
                steps.push(next.0 - at.0);
            }
            at = next;
        }
        assert!(
            steps.iter().all(|step| (0.35..0.65).contains(step)),
            "{steps:?}"
        );
    }
    #[test]
    fn distant_target_starts_one_page_away() {
        assert_eq!(ease((0., 0.), 5000., 0., 30., 0.02).0, 4970.);
        assert_eq!(ease((5000., 0.), 0., 0., 30., 0.02).0, 30.);
        assert_eq!(ease((12., 0.), 12., 0., 30., 0.02), (12., 0.));
    }
    #[test]
    fn adjacent_blocks_meet_at_the_same_position() {
        assert_eq!(fraction(&(4. ..10.), 10.), 1.);
        assert_eq!(fraction(&(10. ..12.), 10.), 0.);
        assert_eq!(fraction(&(4. ..10.), 7.), 0.5);
        assert_eq!(fraction(&(4. ..4.), 4.), 0.);
    }
}
