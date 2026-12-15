use super::{Align2, CornerRadius, DocView, Range, Rect, Stroke, Tokens, icons, theme, vec2, widgets};

/// The find bar (⌘F): query, matches across the document, current match.
#[derive(Default)]
pub struct Find {
    pub query: String,
    /// Set when the Replace row is first opened. An empty string deletes a match.
    pub replacement: Option<String>,
    /// Collapse the row without losing a replacement the user has typed.
    pub replacement_collapsed: bool,
    /// Stay on this edge until the bar would hide a match there.
    pub bar_at_bottom: bool,
    /// Pending request from the bar. True replaces all matches, false replaces the current one.
    pub replace_all: Option<bool>,
    /// (page, glyph range) in document order.
    pub matches: Vec<(usize, Range<usize>)>,
    pub current: Option<usize>,
    /// The page a search started from while its match is picked automatically: a text layer
    /// that arrives out of order can still supply an earlier match, and the automatic choice
    /// follows this page. Cleared when the user picks a match or moves the view themselves.
    pub auto_from: Option<usize>,
    /// The page the automatic choice last put the view on (the search's starting page until it
    /// chose anything). Compared with the viewed page, it tells an automatic scroll from one
    /// the reader made themselves; `None` with `auto_from` once the choice is the user's.
    pub auto_page: Option<usize>,
    /// The reader ended automatic following (by navigating, scrolling, or picking a match).
    /// This is distinct from a search that never followed: a late match must be listed without
    /// being revealed by scrolling, even when the reader moved before the first match arrived.
    pub follow_ended: bool,
    pub focus: bool,
    pub case_query: String,
    /// Find options (Acrobat's: case-sensitive, whole words only).
    pub case_sensitive: bool,
    pub whole_words: bool,
    /// Shown in the Search panel (Advanced Search) instead of the find bar.
    pub in_panel: bool,
}

/// What a text layer arriving after a search began may do with the automatic choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Follow {
    /// The reader has not moved the view since the automatic choice: it may follow `from`.
    Active(usize),
    /// The reader navigated, scrolled or picked a match, so no automatic choice may reveal.
    Ended,
    /// No automatic choice is being followed (the search has not started, or the reader chose).
    Never,
}

impl Find {
    /// The first match at or after `page`, or the first match when none follows (the search
    /// wraps round the document).
    pub(super) fn first_at_or_after(&self, page: usize) -> Option<usize> {
        self.matches.iter().position(|(p, _)| *p >= page).or_else(|| (!self.matches.is_empty()).then_some(0))
    }

    /// How a text layer arriving now relates to the automatic choice. Once the reader has moved
    /// the view (page box, Pages panel, outline, view history or any scrolling), automatic
    /// following ends: a later layer must not pull them back to an anchor-derived match.
    /// `Ended` is deliberately distinct from `Never`, so a first match arriving after that move
    /// is not revealed by a flash meant only for a search that is still following.
    pub(super) fn follow_page(&mut self, viewed: usize) -> Follow {
        if self.follow_ended {
            return Follow::Ended;
        }
        match (self.auto_from, self.auto_page) {
            (Some(from), Some(page)) if page == viewed => Follow::Active(from),
            (Some(_), _) | (_, Some(_)) => {
                self.stop_following();
                Follow::Ended
            }
            (None, None) => Follow::Never,
        }
    }

    /// Ends automatic following: the selected match is now the user's choice to keep.
    fn stop_following(&mut self) {
        self.auto_from = None;
        self.auto_page = None;
        self.follow_ended = true;
    }
}

impl DocView {
    /// Open the find bar (or focus it if already open).
    pub fn open_find(&mut self) {
        let f = self.find.get_or_insert_with(Find::default);
        f.focus = true;
    }

    /// Re-run the search on all pages whose text is known (after the query changed).
    pub fn rerun_find(&mut self) {
        let Some(f) = self.find.as_mut() else { return };
        f.case_query = f.query.clone();
        f.matches.clear();
        f.current = None;
        // Refining the query keeps the page the reader started searching from, even when an
        // automatic choice has already scrolled them to a match. Only a view the reader moved
        // themselves re-anchors the search on the page now shown.
        let from = match (f.auto_from, f.auto_page) {
            (Some(from), Some(page)) if !f.follow_ended && page == self.current => from,
            _ => self.current,
        };
        f.auto_from = Some(from);
        f.auto_page = Some(self.current);
        f.follow_ended = false;
        if f.case_query.trim().is_empty() {
            return;
        }
        let mut pages: Vec<usize> = self.texts.keys().copied().collect();
        pages.sort();
        for &p in &pages {
            if let Some(text) = self.texts.get(&p) {
                f.matches.extend(text.find_opts(&f.case_query, f.case_sensitive, f.whole_words).into_iter().map(|r| (p, r)));
            }
        }
        f.matches.sort_by_key(|(p, r)| (*p, r.start));
        // First match at or after the page the search started from.
        if let Some(i) = f.first_at_or_after(from)
            && let Some(&(p, _)) = f.matches.get(i)
        {
            f.current = Some(i);
            f.auto_page = Some(p);
            self.flash_match(p);
        }
    }

    pub(super) fn refresh_find_page(&mut self, page: usize) {
        let (Some(f), Some(text)) = (self.find.as_mut(), self.texts.get(&page)) else { return };
        if f.case_query.trim().is_empty() {
            return;
        }
        let previous = f.current.and_then(|c| f.matches.get(c).cloned());
        // An automatic choice follows the page it was anchored on, so a page whose text
        // arrives late can still supply an earlier match. Once the reader has moved the view,
        // this arrival must not pull them back; the choice then becomes theirs to keep.
        let follow = f.follow_page(self.current);
        f.matches.retain(|(p, _)| *p != page);
        f.matches.extend(text.find_opts(&f.case_query, f.case_sensitive, f.whole_words).into_iter().map(|r| (page, r)));
        f.matches.sort_by_key(|(p, r)| (*p, r.start));
        if let Follow::Active(from) = follow {
            f.current = f.first_at_or_after(from);
            let selected = f.current.and_then(|i| f.matches.get(i).cloned());
            // Follow a changed automatic choice; the view is still where the last one left it.
            if selected != previous
                && let Some((p, _)) = selected
            {
                f.auto_page = Some(p);
                self.flash_match(p);
            }
            return;
        }
        // A match the user picked keeps its identity, exactly as before automatic following.
        // When it is gone (or none was picked), the first match at or after the viewed page is
        // selected for the panel, but the view stays put: `Ended` and `Never` have no automatic
        // choice to reveal, and a reader who moved before the first layer arrived must not be
        // pulled back by that late match.
        let preserved = previous.as_ref().and_then(|k| f.matches.iter().position(|m| m == k));
        f.current = preserved.or_else(|| f.first_at_or_after(self.current));
    }

    /// Go to match `i` (the Search panel's results).
    pub fn go_to_match(&mut self, i: usize) {
        let Some(f) = self.find.as_mut() else { return };
        let Some(&(p, _)) = f.matches.get(i) else { return };
        f.current = Some(i);
        f.stop_following();
        self.go_to_page(p);
        self.goto_point = None;
        self.flash_match(p);
    }

    /// Move to the next/previous match.
    pub fn find_step(&mut self, forward: bool) {
        let Some(f) = self.find.as_mut() else { return };
        if f.matches.is_empty() {
            return;
        }
        let n = f.matches.len();
        let c = f.current.unwrap_or(0);
        let next = if forward { (c + 1) % n } else { (c + n - 1) % n };
        f.current = Some(next);
        f.stop_following();
        let p = f.matches[next].0;
        // Only explicit search navigation joins history; background refresh uses flash_match alone.
        self.go_to_page(p);
        self.goto_point = None;
        self.flash_match(p);
    }

    /// The centre of the current match as a fraction of its displayed page `[x, y]` (0..1 from
    /// the top-left corner, after the view rotation, as `goto_point` takes it).
    fn match_centre(&self) -> Option<[f32; 2]> {
        let f = self.find.as_ref()?;
        let (p, r) = f.matches.get(f.current?)?;
        let glyphs = self.texts.get(p)?.glyphs.get(r.clone())?;
        let [x0, y0, x1, y1] = glyphs.iter().map(|g| g.rect).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
        let &(w, h) = self.page_sizes.get(*p).filter(|(w, h)| *w > 0.0 && *h > 0.0)?;
        let (u, v) = ((((x0 + x1) / 2.0) / w).clamp(0.0, 1.0), (((y0 + y1) / 2.0) / h).clamp(0.0, 1.0));
        // Turned clockwise by the view rotation, as `PageInfo::dest_fraction` does.
        Some(match self.rotation % 360 {
            90 => [1.0 - v, u],
            180 => [1.0 - u, 1.0 - v],
            270 => [v, 1.0 - u],
            _ => [u, v],
        })
    }

    fn flash_match(&mut self, page: usize) {
        let frac = self
            .find
            .as_ref()
            .and_then(|f| f.current.and_then(|c| f.matches.get(c)))
            .and_then(|(p, r)| self.texts.get(p).and_then(|t| t.glyphs.get(r.start)).map(|g| g.rect[1]))
            .zip(self.page_sizes.get(page).map(|&(_, h)| h))
            .map(|(y, h)| ((y - 60.0) / h).clamp(0.0, 1.0))
            .unwrap_or(0.0);
        self.goto = Some((page, frac));
        self.find_hold = None;
        // Then put the match's centre at the window's centre, as Acrobat does (#3530) and as a
        // /FitR destination's rectangle is: a page wider or taller than the window no longer
        // leaves it off to one side or near an edge.
        // Finite only: a hostile page's glyphs can span -inf..inf, and NaN survives `clamp`.
        if let Some([fx, fy]) = self.match_centre().filter(|c| c.iter().all(|v| v.is_finite())) {
            self.goto_point = Some((page, Some(fx), Some(fy), vec2(self.viewport_w, self.viewport_h) / 2.0));
            // The point alone, both axes in one frame. A pending zoom anchor would hold the old
            // place for that frame and put `goto` off to the next, where its page-top offset
            // undid the centring; a zoom after the step anchors on the match instead.
            self.goto = None;
            self.zoom_anchor = None;
            self.find_hold = Some((page, fx, fy));
        }
        self.current = page;
        self.reset_coarse_state();
    }

    /// Ends automatic search following after the reader navigated or scrolled the view. A
    /// programmatic search flash never comes through here; it sets `goto` and `current` directly
    /// so that its own scroll cannot be mistaken for the reader's.
    pub(super) fn end_find_following(&mut self) {
        if let Some(f) = self.find.as_mut() {
            f.stop_following();
        }
    }
}

/// The id of a pane's find field: one per view, so two find bars open at once do not share an id
/// (and so the focus).
fn find_input_id(key: u64) -> egui::Id {
    egui::Id::unique(("find-input", key))
}

impl DocView {
    /// The id of this view's find field, for what needs to give it the focus or take it away.
    pub fn find_input_id(&self) -> egui::Id {
        find_input_id(self.pane.key)
    }
}

/// Keep both fields aligned and leave space for the floating tools on the left.
/// In a narrow pane the actions wrap under their field.
fn replacement_row(ui: &mut egui::Ui, find: &mut Find, width: f32, field: f32, complete: bool) {
    let Some(with) = &mut find.replacement else { return };
    ui.horizontal_wrapped(|ui| {
        ui.add_sized(vec2(field, 30.0), widgets::line(with).hint_text(tl!("Replace with"))).accessible_name(tl!("Replace with"));
        let ready = find.query == find.case_query && !find.query.trim().is_empty();
        let all = ready && complete && !find.matches.is_empty();
        let current = ready && find.current.is_some();
        let gap = ui.spacing().item_spacing.x;
        let space = width - field - gap * 2.0 - widgets::pill_button_width(ui, tl!("Replace")) - widgets::pill_button_width(ui, tl!("Replace all"));
        if space > 0.0 {
            ui.add_space(space);
        }
        if ui.add_enabled_ui(current, |ui| widgets::pill_button(ui, tl!("Replace"), true)).inner.clicked() {
            find.replace_all = Some(false);
        }
        if ui.add_enabled_ui(all, |ui| widgets::pill_button(ui, tl!("Replace all"), false)).inner.clicked() {
            find.replace_all = Some(true);
        }
    });
}

/// Floating find bar at the top-right of the document area.
pub(super) fn find_bar(view: &mut DocView, pages: usize, area: Rect, ui: &mut egui::Ui, t: &Tokens, can_modify: bool) {
    let Some(find) = view.find.as_mut() else { return };
    // The Search panel shows this search.
    if find.in_panel {
        return;
    }
    let mut close = false;
    let mut step: Option<bool> = None;
    let searched = view.texts.len() + view.text_failed.len();
    let width = (area.width() - 112.0).clamp(240.0, 448.0);
    let inset = area.shrink(12.0);
    let (pivot, anchor) = if find.bar_at_bottom { (Align2::RIGHT_BOTTOM, inset.right_bottom()) } else { (Align2::RIGHT_TOP, inset.right_top()) };
    let bar = egui::Area::new(egui::Id::unique(("find-bar", view.pane.key))).order(egui::Order::Middle).pivot(pivot).fixed_pos(anchor).show(
        ui.ctx(),
        |ui| {
            egui::Frame::NONE
                .fill(t.card)
                .stroke(Stroke::new(1.0, t.border))
                .corner_radius(CornerRadius::same(10))
                .shadow(ui.style().visuals.popup_shadow)
                .inner_margin(egui::Margin::same(9))
                .show(ui, |ui| {
                    widgets::begin_dialog(ui);
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(4.0, 6.0);
                    // Five 26-point controls and a stable result counter. Long translations
                    // can need more space for the two actions than the navigation row does.
                    let actions = widgets::pill_button_width(ui, tl!("Replace")) + widgets::pill_button_width(ui, tl!("Replace all")) + 8.0;
                    let controls = if can_modify { 154.0 } else { 124.0 };
                    let field = width - actions.max(controls + 62.0);
                    let field = if field >= 112.0 { field } else { width };
                    ui.horizontal_wrapped(|ui| {
                        let edit = widgets::line(&mut find.query).id(find_input_id(view.pane.key)).hint_text(tl!("Find text"));
                        let r = ui.add_sized(vec2(field, 30.0), edit).accessible_name(tl!("Find text"));
                        if find.focus {
                            r.request_focus();
                            find.focus = false;
                        }
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            step = Some(!ui.input(|i| i.modifiers.shift));
                            r.request_focus();
                        }
                        if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            close = true;
                        }
                        let status = if find.query.trim().is_empty() {
                            String::new()
                        } else if find.matches.is_empty() {
                            if searched < pages {
                                crate::i18n::fmt(tl!("Searching… {s}/{p}"), &[("s", &searched.to_string()), ("p", &pages.to_string())])
                            } else {
                                tl!("No matches").to_string()
                            }
                        } else {
                            let more = if searched < pages { "+" } else { "" };
                            crate::i18n::fmt(
                                tl!("{c} of {n}{more}"),
                                &[
                                    ("c", &find.current.map(|c| c + 1).unwrap_or(0).to_string()),
                                    ("n", &find.matches.len().to_string()),
                                    ("more", more),
                                ],
                            )
                        };
                        let counter_width = if field == width { width } else { width - field };
                        let counter = egui::RichText::new(status).font(theme::regular(12.0)).color(t.text_muted);
                        ui.add_sized(vec2(counter_width - controls, 26.0), egui::Label::new(counter).truncate());
                        if can_modify {
                            let shown = find.replacement.is_some() && !find.replacement_collapsed;
                            let shortcut = crate::commands::command_shortcut_label(ui.ctx(), "edit.replace");
                            let label = tl!("Replace…");
                            let tip = format!("{label} ({shortcut})");
                            if icons::labeled_button(ui, "replace", 26.0, shown, label, &tip).clicked() {
                                find.replacement.get_or_insert_default();
                                find.replacement_collapsed = shown;
                            }
                        }
                        let tip = crate::commands::key_tip(ui.ctx(), tl!("Previous ({key})"), crate::commands::FIND_PREV);
                        if icons::button(ui, "chevron-up", 26.0, false, &tip).clicked() {
                            step = Some(false);
                        }
                        let tip = crate::commands::key_tip(ui.ctx(), tl!("Next ({key})"), crate::commands::FIND_NEXT);
                        if icons::button(ui, "chevron-down", 26.0, false, &tip).clicked() {
                            step = Some(true);
                        }
                        let opts = icons::button(ui, "settings-2", 26.0, find.case_sensitive || find.whole_words, tl!("Find options"));
                        egui::Popup::menu(&opts).show(|ui| {
                            let a = ui.add(widgets::checkbox(&mut find.whole_words, tl!("Whole words only"))).changed();
                            let b = ui.add(widgets::checkbox(&mut find.case_sensitive, tl!("Case-sensitive"))).changed();
                            if a || b {
                                // Search again with the new options.
                                find.case_query.clear();
                            }
                        });
                        if icons::button(ui, "x", 26.0, false, tl!("Close (Esc)")).clicked() {
                            close = true;
                        }
                    });
                    if can_modify && !find.replacement_collapsed {
                        replacement_row(ui, find, width, field, searched >= pages);
                    }
                });
        },
    );
    if close {
        view.find = None;
        return;
    }
    if find.query != find.case_query {
        view.rerun_find();
    }
    if let Some(forward) = step {
        view.find_step(forward);
    }
    // A fitted page cannot scroll a match near its edge to the centre. Use the actual
    // bar height (including wrapped translated actions) and move only if the other
    // edge is clear, so a short viewport never makes the bar bounce between edges.
    if let Some(hit) = current_match_rect(view)
        && let Some(find) = view.find.as_mut()
    {
        let rect = bar.response.rect;
        let dy = if find.bar_at_bottom { inset.top() - rect.top() } else { inset.bottom() - rect.bottom() };
        if rect.intersects(hit) && !rect.translate(vec2(0.0, dy)).intersects(hit) {
            find.bar_at_bottom = !find.bar_at_bottom;
            ui.ctx().request_repaint();
        }
    }
}

fn current_match_rect(view: &DocView) -> Option<Rect> {
    let find = view.find.as_ref()?;
    let (page, range) = find.matches.get(find.current?)?;
    let first = view.glyph_screen_rect(*page, range.start)?;
    let last = view.glyph_screen_rect(*page, range.end.checked_sub(1)?)?;
    Some(first.union(last).expand(4.0))
}

/// Plan the edit against the same document and glyphs that produced the highlighted matches.
pub(super) fn take_replacement(view: &mut DocView, doc: &pdfcraft_engine::Document) -> Option<String> {
    use pdfcraft_engine::find_replace::{Replace, Which};
    let f = view.find.as_mut()?;
    let all = f.replace_all.take()?;
    if view.pending_edit.is_some() {
        return Some(tl!("Nothing replaced").to_owned());
    }
    let query = Replace { find: f.query.clone(), with: f.replacement.clone()?, case_sensitive: f.case_sensitive, whole_words: f.whole_words };
    let mut found = std::collections::BTreeMap::<usize, usize>::new();
    let which = if all {
        for (page, _) in &f.matches {
            let n = found.entry(*page).or_default();
            *n = n.saturating_add(1);
        }
        Which::All
    } else {
        let (page, range) = f.matches.get(f.current?)?;
        let glyphs = view.texts.get(page)?.glyphs.get(range.clone())?;
        let centre = |r: [f32; 4]| [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0];
        found.insert(*page, 1);
        Which::At { page: *page, start: centre(glyphs.first()?.rect), end: centre(glyphs.last()?.rect) }
    };
    let pages: Vec<_> = found.keys().copied().collect();
    match doc.plan_replace(&pages, &query, which, Some(&found)) {
        Err(err) => Some(err.to_string()),
        Ok(plan) => {
            let skipped = plan.skipped_total();
            view.pending_edit = plan.edit;
            if plan.replaced == 0 {
                Some(tl!("Nothing replaced").to_owned())
            } else if skipped > 0 {
                Some(crate::i18n::fmt(tl!("; skipped: {n}"), &[("n", &skipped.to_string())]).trim_start_matches("; ").to_owned())
            } else {
                None
            }
        }
    }
}
