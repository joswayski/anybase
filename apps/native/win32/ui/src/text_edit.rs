//! Single- and multi-line text fields: caret, selection, clipboard, undo,
//! word and line navigation, password masking, hint text, and coloured
//! spans for syntax highlighting. Offsets are UTF-8 byte offsets on char
//! boundaries.

use std::rc::Rc;

use crate::a11y::{Node, Role};
use crate::ctx::{CursorIcon, Id, Response, Sense};
use crate::geom::{Color32, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use crate::input::{Event, Key, Modifiers};
use crate::text::Font;
use crate::ui::Ui;

/// Per-field memory kept between frames.
#[derive(Clone, Debug)]
pub struct EditState {
    /// (anchor, caret) byte offsets.
    pub selection: (usize, usize),
    pub scroll: Vec2,
    /// Earlier texts, shared: the state is copied out of the toolkit's
    /// memory on every frame, which must not copy every undo step's text.
    undo: Vec<(Rc<str>, (usize, usize))>,
    redo: Vec<(Rc<str>, (usize, usize))>,
    /// The caret's x while moving up and down, so it doesn't drift.
    goal_x: Option<f32>,
    drag_anchor: Option<usize>,
    blink_from: f64,
    /// Programmatic caret movement (completion, history pick) should scroll
    /// the caret into view on the next pass.
    reveal_caret: bool,
    /// Cached multiline line spans for `(revision, byte_len)`.
    lines_rev: Option<(u64, usize)>,
    lines: Rc<[LineSpan]>,
    /// Cached widest line width for `(font_size_bits, style_bits)` matching `lines_rev`.
    widest: Option<(u32, u8, f32)>,
}

impl Default for EditState {
    fn default() -> Self {
        Self {
            selection: (0, 0),
            scroll: Vec2::ZERO,
            undo: Vec::new(),
            redo: Vec::new(),
            goal_x: None,
            drag_anchor: None,
            blink_from: 0.0,
            reveal_caret: false,
            lines_rev: None,
            lines: Rc::from([]),
            widest: None,
        }
    }
}

impl EditState {
    pub fn load(ui: &Ui, id: Id) -> Option<EditState> {
        ui.ctx.data::<EditState>(id)
    }

    pub fn scroll(ui: &Ui, id: Id) -> Vec2 {
        ui.ctx
            .data_ref::<EditState>(id)
            .map_or(Vec2::ZERO, |s| s.scroll)
    }

    pub fn store(self, ui: &mut Ui, id: Id) {
        *ui.ctx.data_mut(id, EditState::default) = self;
    }

    /// Mutates a field's `EditState` in place without re-boxing it.
    pub fn with_mut<R>(ui: &mut Ui, id: Id, f: impl FnOnce(&mut EditState) -> R) -> R {
        let st = ui.ctx.data_mut(id, EditState::default);
        f(st)
    }

    pub fn set_caret(&mut self, at: usize) {
        self.selection = (at, at);
        self.reveal_caret = true;
    }

    /// Replaces the whole text as one undoable step (a History pick), with
    /// the caret at the end.
    pub fn replace_all(&mut self, text: &mut String, new: String) {
        push_undo(self, text);
        *text = new;
        self.set_caret(text.len());
        self.goal_x = None;
        self.lines_rev = None;
        self.widest = None;
    }

    /// Replaces `range` as one undoable step (e.g. accepting a completion),
    /// with the caret at the end of the inserted text.
    pub fn replace_range(&mut self, text: &mut String, range: std::ops::Range<usize>, with: &str) {
        push_undo(self, text);
        let start = range.start;
        text.replace_range(range, with);
        self.set_caret(start + with.len());
        self.goal_x = None;
        self.lines_rev = None;
        self.widest = None;
    }

    /// Selects everything in a field holding `len` bytes, so typing
    /// replaces it.
    pub fn select_all(&mut self, len: usize) {
        self.selection = (0, len);
    }
}

pub struct TextEdit<'t> {
    text: &'t mut String,
    id: Id,
    font: Font,
    multiline: bool,
    password: bool,
    hint: &'t str,
    hint_italic: bool,
    width: Option<f32>,
    rows: usize,
    margin: Vec2,
    /// Extra room on the left, for a leading glyph.
    pad_left: f32,
    frame: bool,
    background: Option<Color32>,
    text_color: Color32,
    interactive: bool,
    char_limit: usize,
    colors: Option<&'t dyn Fn(&str, Option<u64>) -> std::rc::Rc<[(usize, Color32)]>>,
    name: &'t str,
    read_only: bool,
    /// Soft-wrap lines at the field's width instead of scrolling sideways.
    wrap: bool,
    revision: Option<u64>,
}

pub struct TextEditOutput {
    pub response: Response,
    /// Where the text starts (top-left of the first line, before scrolling).
    pub text_origin: Pos2,
    /// Current (anchor, caret) byte offsets.
    pub selection: (usize, usize),
    /// Current scroll offset.
    pub scroll: Vec2,
    /// Enter pressed in a single-line field (it then loses focus).
    pub submitted: bool,
    /// Escape pressed while focused (it then loses focus).
    pub escaped: bool,
    pub line_height: f32,
    /// Cached line spans when multiline with a revision, avoiding a second layout pass.
    pub lines: Option<Rc<[LineSpan]>>,
}

pub const TEXT_COLOR: Color32 = Color32::from_rgb(0xe8, 0xe8, 0xea);
const HINT_COLOR: Color32 = Color32::from_rgb(0x80, 0x80, 0x87);
const FIELD: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2d);
const BORDER: Color32 = Color32::from_rgb(0x35, 0x35, 0x38);
const ACCENT: Color32 = Color32::from_rgb(0x4c, 0x9a, 0xff);

impl<'t> TextEdit<'t> {
    pub fn singleline(id: Id, text: &'t mut String) -> Self {
        TextEdit {
            text,
            id,
            font: Font::regular(13.0),
            multiline: false,
            password: false,
            hint: "",
            hint_italic: false,
            width: None,
            rows: 1,
            margin: vec2(9.0, 7.0),
            pad_left: 0.0,
            frame: true,
            background: None,
            text_color: TEXT_COLOR,
            interactive: true,
            char_limit: usize::MAX,
            colors: None,
            name: "",
            read_only: false,
            wrap: false,
            revision: None,
        }
    }

    pub fn multiline(id: Id, text: &'t mut String) -> Self {
        TextEdit {
            multiline: true,
            rows: 4,
            ..TextEdit::singleline(id, text)
        }
    }

    pub fn font(mut self, f: Font) -> Self {
        self.font = f;
        self
    }

    pub fn password(mut self, on: bool) -> Self {
        self.password = on;
        self
    }

    pub fn hint(mut self, hint: &'t str) -> Self {
        self.hint = hint;
        self
    }

    pub fn hint_italic(mut self) -> Self {
        self.hint_italic = true;
        self
    }

    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }

    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows;
        self
    }

    pub fn margin(mut self, x: f32, y: f32) -> Self {
        self.margin = vec2(x, y);
        self
    }

    /// Adds `w` to the left margin, leaving room for a leading icon.
    pub fn pad_left(mut self, w: f32) -> Self {
        self.pad_left = w;
        self
    }

    pub fn frameless(mut self) -> Self {
        self.frame = false;
        self
    }

    pub fn background(mut self, c: Color32) -> Self {
        self.background = Some(c);
        self
    }

    pub fn text_color(mut self, c: Color32) -> Self {
        self.text_color = c;
        self
    }

    pub fn interactive(mut self, on: bool) -> Self {
        self.interactive = on;
        self
    }

    /// Selectable and copyable but not editable.
    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// Wraps lines at the field's width, as a label does; for read-only
    /// text sized to fit, so it never scrolls.
    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }

    pub fn char_limit(mut self, n: usize) -> Self {
        self.char_limit = n;
        self
    }

    /// Colour spans: (start byte, colour) pairs in order, for highlighting.
    /// Receives the effective revision (incremented when this frame edited text).
    pub fn colors(
        mut self,
        f: &'t dyn Fn(&str, Option<u64>) -> std::rc::Rc<[(usize, Color32)]>,
    ) -> Self {
        self.colors = Some(f);
        self
    }

    /// Monotonic revision of the text buffer; when unchanged, multiline line
    /// layout and widest-line width are reused across frames and wheel ticks.
    pub fn revision(mut self, rev: u64) -> Self {
        self.revision = Some(rev);
        self
    }

    /// The accessible name (the field's label).
    pub fn name(mut self, name: &'t str) -> Self {
        self.name = name;
        self
    }

    pub fn show(self, ui: &mut Ui) -> TextEditOutput {
        let lh = self.font.line_height();
        let width = self.width.unwrap_or_else(|| ui.available_width());
        let height = if self.multiline {
            ui.available_height()
                .max(lh * self.rows as f32 + self.margin.y * 2.0)
        } else {
            lh + self.margin.y * 2.0
        };
        let rect = ui.allocate(vec2(width, height));
        self.show_in(ui, rect)
    }

    pub fn show_in(mut self, ui: &mut Ui, rect: Rect) -> TextEditOutput {
        let id = self.id;
        let font = self.font;
        let lh = font.line_height();
        let sense = if self.interactive {
            Sense::DRAG
        } else {
            Sense::HOVER
        };
        let mut sense = sense;
        sense.focusable = self.interactive;
        sense.takes_keys = true;
        sense.plain_cursor = true;
        let mut response = ui.interact(rect, id, sense);
        let font_key = (
            font.size.to_bits(),
            font.bold as u8 | (font.italic as u8) << 1,
        );
        let (had_state, mut vs, mut cached_rc, mut cached_widest) =
            if let Some(st) = ui.ctx.data_ref::<EditState>(id) {
                let vs = ViewState::from_edit(st);
                let cache_hit = self.multiline
                    && !self.password
                    && self
                        .revision
                        .is_some_and(|rev| st.lines_rev == Some((rev, self.text.len())));
                let lines = cache_hit.then(|| Rc::clone(&st.lines));
                let widest = cache_hit
                    .then(|| {
                        st.widest
                            .filter(|&(s, b, _)| s == font_key.0 && b == font_key.1)
                            .map(|(_, _, w)| w)
                    })
                    .flatten();
                (true, vs, lines, widest)
            } else {
                (false, ViewState::default(), None, None)
            };
        let initial_view = vs;
        let initial_selection = vs.selection;
        let len = self.text.len();
        vs.selection.0 = clamp_boundary(self.text, vs.selection.0.min(len));
        vs.selection.1 = clamp_boundary(self.text, vs.selection.1.min(len));
        let inner = rect
            .shrink2(self.margin)
            .with_min_x(rect.left() + self.margin.x + self.pad_left);
        fn display(text: &str, password: bool) -> std::borrow::Cow<'_, str> {
            if password {
                std::borrow::Cow::Owned("•".repeat(text.chars().count()))
            } else {
                std::borrow::Cow::Borrowed(text)
            }
        }
        let password = self.password;
        let (wrap, multiline) = (self.wrap, self.multiline);
        let layout = |fonts: &crate::text::Fonts, shown: &str| -> Vec<LineSpan> {
            if !wrap {
                return layout_lines(shown, multiline);
            }
            fonts
                .wrap(shown, font, inner.width())
                .into_iter()
                .map(|l| LineSpan {
                    start: l.range.start,
                    end: l.range.end,
                })
                .collect()
        };
        let editable = self.interactive && !self.read_only && ui.is_enabled();
        let mut submitted = false;
        let mut escaped = false;
        if response.hovered && self.interactive {
            ui.ctx.set_cursor(CursorIcon::Text);
        }
        if let Some(value) = ui.ctx.take_a11y_value(id)
            && editable
        {
            sync_edit(ui, id, &mut vs, |st| {
                if !password {
                    push_undo(st, self.text);
                }
                *self.text = value;
                st.set_caret(self.text.len());
                st.lines_rev = None;
                st.widest = None;
            });
            cached_rc = None;
            cached_widest = None;
            response.changed = true;
        }
        // Pointer: place caret, extend with Shift, select words on double click.
        let origin = pos2(inner.left() - vs.scroll.x, inner.top() - vs.scroll.y);
        let mut cached_lines: Option<Vec<LineSpan>> = None;
        let has_pointer_edit = (response.pressed || response.dragged) && self.interactive;
        let mut focused = ui.ctx.has_focus(id);
        let has_pending_keys = self.interactive && !ui.ctx.events_empty();
        if has_pointer_edit || (focused && has_pending_keys) {
            let mut owned_lines: Option<Vec<LineSpan>> = None;
            {
                let shown = display(self.text, password);
                let lines_slice: &[LineSpan] = if let Some(rc) = &cached_rc {
                    rc
                } else {
                    owned_lines.insert(layout(&ui.ctx.fonts, &shown))
                };
                if has_pointer_edit && let Some(p) = ui.ctx.pointer() {
                    let at = map_offset(
                        &shown,
                        self.text,
                        hit(&ui.ctx.fonts, &shown, lines_slice, font, origin, p),
                    );
                    if response.pressed {
                        ui.ctx.request_focus(id);
                        focused = ui.ctx.has_focus(id);
                        vs.blink_from = ui.ctx.time();
                        if response.double_clicked {
                            let (a, b) = word_at(self.text, at);
                            vs.selection = (a, b);
                            vs.drag_anchor = None;
                        } else if ui.ctx.modifiers().shift {
                            vs.selection.1 = at;
                            vs.drag_anchor = Some(vs.selection.0);
                        } else {
                            vs.selection = (at, at);
                            vs.drag_anchor = Some(at);
                        }
                        vs.goal_x = None;
                    } else if let Some(anchor) = vs.drag_anchor {
                        vs.selection = (anchor, at);
                    }
                }
            }
            let mut lines_dirty = false;
            if focused && has_pending_keys {
                let events = ui.ctx.take_events();
                let mut rest = Vec::new();
                for event in events {
                    match event {
                        Event::Text(t) if editable => {
                            let t: String = if self.multiline {
                                t.chars()
                                    .filter(|c| *c == '\n' || !c.is_control())
                                    .collect()
                            } else {
                                t.chars().filter(|c| !c.is_control()).collect()
                            };
                            if t.is_empty() {
                                continue;
                            }
                            let t: String = if self.char_limit != usize::MAX
                                && self.text.len() + t.len() > self.char_limit
                            {
                                let room = self.char_limit.saturating_sub(
                                    self.text.chars().count()
                                        - selected(self.text, vs.selection).chars().count(),
                                );
                                t.chars().take(room).collect()
                            } else {
                                t
                            };
                            if !t.is_empty() {
                                sync_edit(ui, id, &mut vs, |st| {
                                    insert(self.text, st, &t, !password);
                                    st.lines_rev = None;
                                    st.widest = None;
                                });
                                cached_rc = None;
                                cached_widest = None;
                                response.changed = true;
                                lines_dirty = true;
                            }
                        }
                        Event::Key {
                            key,
                            pressed: true,
                            modifiers,
                        } => {
                            if lines_dirty
                                && self.multiline
                                && matches!(
                                    key,
                                    Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown
                                )
                            {
                                owned_lines = Some(layout(&ui.ctx.fonts, self.text));
                                lines_dirty = false;
                            }
                            let lines_slice: &[LineSpan] = if let Some(v) = &owned_lines {
                                v
                            } else if let Some(rc) = &cached_rc {
                                rc
                            } else {
                                &[]
                            };
                            match self.key(
                                ui,
                                id,
                                &mut vs,
                                key,
                                modifiers,
                                lines_slice,
                                origin,
                                editable,
                            ) {
                                KeyResult::Handled(changed) => {
                                    if changed {
                                        response.changed = true;
                                        lines_dirty = true;
                                        cached_rc = None;
                                        cached_widest = None;
                                    }
                                }
                                KeyResult::Submit => {
                                    submitted = true;
                                    ui.ctx.surrender_focus(id);
                                    ui.ctx.report_lost(id);
                                    response.lost_focus = true;
                                }
                                KeyResult::Escape => {
                                    escaped = true;
                                    ui.ctx.surrender_focus(id);
                                    ui.ctx.report_lost(id);
                                    response.lost_focus = true;
                                }
                                KeyResult::Unhandled => rest.push(Event::Key {
                                    key,
                                    pressed: true,
                                    modifiers,
                                }),
                            }
                            vs.blink_from = ui.ctx.time();
                        }
                        other => rest.push(other),
                    }
                }
                ui.ctx.put_back_events(rest);
                focused = ui.ctx.has_focus(id);
            }
            if !lines_dirty && (!response.changed || !password) {
                cached_lines = owned_lines;
            }
        }
        if response.drag_stopped || !ui.ctx.primary_down() {
            vs.drag_anchor = None;
        }
        response.has_focus = focused;
        // Lay out once (or reuse cached spans when text did not change).
        // When an edit occurred this frame, advance the effective revision so
        // both line spans and syntax highlight cache directly under the new
        // revision without triggering a redundant second pass.
        let effective_rev = self
            .revision
            .map(|r| r.wrapping_add(u64::from(response.changed)));
        let shown = display(self.text, password);
        let mut store_lines_cache: Option<Rc<[LineSpan]>> = None;
        let mut store_widest_cache: Option<f32> = None;
        let owned_layout;
        let single_line;
        let mut out_lines: Option<Rc<[LineSpan]>> = None;
        let lines: &[LineSpan] = if !self.multiline {
            single_line = [LineSpan {
                start: 0,
                end: shown.len(),
            }];
            &single_line
        } else if let Some(rc) = cached_rc {
            out_lines = Some(rc);
            out_lines.as_deref().unwrap()
        } else if let Some(v) = cached_lines {
            if !password && effective_rev.is_some() {
                let rc: Rc<[LineSpan]> = v.into();
                store_lines_cache = Some(Rc::clone(&rc));
                out_lines = Some(rc);
                out_lines.as_deref().unwrap()
            } else {
                owned_layout = v;
                &owned_layout
            }
        } else {
            let v = layout(&ui.ctx.fonts, &shown);
            if !password && effective_rev.is_some() {
                let rc: Rc<[LineSpan]> = v.into();
                store_lines_cache = Some(Rc::clone(&rc));
                out_lines = Some(rc);
                out_lines.as_deref().unwrap()
            } else {
                owned_layout = v;
                &owned_layout
            }
        };
        // The wheel scrolls a multi-line field (the SQL editor). Only scan
        // every line for the widest width when horizontal scrolling is active.
        if self.multiline && !self.wrap && response.hovered {
            let wheel = ui.ctx.wheel();
            if wheel != Vec2::ZERO {
                let inner = rect.shrink2(self.margin);
                let content_y = lines.len() as f32 * lh;
                let can_v = content_y > inner.height();
                let vertical_only =
                    wheel.x == 0.0 && !ui.ctx.modifiers().shift && vs.scroll.x == 0.0;
                if vertical_only && can_v {
                    let d = ui.ctx.take_wheel(false, true);
                    vs.scroll.y =
                        (vs.scroll.y - d.y).clamp(0.0, (content_y - inner.height()).max(0.0));
                } else {
                    let widest = cached_widest.unwrap_or_else(|| {
                        let w = lines
                            .iter()
                            .map(|l| ui.ctx.fonts.width(&shown[l.start..l.end], font))
                            .fold(0.0, f32::max);
                        if !password && effective_rev.is_some() {
                            store_widest_cache = Some(w);
                        }
                        w
                    });
                    let content_x = widest + 8.0;
                    let can_h = content_x > inner.width();
                    if can_h || can_v {
                        let d = ui.ctx.take_wheel(can_h, can_v);
                        vs.scroll.x =
                            (vs.scroll.x - d.x).clamp(0.0, (content_x - inner.width()).max(0.0));
                        vs.scroll.y =
                            (vs.scroll.y - d.y).clamp(0.0, (content_y - inner.height()).max(0.0));
                    }
                }
            }
        }
        let fonts = &ui.ctx.fonts;
        // Only locate the caret when focused (unfocused fields never draw or
        // scroll to the caret).
        let (cl, cx) = if focused {
            let caret_shown = map_offset_rev(self.text, &shown, vs.selection.1);
            locate(fonts, &shown, lines, font, caret_shown)
        } else {
            (0, 0.0)
        };
        // Keep the caret in view only when the caret/selection moved, text
        // changed, or the field just gained focus—not after a wheel scroll.
        let selection_changed = vs.selection != initial_selection;
        let just_gained_focus = focused && ui.ctx.focused_at_frame_start() != Some(id);
        let reveal = std::mem::take(&mut vs.reveal_caret);
        if focused && (selection_changed || response.changed || just_gained_focus || reveal) {
            let caret_x = cx;
            let caret_y = cl as f32 * lh;
            if caret_x - vs.scroll.x > inner.width() - 2.0 {
                vs.scroll.x = caret_x - inner.width() + 2.0;
            }
            if caret_x < vs.scroll.x {
                vs.scroll.x = caret_x;
            }
            if self.multiline {
                if caret_y + lh - vs.scroll.y > inner.height() {
                    vs.scroll.y = caret_y + lh - inner.height();
                }
                if caret_y < vs.scroll.y {
                    vs.scroll.y = caret_y;
                }
            }
        }
        if self.wrap {
            vs.scroll = Vec2::ZERO;
        } else if !self.multiline {
            if vs.scroll.x > 0.0 {
                let w = fonts.width(&shown, font);
                vs.scroll.x = vs.scroll.x.min((w - inner.width() + 2.0).max(0.0)).max(0.0);
            } else {
                vs.scroll.x = 0.0;
            }
            vs.scroll.y = 0.0;
        }
        let origin = pos2(inner.left() - vs.scroll.x, inner.top() - vs.scroll.y);
        // Paint.
        let enabled = ui.is_enabled();
        let window_focused = ui.ctx.window_focused();
        if self.frame {
            let border = if focused { ACCENT } else { BORDER };
            let fill = self.background.unwrap_or(FIELD);
            // The Graphite focus ring: 3 px of 18% accent around the border.
            if focused {
                ui.painter().rect_stroke(
                    rect.expand(1.5),
                    7.5,
                    Stroke::new(3.0, ACCENT.gamma_multiply(0.18)),
                );
            }
            ui.painter().rect(rect, 6.0, fill, Stroke::new(1.0, border));
        } else if let Some(bg) = self.background {
            ui.painter().rect_filled(rect, 0.0, bg);
        }
        let clip = if self.frame { rect.shrink(1.0) } else { rect };
        let spans_buf = if self.password {
            None
        } else {
            self.colors.map(|f| f(&shown, effective_rev))
        };
        let spans = spans_buf.as_deref().unwrap_or(&[]);
        let time = ui.ctx.time();
        let color = if enabled {
            self.text_color
        } else {
            self.text_color.gamma_multiply(0.6)
        };
        let first = ((vs.scroll.y / lh).floor().max(0.0)) as usize;
        let visible = (clip.height() / lh).ceil() as usize + 2;
        let vis_min_x = (clip.left() - origin.x).max(0.0);
        let vis_max_x = (clip.right() - origin.x).max(0.0);
        {
            let mut p = ui.painter_at(clip);
            let fonts = p.fonts();
            // Selection (only visible lines and horizontal window need measurement).
            let (a, b) = order(vs.selection);
            if a != b && (focused || !self.interactive || self.read_only) {
                let (a, b) = (
                    map_offset_rev(self.text, &shown, a),
                    map_offset_rev(self.text, &shown, b),
                );
                for (i, line) in lines.iter().enumerate().skip(first).take(visible) {
                    let s = a.max(line.start);
                    let e = b.min(line.end);
                    if s > e || (s == e && !(a <= line.end && b > line.end)) {
                        continue;
                    }
                    let line_text = &shown[line.start..line.end];
                    let (vs_idx, ve_idx, sx) =
                        fonts.visible_range(line_text, font, vis_min_x, vis_max_x);
                    let vis_start = line.start + vs_idx;
                    let vis_end = line.start + ve_idx;
                    if e < vis_start {
                        continue;
                    }
                    let x0 = if s <= vis_start {
                        sx.min(vis_min_x)
                    } else if s >= vis_end {
                        sx + fonts.width(&line_text[vs_idx..ve_idx], font)
                    } else {
                        sx + fonts.width(&shown[vis_start..s], font)
                    };
                    let mut x1 = if e <= vis_start {
                        x0
                    } else if e >= vis_end {
                        let base = sx + fonts.width(&line_text[vs_idx..ve_idx], font);
                        if e > vis_end {
                            base.max(vis_max_x)
                        } else {
                            base
                        }
                    } else {
                        let from = s.max(vis_start);
                        let from_x = if s <= vis_start { sx } else { x0 };
                        from_x + fonts.width(&shown[from..e], font)
                    };
                    if b > line.end && line.end <= vis_end {
                        x1 += font.size * 0.4;
                    }
                    if x1 > x0 {
                        p.rect_filled(
                            Rect::from_ltrb(
                                origin.x + x0,
                                origin.y + i as f32 * lh,
                                origin.x + x1,
                                origin.y + (i + 1) as f32 * lh,
                            ),
                            0.0,
                            Color32::from_rgba_unmultiplied(76, 154, 255, 64),
                        );
                    }
                }
            }
            if shown.is_empty() && !self.hint.is_empty() {
                let hf = if self.hint_italic {
                    font.italics()
                } else {
                    font
                };
                p.text(origin, self.hint, hf, HINT_COLOR);
            }
            // Binary-search spans once for the first visible line, then advance linearly.
            let mut span_idx = if spans.is_empty() {
                0
            } else {
                lines
                    .get(first)
                    .map_or(0, |line| spans.partition_point(|(s, _)| *s <= line.start))
            };
            for (i, line) in lines.iter().enumerate().skip(first).take(visible) {
                let y = origin.y + i as f32 * lh;
                let text = &shown[line.start..line.end];
                let (s, e, sx) = fonts.visible_range(text, font, vis_min_x, vis_max_x);
                if s >= e {
                    continue;
                }
                if spans.is_empty() {
                    p.text(pos2(origin.x + sx, y), &text[s..e], font, color);
                    continue;
                }
                // Coloured runs within the visible window of the line.
                let vis_start = line.start + s;
                let vis_end = line.start + e;
                if span_idx < spans.len() && spans[span_idx].0 <= vis_start {
                    span_idx += spans[span_idx..].partition_point(|(st, _)| *st <= vis_start);
                }
                let mut x = origin.x + sx;
                let mut at = vis_start;
                while at < vis_end {
                    while span_idx < spans.len() && spans[span_idx].0 <= at {
                        span_idx += 1;
                    }
                    let c = if span_idx == 0 {
                        color
                    } else {
                        spans[span_idx - 1].1
                    };
                    let next = spans
                        .get(span_idx)
                        .map_or(vis_end, |(st, _)| (*st).min(vis_end))
                        .max(at + 1);
                    let next = clamp_boundary(&shown, next.min(vis_end));
                    let next = if next <= at { vis_end } else { next };
                    let run = &shown[at..next];
                    p.text(pos2(x, y), run, font, c);
                    x += fonts.width(run, font);
                    at = next;
                }
            }
            // Caret: blinks every half second, solid while typing; hidden
            // while another window has the keyboard.
            if focused && editable && window_focused {
                let phase = ((time - vs.blink_from) / 0.5) as i64;
                if phase % 2 == 0 {
                    let x = (origin.x + cx).round();
                    let y = origin.y + cl as f32 * lh;
                    p.rect_filled(
                        Rect::from_ltrb(x, y + 1.0, x + 1.5, y + lh - 1.0),
                        0.0,
                        TEXT_COLOR,
                    );
                }
            }
        }
        if focused && editable {
            // No blink frames in a background window: it stays idle.
            if ui.ctx.window_focused() {
                let next = 0.5 - ((time - vs.blink_from) % 0.5);
                ui.ctx.request_repaint_after(next);
            }
            ui.ctx.set_ime_rect(Rect::from_min_size(
                pos2(origin.x + cx, origin.y + cl as f32 * lh),
                vec2(1.0, lh),
            ));
        }
        if ui.ctx.a11y_enabled() {
            const MAX_A11Y_VALUE_BYTES: usize = 64 * 1024;
            let mut node = Node::new(id.0, Role::Edit, self.name, rect);
            node.value = Some(if self.password {
                String::new()
            } else if self.text.len() > MAX_A11Y_VALUE_BYTES {
                let end = clamp_boundary(self.text, MAX_A11Y_VALUE_BYTES);
                self.text[..end].to_owned()
            } else {
                self.text.clone()
            });
            node.focusable = self.interactive;
            node.password = self.password;
            node.read_only = !editable;
            ui.a11y(node);
        }
        if response.lost_focus || (ui.ctx.lost_pending() == Some(id) && !focused) {
            response.lost_focus = true;
        }
        let cache_updated = store_lines_cache.is_some() || store_widest_cache.is_some();
        let needs_store =
            had_state || focused || response.changed || cache_updated || vs != ViewState::default();
        if needs_store && (!had_state || vs != initial_view || cache_updated || response.changed) {
            let st = ui.ctx.data_mut(id, EditState::default);
            vs.write_to(st);
            if let (Some(rev), Some(rc)) = (effective_rev, store_lines_cache) {
                st.lines_rev = Some((rev, self.text.len()));
                st.lines = rc;
                st.widest = None;
            } else if response.changed {
                st.lines_rev = None;
                st.widest = None;
            }
            if let Some(w) = store_widest_cache {
                st.widest = Some((font_key.0, font_key.1, w));
            }
        }
        TextEditOutput {
            response,
            text_origin: origin,
            selection: vs.selection,
            scroll: vs.scroll,
            submitted,
            escaped,
            line_height: lh,
            lines: out_lines,
        }
    }

    fn key(
        &mut self,
        ui: &mut Ui,
        id: Id,
        vs: &mut ViewState,
        key: Key,
        m: Modifiers,
        lines: &[LineSpan],
        origin: Pos2,
        editable: bool,
    ) -> KeyResult {
        let text = &mut *self.text;
        // AltGr arrives as Ctrl+Alt and types a character (ą, ż, €, @ on many
        // layouts); it must not also run Ctrl+A, Ctrl+Z, Ctrl+X, or Ctrl+C.
        let m = Modifiers {
            ctrl: m.ctrl && !m.alt,
            ..m
        };
        let word = m.ctrl;
        let caret = vs.selection.1;
        let moved = |vs: &mut ViewState, to: usize, keep_goal: bool| {
            if m.shift {
                vs.selection.1 = to;
            } else {
                vs.selection = (to, to);
            }
            if !keep_goal {
                vs.goal_x = None;
            }
        };
        match key {
            Key::ArrowLeft => {
                let (a, b) = order(vs.selection);
                let to = if a != b && !m.shift {
                    a
                } else if word {
                    prev_word(text, caret)
                } else {
                    prev_char(text, caret)
                };
                moved(vs, to, false);
            }
            Key::ArrowRight => {
                let (a, b) = order(vs.selection);
                let to = if a != b && !m.shift {
                    b
                } else if word {
                    next_word(text, caret)
                } else {
                    next_char(text, caret)
                };
                moved(vs, to, false);
            }
            Key::Home => {
                let to = if word || !self.multiline {
                    0
                } else {
                    text[..caret].rfind('\n').map_or(0, |i| i + 1)
                };
                moved(vs, to, false);
            }
            Key::End => {
                let to = if word || !self.multiline {
                    text.len()
                } else {
                    text[caret..].find('\n').map_or(text.len(), |i| caret + i)
                };
                moved(vs, to, false);
            }
            Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown if self.multiline => {
                let fonts = &ui.ctx.fonts;
                let shown_caret = caret; // multiline fields are never masked
                let (line, x) = locate(fonts, text, lines, self.font, shown_caret);
                let goal = vs.goal_x.unwrap_or(x);
                let step = if matches!(key, Key::PageUp | Key::PageDown) {
                    20
                } else {
                    1
                };
                let target = if matches!(key, Key::ArrowUp | Key::PageUp) {
                    line.checked_sub(step).or(Some(0)).filter(|_| line > 0)
                } else {
                    Some((line + step).min(lines.len() - 1)).filter(|_| line + 1 < lines.len())
                };
                let to = match target {
                    Some(l) => {
                        let lh = self.font.line_height();
                        let p = pos2(origin.x + goal, origin.y + l as f32 * lh + lh / 2.0);
                        hit(fonts, text, lines, self.font, origin, p)
                    }
                    None if matches!(key, Key::ArrowUp | Key::PageUp) => 0,
                    None => text.len(),
                };
                moved(vs, to, true);
                vs.goal_x = Some(goal);
            }
            Key::A if m.ctrl => vs.selection = (0, text.len()),
            Key::C if m.ctrl => {
                if !self.password {
                    let s = selected(text, vs.selection);
                    if !s.is_empty() {
                        ui.ctx.copy_text(s);
                    }
                }
            }
            Key::X if m.ctrl => {
                if !self.password && editable {
                    let s = selected(text, vs.selection).to_owned();
                    if !s.is_empty() {
                        ui.ctx.copy_text(&s);
                        sync_edit(ui, id, vs, |st| {
                            push_undo(st, text);
                            replace_selection(text, st, "");
                        });
                        return KeyResult::Handled(true);
                    }
                }
            }
            Key::V if m.ctrl && editable => {
                if let Some(mut s) = ui.ctx.platform.clipboard() {
                    s = s.replace("\r\n", "\n");
                    if !self.multiline {
                        s = s.replace('\n', " ");
                    }
                    let s: String = if self.char_limit != usize::MAX
                        && text.len() + s.len() > self.char_limit
                    {
                        let room = self.char_limit.saturating_sub(
                            text.chars().count() - selected(text, vs.selection).chars().count(),
                        );
                        s.chars().take(room).collect()
                    } else {
                        s
                    };
                    sync_edit(ui, id, vs, |st| {
                        if !self.password {
                            push_undo(st, text);
                        }
                        replace_selection(text, st, &s);
                    });
                    return KeyResult::Handled(true);
                }
            }
            Key::Z if m.ctrl && editable => {
                let changed = sync_edit(ui, id, vs, |st| {
                    let from = if m.shift {
                        st.redo.pop()
                    } else {
                        st.undo.pop()
                    };
                    if let Some((t, sel)) = from {
                        let current = (
                            Rc::from(std::mem::replace(text, t.to_string())),
                            st.selection,
                        );
                        if m.shift {
                            st.undo.push(current)
                        } else {
                            st.redo.push(current)
                        }
                        st.selection = sel;
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    return KeyResult::Handled(true);
                }
            }
            Key::Y if m.ctrl && editable => {
                let changed = sync_edit(ui, id, vs, |st| {
                    if let Some((t, sel)) = st.redo.pop() {
                        st.undo.push((
                            Rc::from(std::mem::replace(text, t.to_string())),
                            st.selection,
                        ));
                        st.selection = sel;
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    return KeyResult::Handled(true);
                }
            }
            Key::Backspace if editable => {
                let (a, b) = order(vs.selection);
                if a == b {
                    let from = if word {
                        prev_word(text, a)
                    } else {
                        prev_char(text, a)
                    };
                    if from == a {
                        return KeyResult::Handled(false);
                    }
                    sync_edit(ui, id, vs, |st| {
                        if !self.password {
                            push_undo(st, text);
                        }
                        st.selection = (from, a);
                        replace_selection(text, st, "");
                    });
                } else {
                    sync_edit(ui, id, vs, |st| {
                        if !self.password {
                            push_undo(st, text);
                        }
                        replace_selection(text, st, "");
                    });
                }
                return KeyResult::Handled(true);
            }
            Key::Delete if editable => {
                let (a, b) = order(vs.selection);
                if a == b {
                    let to = if word {
                        next_word(text, a)
                    } else {
                        next_char(text, a)
                    };
                    if to == a {
                        return KeyResult::Handled(false);
                    }
                    sync_edit(ui, id, vs, |st| {
                        if !self.password {
                            push_undo(st, text);
                        }
                        st.selection = (a, to);
                        replace_selection(text, st, "");
                    });
                } else {
                    sync_edit(ui, id, vs, |st| {
                        if !self.password {
                            push_undo(st, text);
                        }
                        replace_selection(text, st, "");
                    });
                }
                return KeyResult::Handled(true);
            }
            Key::Enter if self.multiline && !m.ctrl && editable => {
                // Keep the current line's indentation, like a code editor.
                let start = text[..caret].rfind('\n').map_or(0, |i| i + 1);
                let indent: String = text[start..]
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .collect();
                sync_edit(ui, id, vs, |st| {
                    insert(text, st, &format!("\n{indent}"), !self.password)
                });
                return KeyResult::Handled(true);
            }
            Key::Tab if self.multiline && !m.ctrl && editable => {
                // Tab indents the selected lines and Shift+Tab outdents them
                // (or the caret's line); otherwise Tab types two spaces.
                let (a, b) = order(vs.selection);
                if m.shift || text[a..b].contains('\n') {
                    let changed = sync_edit(ui, id, vs, |st| indent_lines(text, st, m.shift));
                    return KeyResult::Handled(changed);
                }
                sync_edit(ui, id, vs, |st| insert(text, st, "  ", !self.password));
                return KeyResult::Handled(true);
            }
            Key::Enter if !self.multiline && !m.ctrl => return KeyResult::Submit,
            Key::Escape => return KeyResult::Escape,
            _ => return KeyResult::Unhandled,
        }
        KeyResult::Handled(false)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ViewState {
    selection: (usize, usize),
    scroll: Vec2,
    goal_x: Option<f32>,
    drag_anchor: Option<usize>,
    blink_from: f64,
    reveal_caret: bool,
}

impl ViewState {
    fn from_edit(st: &EditState) -> Self {
        Self {
            selection: st.selection,
            scroll: st.scroll,
            goal_x: st.goal_x,
            drag_anchor: st.drag_anchor,
            blink_from: st.blink_from,
            reveal_caret: st.reveal_caret,
        }
    }

    fn write_to(self, st: &mut EditState) {
        st.selection = self.selection;
        st.scroll = self.scroll;
        st.goal_x = self.goal_x;
        st.drag_anchor = self.drag_anchor;
        st.blink_from = self.blink_from;
        st.reveal_caret = self.reveal_caret;
    }
}

fn sync_edit<R>(ui: &mut Ui, id: Id, vs: &mut ViewState, f: impl FnOnce(&mut EditState) -> R) -> R {
    let st = ui.ctx.data_mut(id, EditState::default);
    st.selection = vs.selection;
    st.goal_x = vs.goal_x;
    let r = f(st);
    vs.selection = st.selection;
    vs.goal_x = st.goal_x;
    vs.reveal_caret |= st.reveal_caret;
    r
}

enum KeyResult {
    Handled(bool),
    Submit,
    Escape,
    Unhandled,
}

#[derive(Clone, Copy, Debug)]
pub struct LineSpan {
    pub start: usize,
    pub end: usize,
}

/// Lines split at `\n` (no soft wrap: the editor scrolls horizontally).
pub fn layout_lines(text: &str, multiline: bool) -> Vec<LineSpan> {
    if !multiline {
        return vec![LineSpan {
            start: 0,
            end: text.len(),
        }];
    }
    let mut out = Vec::new();
    let mut start = 0;
    for (i, &b) in text.as_bytes().iter().enumerate() {
        if b == b'\n' {
            out.push(LineSpan { start, end: i });
            start = i + 1;
        }
    }
    out.push(LineSpan {
        start,
        end: text.len(),
    });
    out
}

/// Line index of a byte offset in `lines` (binary search only, without
/// measuring pixel widths).
pub fn line_of(lines: &[LineSpan], at: usize) -> usize {
    lines
        .partition_point(|l| l.end < at)
        .min(lines.len().saturating_sub(1))
}

/// (line index, x) of a byte offset in the shown text.
pub fn locate(
    fonts: &crate::text::Fonts,
    shown: &str,
    lines: &[LineSpan],
    font: Font,
    at: usize,
) -> (usize, f32) {
    let line = line_of(lines, at);
    let l = lines[line];
    let at = at.clamp(l.start, l.end);
    (line, fonts.width(&shown[l.start..at], font))
}

fn hit(
    fonts: &crate::text::Fonts,
    shown: &str,
    lines: &[LineSpan],
    font: Font,
    origin: Pos2,
    p: Pos2,
) -> usize {
    let lh = font.line_height();
    let line = (((p.y - origin.y) / lh).floor().max(0.0) as usize).min(lines.len() - 1);
    let l = lines[line];
    let mut x = origin.x;
    for (i, c) in shown[l.start..l.end].char_indices() {
        let w = fonts.advance(c, font);
        if p.x < x + w / 2.0 {
            return l.start + i;
        }
        x += w;
    }
    l.end
}

/// Maps an offset in the shown (possibly masked) text to the real text.
fn map_offset(shown: &str, text: &str, at: usize) -> usize {
    if std::ptr::eq(shown.as_ptr(), text.as_ptr()) && shown.len() == text.len() {
        return at;
    }
    let n = shown[..at.min(shown.len())].chars().count();
    text.char_indices().nth(n).map_or(text.len(), |(i, _)| i)
}

fn map_offset_rev(text: &str, shown: &str, at: usize) -> usize {
    if std::ptr::eq(shown.as_ptr(), text.as_ptr()) && shown.len() == text.len() {
        return at;
    }
    let n = text[..at.min(text.len())].chars().count();
    shown.char_indices().nth(n).map_or(shown.len(), |(i, _)| i)
}

fn clamp_boundary(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

pub fn order((a, b): (usize, usize)) -> (usize, usize) {
    (a.min(b), a.max(b))
}

fn selected(text: &str, sel: (usize, usize)) -> &str {
    let (a, b) = order(sel);
    &text[a..b]
}

fn push_undo(st: &mut EditState, text: &str) {
    st.undo.push((Rc::from(text), st.selection));
    // At most 200 steps and 16 MiB of text, so a long script's history
    // stays bounded; the newest step always stays.
    let mut bytes: usize = st.undo.iter().map(|(text, _)| text.len()).sum();
    while st.undo.len() > 1 && (st.undo.len() > UNDO_STEPS || bytes > UNDO_BYTES) {
        bytes -= st.undo.remove(0).0.len();
    }
    st.redo.clear();
}

const UNDO_STEPS: usize = 200;
const UNDO_BYTES: usize = 16 << 20;

fn insert(text: &mut String, st: &mut EditState, s: &str, record_undo: bool) {
    // Typing coalesces into one undo step per word.
    if record_undo {
        let boundary = s.chars().any(|c| c.is_whitespace()) || st.selection.0 != st.selection.1;
        if boundary || st.undo.is_empty() {
            push_undo(st, text);
        }
    }
    replace_selection(text, st, s);
}

/// Adds two spaces to the start of every non-empty line the selection
/// touches, or with `outdent` removes up to two spaces (or a tab) from each,
/// as one undo step. The selection keeps covering the same text. Returns
/// whether anything changed.
fn indent_lines(text: &mut String, st: &mut EditState, outdent: bool) -> bool {
    let (a, b) = order(st.selection);
    let start = text[..a].rfind('\n').map_or(0, |i| i + 1);
    // A selection that ends at the start of a line leaves that line alone.
    let last = if b > a && text[..b].ends_with('\n') {
        b - 1
    } else {
        b
    };
    let end = text[last..].find('\n').map_or(text.len(), |i| last + i);
    // (line start in the old text, bytes added or removed there)
    let mut changes: Vec<(usize, usize)> = Vec::new();
    let mut out = String::with_capacity(end - start + 16);
    let mut offset = start;
    for line in text[start..end].split('\n') {
        if outdent {
            let remove = if line.starts_with('\t') {
                1
            } else {
                line.bytes().take(2).take_while(|b| *b == b' ').count()
            };
            if remove > 0 {
                changes.push((offset, remove));
            }
            out.push_str(&line[remove..]);
        } else {
            if !line.is_empty() {
                changes.push((offset, 2));
                out.push_str("  ");
            }
            out.push_str(line);
        }
        out.push('\n');
        offset += line.len() + 1;
    }
    out.pop();
    if changes.is_empty() {
        return false;
    }
    push_undo(st, text);
    text.replace_range(start..end, &out);
    let moved = |p: usize| {
        changes.iter().fold(p, |q, &(at, n)| {
            if p <= at {
                q
            } else if outdent {
                q - n.min(p - at)
            } else {
                q + n
            }
        })
    };
    st.selection = (moved(st.selection.0), moved(st.selection.1));
    st.goal_x = None;
    true
}

fn replace_selection(text: &mut String, st: &mut EditState, s: &str) {
    let (a, b) = order(st.selection);
    text.replace_range(a..b, s);
    let at = a + s.len();
    st.selection = (at, at);
    st.goal_x = None;
}

fn prev_char(text: &str, at: usize) -> usize {
    text[..at].char_indices().next_back().map_or(0, |(i, _)| i)
}

fn next_char(text: &str, at: usize) -> usize {
    text[at..]
        .chars()
        .next()
        .map_or(text.len(), |c| at + c.len_utf8())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub fn prev_word(text: &str, at: usize) -> usize {
    let mut i = at;
    let mut it = text[..at].char_indices().rev().peekable();
    while let Some(&(idx, c)) = it.peek() {
        if is_word(c) {
            break;
        }
        i = idx;
        it.next();
    }
    while let Some(&(idx, c)) = it.peek() {
        if !is_word(c) {
            break;
        }
        i = idx;
        it.next();
    }
    i
}

pub fn next_word(text: &str, at: usize) -> usize {
    let mut it = text[at..].char_indices().peekable();
    let mut end = text.len();
    while let Some(&(_, c)) = it.peek() {
        if is_word(c) {
            break;
        }
        it.next();
    }
    while let Some(&(i, c)) = it.peek() {
        if !is_word(c) {
            end = at + i;
            return end;
        }
        it.next();
    }
    end
}

fn word_at(text: &str, at: usize) -> (usize, usize) {
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(at, |(i, _)| i);
    let end = text[at..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(text.len(), |(i, _)| at + i);
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ctx::{Context, NullPlatform};
    use crate::input::RawInput;
    use crate::paint::Layer;
    use crate::text::{Fonts, MonoMetrics};

    fn test_ctx() -> Context {
        Context::new(
            Fonts::new(Box::new(MonoMetrics)),
            Rc::new(NullPlatform::default()),
        )
    }

    #[test]
    fn word_motion_skips_punctuation_then_a_word() {
        let t = "SELECT id, name FROM t";
        assert_eq!(next_word(t, 0), 6);
        assert_eq!(next_word(t, 6), 9);
        assert_eq!(prev_word(t, 15), 11);
        assert_eq!(prev_word(t, 11), 7);
        assert_eq!(prev_word(t, 0), 0);
        assert_eq!(word_at(t, 12), (11, 15));

        let utf8 = "café, bar";
        assert_eq!(prev_word(utf8, utf8.len()), 7);
        assert_eq!(prev_word(utf8, 7), 0);
    }

    #[test]
    fn masked_offsets_map_by_character_count() {
        // "é" is two bytes; its bullet is three.
        let text = "aéb";
        let shown = "•••";
        assert_eq!(map_offset(shown, text, 3), 1);
        assert_eq!(map_offset(shown, text, 6), 3);
        assert_eq!(map_offset_rev(text, shown, 3), 6);

        // Same byte length (6 bytes) but different char boundaries:
        // "😀" (4 bytes) + "é" (2 bytes) vs "••" (3 + 3 bytes).
        let text = "😀é";
        let shown = "••";
        assert_eq!(text.len(), shown.len());
        assert_eq!(map_offset(shown, text, 3), 4);
        assert_eq!(map_offset_rev(text, shown, 4), 3);
        // Unmasked (same slice pointer) is the identity.
        assert_eq!(map_offset(text, text, 4), 4);
        assert_eq!(map_offset_rev(text, text, 4), 4);
    }

    #[test]
    fn focused_multiline_wheel_scroll_does_not_snap_back_to_caret() {
        let mut ctx = test_ctx();
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 80.0));
        let id = Id::new("editor");
        let mut text = (0..30)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        ctx.request_focus(id);
        let mut run = |events: Vec<Event>, time: f64| {
            ctx.begin_frame(RawInput {
                events,
                screen: area.size(),
                time,
                ..Default::default()
            });
            let scroll = {
                let mut ui = Ui::root(&mut ctx, area, Layer::Background);
                TextEdit::multiline(id, &mut text)
                    .show_in(&mut ui, area)
                    .scroll
            };
            ctx.end_frame();
            scroll
        };
        // Initial frame focuses at caret (0, 0) and places pointer over the editor.
        run(vec![Event::PointerMoved(pos2(50.0, 40.0))], 0.0);
        // Wheel down scrolls the editor without snapping back to line 0.
        let scrolled = run(vec![Event::Wheel(vec2(0.0, -100.0))], 0.1);
        assert!(scrolled.y > 0.0, "expected wheel scroll, got {scrolled:?}");
        // A later blink frame keeps the scrolled position.
        let after_blink = run(Vec::new(), 0.7);
        assert_eq!(after_blink, scrolled);
    }

    #[test]
    fn same_frame_text_mutation_and_vertical_arrow_does_not_panic() {
        let mut ctx = test_ctx();
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 120.0));
        let id = Id::new("editor");
        let mut text = String::from("abcdef\nghi");
        ctx.request_focus(id);
        // Prime focus and place caret at end of line 0 ("abcdef").
        ctx.begin_frame(RawInput {
            screen: area.size(),
            ..Default::default()
        });
        {
            let mut ui = Ui::root(&mut ctx, area, Layer::Background);
            EditState::with_mut(&mut ui, id, |st| st.selection = (0, 10));
            TextEdit::multiline(id, &mut text).show_in(&mut ui, area);
        }
        ctx.end_frame();

        // In one frame: delete everything (shrinking text), insert two short
        // lines, then press ArrowUp—stale `lines` would panic here.
        ctx.begin_frame(RawInput {
            events: vec![
                Event::Key {
                    key: Key::Backspace,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::Text("x\ny".into()),
                Event::Key {
                    key: Key::ArrowUp,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
            screen: area.size(),
            ..Default::default()
        });
        let sel = {
            let mut ui = Ui::root(&mut ctx, area, Layer::Background);
            TextEdit::multiline(id, &mut text)
                .show_in(&mut ui, area)
                .selection
        };
        ctx.end_frame();
        assert_eq!(text, "x\ny");
        assert!(sel.1 <= 1, "caret moved to first line, got {sel:?}");
    }

    #[test]
    fn dragging_across_wrapped_read_only_text_selects_and_copies_it() {
        let platform = Rc::new(NullPlatform::default());
        let mut ctx = Context::new(Fonts::new(Box::new(MonoMetrics)), platform.clone());
        let font = Font::regular(10.0);
        let lh = font.line_height();
        // 70 px fits "alpha beta" (10 × 6.06 px), so "gamma" wraps below it.
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(70.0, lh * 2.0));
        let id = Id::new("note");
        let mut frame = |events: Vec<Event>| {
            ctx.begin_frame(RawInput {
                events,
                screen: area.size(),
                ..Default::default()
            });
            let mut text = String::from("alpha beta gamma");
            let mut ui = Ui::root(&mut ctx, area, Layer::Background);
            let out = TextEdit::multiline(id, &mut text)
                .read_only()
                .wrap()
                .frameless()
                .margin(0.0, 0.0)
                .font(font)
                .show_in(&mut ui, area);
            ctx.end_frame();
            out.selection
        };
        let (start, end) = (pos2(1.0, lh * 0.5), pos2(3.0 * 6.06 + 1.0, lh * 1.5));
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: crate::input::Button::Primary,
            pressed,
            double: false,
        };
        frame(vec![Event::PointerMoved(start)]);
        frame(vec![button(start, true)]);
        frame(vec![Event::PointerMoved(end)]);
        assert_eq!(order(frame(vec![button(end, false)])), (0, 14));
        frame(vec![Event::Key {
            key: Key::C,
            pressed: true,
            modifiers: Modifiers::COMMAND,
        }]);
        assert_eq!(
            platform.clipboard.borrow().as_deref(),
            Some("alpha beta gam")
        );
    }

    #[test]
    fn untouched_read_only_field_does_not_allocate_edit_state() {
        let mut ctx = test_ctx();
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 30.0));
        let id = Id::new("ro");
        let mut text = String::from("value");
        ctx.begin_frame(RawInput {
            screen: area.size(),
            ..Default::default()
        });
        {
            let mut ui = Ui::root(&mut ctx, area, Layer::Background);
            TextEdit::singleline(id, &mut text)
                .interactive(false)
                .show_in(&mut ui, area);
        }
        ctx.end_frame();
        assert!(ctx.data_ref::<EditState>(id).is_none());
    }

    #[test]
    fn tab_indents_selected_lines_and_shift_tab_outdents_them() {
        let mut text = String::from("a\n  b\n\n c\nd");
        let mut st = EditState {
            // From inside "a" to the start of the "d" line, caret first.
            selection: (10, 1),
            ..Default::default()
        };
        assert!(indent_lines(&mut text, &mut st, false));
        // Empty lines stay empty, and the line the selection only reaches
        // the start of is left alone.
        assert_eq!(text, "  a\n    b\n\n   c\nd");
        assert_eq!(&text[st.selection.1..st.selection.0], "\n    b\n\n   c\n");

        assert!(indent_lines(&mut text, &mut st, true));
        assert_eq!(text, "a\n  b\n\n c\nd");
        assert_eq!(st.selection, (10, 1));
        // Outdenting removes what is there: two spaces, one space, nothing.
        assert!(indent_lines(&mut text, &mut st, true));
        assert_eq!(text, "a\nb\n\nc\nd");
        assert!(!indent_lines(&mut text, &mut st, true));
        assert_eq!(st.undo.len(), 3, "one undo step per change");

        // With no selection, Shift+Tab outdents the caret's line and keeps
        // the caret on the same character.
        let mut text = String::from("x\n\ty = 1");
        let mut st = EditState::default();
        st.set_caret(5);
        assert!(indent_lines(&mut text, &mut st, true));
        assert_eq!((text.as_str(), st.selection), ("x\ny = 1", (4, 4)));
    }

    #[test]
    fn undo_restores_text_and_caret_and_redo_reapplies() {
        let mut text = String::from("abc");
        let mut st = EditState::default();
        st.set_caret(3);
        push_undo(&mut st, &text);
        st.selection = (0, 3);
        replace_selection(&mut text, &mut st, "x");
        assert_eq!(text, "x");
        let (t, sel) = st.undo.pop().unwrap();
        st.redo.push((
            Rc::from(std::mem::replace(&mut text, t.to_string())),
            st.selection,
        ));
        st.selection = sel;
        assert_eq!((text.as_str(), st.selection), ("abc", (3, 3)));
    }

    #[test]
    fn undo_history_is_bounded_by_steps_and_by_bytes() {
        let mut st = EditState::default();
        for _ in 0..UNDO_STEPS + 50 {
            push_undo(&mut st, "short");
        }
        assert_eq!(st.undo.len(), UNDO_STEPS);
        // A 3 MiB script keeps five steps of history, not two hundred.
        let script = "x".repeat(3 << 20);
        let mut st = EditState::default();
        for _ in 0..40 {
            push_undo(&mut st, &script);
        }
        assert_eq!(st.undo.len(), 5);
        // One step larger than the whole budget is still undoable.
        let mut st = EditState::default();
        push_undo(&mut st, &"x".repeat(UNDO_BYTES + 1));
        assert_eq!(st.undo.len(), 1);
    }
}
