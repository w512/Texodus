use super::*;
use gpui_component::input::{Input, InputEvent};
use texodus_core::search::{self, Match, Options};

#[derive(Clone, Copy)]
enum Pending {
    Next(bool),
    Replace,
    All,
}
pub(super) struct Search {
    pub input: Entity<InputState>,
    pub(super) replacement: Entity<InputState>,
    pub(super) matches: Vec<Match>,
    preview_blocks: Vec<usize>,
    pub(super) matcher: Option<std::rc::Rc<search::Matcher>>,
    /// Scroll the current match into view when the preview paints it.
    pub(super) reveal: std::rc::Rc<std::cell::Cell<bool>>,
    pub preview: bool,
    pub selected: Option<usize>,
    pub(super) options: Options,
    show_replace: bool,
    generation: u64,
    result_stamp: Option<Stamp>,
    searching: bool,
    replacing: bool,
    limited: bool,
    pub(super) error: Option<String>,
    pending: Option<Pending>,
    resume: Option<usize>,
    /// The query changed, so show its first match when the results arrive.
    follow: bool,
    /// Where following started (a byte, or a block in the preview) and the place it
    /// moved to. While the user stays there, a longer or corrected query starts over
    /// from the same origin.
    origin: Option<(usize, std::ops::Range<usize>)>,
    task: Option<Task<()>>,
    _changes: Vec<Subscription>,
}
impl Search {
    pub(super) fn active_block(&self) -> Option<usize> {
        self.selected
            .and_then(|i| self.preview_blocks.get(i).copied())
    }
    /// The number of the current match inside its preview block.
    pub(super) fn active_mark(&self) -> Option<usize> {
        let ix = self.selected?;
        let block = self.preview_blocks.get(ix)?;
        Some(ix - self.preview_blocks.partition_point(|b| b < block))
    }
}
impl Desk {
    pub(super) fn find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = &self.writing.search {
            s.input.focus_handle(cx).focus(w, cx);
            return;
        }
        let initial = self.tabs.current().view.input.read(cx).selected_value();
        let initial = if initial.len() <= 1024 && !initial.contains('\n') {
            initial.to_string()
        } else {
            String::new()
        };
        let has_query = !initial.is_empty();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Find…")
                .validate(|s, _| s.chars().count() <= 1024)
                .default_value(initial)
        });
        let replacement = cx.new(|cx| InputState::new(w, cx).placeholder("Replace with…"));
        let changes = [&input, &replacement]
            .into_iter()
            .map(|field| {
                cx.subscribe_in(field, w, |d, field, event: &InputEvent, w, cx| {
                    if matches!(event, InputEvent::Change) {
                        if let Some(s) = &mut d.writing.search {
                            s.resume = None;
                            s.follow |= *field == s.input;
                        }
                        d.search_matches(w, cx);
                    }
                })
            })
            .collect();
        self.writing.search = Some(Search {
            input: input.clone(),
            replacement,
            matches: vec![],
            preview_blocks: vec![],
            matcher: None,
            reveal: Default::default(),
            preview: self.effective_layout() == Layout::Preview,
            selected: None,
            options: Options::default(),
            show_replace: false,
            generation: 0,
            result_stamp: None,
            searching: false,
            replacing: false,
            limited: false,
            error: None,
            pending: None,
            resume: None,
            follow: has_query,
            origin: None,
            task: None,
            _changes: changes,
        });
        input.focus_handle(cx).focus(w, cx);
        self.search_matches(w, cx);
        cx.notify();
    }
    pub(super) fn replace_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.effective_layout() == Layout::Preview {
            let previous = self.prefs;
            self.prefs.layout = Layout::Split;
            self.changed(previous, w, cx);
        }
        self.find(w, cx);
        if let Some(s) = &mut self.writing.search {
            s.show_replace = true;
            s.preview = false;
        }
        self.search_matches(w, cx);
        cx.notify();
    }
    pub(super) fn search_matches(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.writing.search else {
            return;
        };
        s.generation += 1;
        s.searching = true;
        s.pending = None;
        s.selected = None;
        s.matches.clear();
        s.matcher = None;
        s.result_stamp = None;
        s.error = None;
        s.replacing = false;
        let generation = s.generation;
        let (query, replacement, options, preview) = (
            s.input.read(cx).value().to_string(),
            s.replacement.read(cx).value().to_string(),
            s.options,
            s.preview,
        );
        let matcher_query = preview.then(|| query.clone());
        let doc = self.tabs.current();
        let stamp = doc.stamp;
        let text = doc.view.input.read(cx).text().clone();
        let preview_ready = doc.view.rendered == Some(stamp);
        let page = (preview && preview_ready).then(|| doc.view.page.clone());
        s.task = Some(cx.spawn_in(w, async move |this, cx| {
            let (result, mapping) = cx
                .background_executor()
                .spawn(async move {
                    let (source, offsets) = if preview {
                        let mut source = String::new();
                        let mut offsets = vec![];
                        let fallback;
                        let model = if let Some(page) = &page {
                            &page.model
                        } else {
                            fallback = texodus_core::preview::Preview::live(
                                &text.to_string(),
                                &Default::default(),
                            );
                            &fallback
                        };
                        for block in &model.blocks {
                            offsets.push(source.len());
                            source.push_str(&block.text);
                            source.push('\n');
                        }
                        (source, offsets)
                    } else {
                        (text.to_string(), vec![])
                    };
                    let result = search::find(&source, &query, options, &replacement);
                    let mapping = result
                        .as_ref()
                        .map(|r| {
                            r.matches
                                .iter()
                                .map(|m| {
                                    offsets
                                        .partition_point(|&p| p <= m.range.start)
                                        .saturating_sub(1)
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    (result, mapping)
                })
                .await;
            _ = this.update_in(cx, |d, w, cx| {
                if d.tabs.current().stamp != stamp {
                    return;
                }
                let Some(s) = &mut d.writing.search else {
                    return;
                };
                if s.generation != generation {
                    return;
                }
                s.searching = false;
                s.result_stamp = Some(stamp);
                match result {
                    Ok(found) => {
                        s.matches = found.matches;
                        s.limited = found.limited;
                        s.preview_blocks = mapping;
                        s.matcher = matcher_query
                            .and_then(|q| search::Matcher::new(&q, options))
                            .map(Into::into);
                    }
                    Err(error) => s.error = Some(error),
                }
                if let Some(byte) = s.resume.take()
                    && !s.preview
                    && !s.matches.is_empty()
                {
                    let ix = s
                        .matches
                        .iter()
                        .position(|m| m.range.start >= byte)
                        .unwrap_or(0);
                    s.selected = Some(ix);
                    let range = s.matches[ix].range.clone();
                    let focus = s.replacement.focus_handle(cx);
                    d.select_match(range, w, cx);
                    focus.focus(w, cx);
                }
                d.follow_query(w, cx);
                let pending = d.writing.search.as_mut().and_then(|s| s.pending.take());
                match pending {
                    Some(Pending::Next(back)) => d.find_next(back, w, cx),
                    Some(Pending::Replace) => d.replace_current(w, cx),
                    Some(Pending::All) => d.replace_everything(w, cx),
                    None => {}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub(super) fn close_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.writing.search = None;
        self.document_focus(cx).focus(w, cx);
        cx.notify();
    }
    pub(super) fn find_next(&mut self, back: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.writing.search else {
            return;
        };
        if s.searching {
            s.pending = Some(Pending::Next(back));
            return;
        }
        if s.matches.is_empty() {
            return;
        }
        let count = s.matches.len();
        let ix = match s.selected {
            Some(i) => {
                if back {
                    (i + count - 1) % count
                } else {
                    (i + 1) % count
                }
            }
            // Start from what the user is looking at.
            None if s.preview => {
                let top = self.tabs.current().view.scroll.logical_scroll_top().item_ix;
                let ix = s.preview_blocks.partition_point(|&block| block < top);
                if back {
                    (ix + count - 1) % count
                } else {
                    ix % count
                }
            }
            None => {
                let selection = self.tabs.current().view.input.read(cx).selected_range();
                search::beside(&s.matches, &selection, back).unwrap_or(0)
            }
        };
        s.origin = s.preview.then(|| {
            (
                s.preview_blocks[ix],
                s.preview_blocks[ix]..s.preview_blocks[ix],
            )
        });
        self.show_found(ix, w, cx);
    }
    /// Show the first match of a query that is being typed.
    fn follow_query(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let doc = self.tabs.current();
        let Some(s) = &mut self.writing.search else {
            return;
        };
        // Never take the focus from someone who has returned to the document.
        if !std::mem::take(&mut s.follow) || !s.input.focus_handle(cx).is_focused(w) {
            return;
        }
        match s.pending {
            None => {}
            // Enter pressed before the results arrived asks for this first match.
            Some(Pending::Next(false)) => s.pending = None,
            Some(_) => return,
        }
        if s.preview {
            let scroll = &doc.view.scroll;
            let origin = match &s.origin {
                Some((origin, last))
                    if scroll
                        .bounds_for_item(last.start)
                        .is_some_and(|b| b.intersects(&scroll.viewport_bounds())) =>
                {
                    *origin
                }
                _ => scroll.logical_scroll_top().item_ix,
            };
            if s.matches.is_empty() {
                return;
            }
            let ix = s.preview_blocks.partition_point(|&b| b < origin) % s.matches.len();
            s.origin = Some((origin, s.preview_blocks[ix]..s.preview_blocks[ix]));
            self.show_found(ix, w, cx);
            return;
        }
        let input = doc.view.input.clone();
        let selection = input.read(cx).selected_range();
        let moved = s.origin.as_ref().filter(|(_, last)| *last == selection);
        let origin = moved.map_or(selection.start, |(origin, _)| *origin);
        if let Some(ix) = search::at_or_after(&s.matches, origin) {
            s.origin = Some((origin, s.matches[ix].range.clone()));
            self.show_found(ix, w, cx);
        } else if moved.is_some() {
            // Do not leave a match of the previous query selected.
            s.origin = Some((origin, origin..origin));
            let field = s.input.focus_handle(cx);
            input.update(cx, |state, cx| state.set_selection(origin..origin, w, cx));
            field.focus(w, cx);
        }
    }
    fn show_found(&mut self, ix: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.writing.search else {
            return;
        };
        s.selected = Some(ix);
        if s.preview {
            // Painting the match then corrects the position inside a tall block.
            s.reveal.set(true);
            let block = s.preview_blocks[ix];
            let scroll = &self.tabs.current().view.scroll;
            let visible = scroll
                .bounds_for_item(block)
                .is_some_and(|b| b.intersects(&scroll.viewport_bounds()));
            if !visible {
                scroll.scroll_to(ListOffset {
                    item_ix: block,
                    offset_in_item: px(0.),
                });
            }
        } else {
            let range = s.matches[ix].range.clone();
            let field = s.input.focus_handle(cx);
            self.select_match(range, w, cx);
            field.focus(w, cx);
            self.sync(self.tabs.active, w, cx);
        }
        cx.notify();
    }
    /// Select text in the editor and show it. By itself the field follows a distant
    /// selection by only one line.
    pub(super) fn select_match(
        &mut self,
        range: std::ops::Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_component::RopeExt as _;
        let input = self.tabs.current().view.input.clone();
        input.update(cx, |s, cx| {
            let hidden = s.range_to_bounds(&range).is_none();
            let row = s.text().offset_to_position(range.start).line as usize;
            s.set_selection(range, w, cx);
            if hidden {
                // Keep a few lines above for context.
                let top = s.text().line_start_offset(row.saturating_sub(4));
                s.reveal_byte_at_top(top, cx);
            }
        });
    }
    pub(super) fn replace_current(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.writing.search else {
            return;
        };
        if s.preview {
            return;
        }
        if s.searching {
            s.pending = Some(Pending::Replace);
            return;
        }
        if s.replacing || s.result_stamp != Some(self.tabs.current().stamp) {
            return;
        }
        let ix = s.selected.or_else(|| {
            let selection = self.tabs.current().view.input.read(cx).selected_range();
            search::at_or_after(&s.matches, selection.start)
        });
        let Some(found) = ix.and_then(|ix| s.matches.get(ix)).cloned() else {
            return;
        };
        let focus = s.replacement.focus_handle(cx);
        let end = found.range.start + found.replacement.len();
        s.resume = Some(end);
        self.apply_edit(
            texodus_core::markdown::Edit {
                range: found.range,
                text: found.replacement,
                selection: end..end,
            },
            w,
            cx,
        );
        focus.focus(w, cx);
        cx.notify();
    }
    pub(super) fn replace_everything(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.writing.search else {
            return;
        };
        if s.preview {
            return;
        }
        if s.searching {
            s.pending = Some(Pending::All);
            return;
        }
        if s.replacing || s.error.is_some() {
            return;
        }
        s.replacing = true;
        s.generation += 1;
        let generation = s.generation;
        let options = s.options;
        let query = s.input.read(cx).value().to_string();
        let replacement = s.replacement.read(cx).value().to_string();
        let doc = self.tabs.current();
        let stamp = doc.stamp;
        let text = doc.view.input.read(cx).text().clone();
        s.task = Some(cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let source = text.to_string();
                    let len = source.len();
                    (
                        search::replace_all(&source, &query, options, &replacement),
                        len,
                    )
                })
                .await;
            _ = this.update_in(cx, |d, w, cx| {
                let Some(s) = &mut d.writing.search else {
                    return;
                };
                if s.generation != generation {
                    return;
                }
                s.replacing = false;
                if !d.tabs.valid(stamp) || d.tabs.active != stamp.id {
                    s.error = Some("The document changed. Run Replace All again.".into());
                    cx.notify();
                    return;
                }
                let focus = s.replacement.focus_handle(cx);
                match result {
                    (Ok((text, count)), len) if count > 0 => {
                        let caret = d
                            .tabs
                            .current()
                            .view
                            .input
                            .read(cx)
                            .selected_range()
                            .start
                            .min(text.len());
                        let caret = text.floor_char_boundary(caret);
                        d.apply_edit(
                            texodus_core::markdown::Edit {
                                range: 0..len,
                                text,
                                selection: caret..caret,
                            },
                            w,
                            cx,
                        );
                        focus.focus(w, cx);
                    }
                    (Err(error), _) => {
                        if let Some(s) = &mut d.writing.search {
                            s.error = Some(error)
                        }
                    }
                    _ => {}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub(super) fn search_flag(
        &self,
        label: &'static str,
        selected: bool,
        action: fn(&mut Self, &mut Window, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .rounded_md()
            .when(selected, |b| {
                b.bg(cx.theme().muted).font_weight(FontWeight::BOLD)
            })
            .child(self.writing_button(label, label, action, cx))
            .into_any_element()
    }
    pub(super) fn search_bar(&self, preview: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let s = self
            .writing
            .search
            .as_ref()
            .filter(|s| s.preview == preview)?;
        let t = cx.theme();
        Some(
            v_flex()
                .absolute()
                .top(px(8.))
                .right(px(12.))
                .w(px(440.))
                .max_w(relative(0.96))
                .gap_1()
                .p_2()
                .bg(t.background)
                .text_color(t.foreground)
                .border_1()
                .border_color(t.border)
                .rounded_lg()
                .shadow_md()
                .occlude()
                .capture_action(
                    cx.listener(|d, action: &gpui_component::input::Enter, w, cx| {
                        let Some(s) = &d.writing.search else { return };
                        let replacement = s.replacement.focus_handle(cx).is_focused(w);
                        let input = if replacement {
                            s.replacement.clone()
                        } else {
                            s.input.clone()
                        };
                        if input.update(cx, |s, cx| s.marked_text_range(w, cx).is_some()) {
                            return;
                        }
                        cx.stop_propagation();
                        if replacement {
                            d.replace_current(w, cx)
                        } else {
                            d.find_next(action.shift, w, cx)
                        }
                    }),
                )
                .child(
                    h_flex()
                        .w_full()
                        .gap_1()
                        .child(Input::new(&s.input).appearance(false).flex_1().min_w_0())
                        .child(div().text_xs().text_color(t.muted_foreground).child(
                            if s.searching {
                                "…".into()
                            } else {
                                format!(
                                    "{}/{}{}",
                                    s.selected.map(|i| i + 1).unwrap_or(0),
                                    s.matches.len(),
                                    if s.limited { "+" } else { "" }
                                )
                            },
                        ))
                        .child(self.writing_button(
                            "Previous match",
                            "↑",
                            |d, w, cx| d.find_next(true, w, cx),
                            cx,
                        ))
                        .child(self.writing_button(
                            "Next match",
                            "↓",
                            |d, w, cx| d.find_next(false, w, cx),
                            cx,
                        ))
                        .child(self.writing_button(
                            "Close search",
                            "×",
                            |d, w, cx| d.close_search(w, cx),
                            cx,
                        )),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(self.search_flag(
                            "Aa",
                            s.options.case_sensitive,
                            |d, w, cx| {
                                if let Some(s) = &mut d.writing.search {
                                    s.options.case_sensitive = !s.options.case_sensitive;
                                    s.follow = true;
                                }
                                d.search_matches(w, cx)
                            },
                            cx,
                        ))
                        .child(self.search_flag(
                            "Word",
                            s.options.whole_word,
                            |d, w, cx| {
                                if let Some(s) = &mut d.writing.search {
                                    s.options.whole_word = !s.options.whole_word;
                                    s.follow = true;
                                }
                                d.search_matches(w, cx)
                            },
                            cx,
                        ))
                        .child(self.search_flag(
                            ".*",
                            s.options.regex,
                            |d, w, cx| {
                                if let Some(s) = &mut d.writing.search {
                                    s.options.regex = !s.options.regex;
                                    s.follow = true;
                                }
                                d.search_matches(w, cx)
                            },
                            cx,
                        ))
                        .child(div().flex_1())
                        .when(preview, |b| {
                            b.child(
                                div()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child("Preview"),
                            )
                        })
                        .when(!preview, |b| {
                            b.child(self.writing_button(
                                "Toggle replace",
                                "⇄",
                                |d, _, cx| {
                                    if let Some(s) = &mut d.writing.search {
                                        s.show_replace = !s.show_replace;
                                    }
                                    cx.notify()
                                },
                                cx,
                            ))
                        }),
                )
                .when(s.show_replace && !preview, |b| {
                    b.child(
                        h_flex()
                            .gap_2()
                            .child(
                                Input::new(&s.replacement)
                                    .appearance(false)
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(self.writing_button(
                                "Replace match",
                                "One",
                                |d, w, cx| d.replace_current(w, cx),
                                cx,
                            ))
                            .child(self.writing_button(
                                "Replace all",
                                "All",
                                |d, w, cx| d.replace_everything(w, cx),
                                cx,
                            )),
                    )
                })
                .when_some(s.error.clone(), |b, error| {
                    b.child(
                        div()
                            .max_h(px(100.))
                            .overflow_hidden()
                            .text_xs()
                            .text_color(rgb(0xd38a29))
                            .child(error.chars().take(240).collect::<String>()),
                    )
                })
                .into_any_element(),
        )
    }
}
