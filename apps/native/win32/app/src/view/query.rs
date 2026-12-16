//! The query tab: toolbar (title, status, Refresh, Run), the SQL or Redis
//! editor with line numbers, highlighting, the active-statement band and
//! keyword completion, the history panel, and the results grid.

use std::cell::RefCell;
use std::rc::Rc;

use dbm_core::models::DatabaseEngine;
use dbm_core::sql_complete::complete as complete_sql;
use dbm_core::sql_text::{
    ExecutionKind, ExecutionTarget, TokenKind, csv_document, execution_target, highlight,
};
use dbm_ui::a11y::{Node, Role};
use dbm_ui::icons::{self, Icon};
use dbm_ui::input::{Key, Modifiers};
use dbm_ui::text_edit::{EditState, LineSpan, TextEdit, layout_lines, line_of, locate};
use dbm_ui::widgets::{copy_icon_button, icon_button, primary_button, secondary_button};
use dbm_ui::{
    Color32, CursorIcon, Dir, Id, Layer, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, Vec2, pos2,
    theme, vec2,
};
use uuid::Uuid;

use super::grid;
use crate::messages;
use crate::state::{Completion, RequestKind, Workbench};

const GUTTER_TEXT: Color32 = Color32::from_rgb(0x5c, 0x5c, 0x62);
const EDITOR_MARGIN: Vec2 = Vec2 { x: 4.0, y: 2.0 };
const DEFAULT_COLUMN_WIDTH: f32 = 170.0;

fn editor_font() -> dbm_ui::Font {
    theme::ui(12.5)
}

type SpansKey = (u64, bool, u64, usize);
type LinesKey = (u64, u64, usize);

struct TargetCache {
    key: (u64, bool, u64, usize, usize, usize),
    target: Option<Rc<ExecutionTarget>>,
}

thread_local! {
    /// The last highlighted script and its colour spans; tokenizing runs
    /// only when the tab's SQL revision changes.
    static SPANS: RefCell<Option<(SpansKey, Rc<[(usize, Color32)]>)>> =
        const { RefCell::new(None) };
    /// The last execution target, cached across toolbar and active-band passes.
    static TARGET: RefCell<Option<TargetCache>> = const { RefCell::new(None) };
    /// Cached line spans for the active SQL tab.
    static LINES: RefCell<Option<(LinesKey, Rc<[LineSpan]>)>> = const { RefCell::new(None) };
}

pub(super) fn evict_tab_caches(tab_id: u64) {
    SPANS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.as_ref().is_some_and(|(key, _)| key.0 == tab_id) {
            *cache = None;
        }
    });
    TARGET.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.as_ref().is_some_and(|entry| entry.key.0 == tab_id) {
            *cache = None;
        }
    });
    LINES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.as_ref().is_some_and(|(key, _)| key.0 == tab_id) {
            *cache = None;
        }
    });
}

fn cached_execution_target(
    tab_id: u64,
    engine: DatabaseEngine,
    revision: u64,
    text: &str,
    from: usize,
    to: usize,
) -> Option<Rc<ExecutionTarget>> {
    let key = (
        tab_id,
        engine == DatabaseEngine::Redis,
        revision,
        text.len(),
        from,
        to,
    );
    TARGET.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(entry) = cache.as_ref()
            && entry.key == key
        {
            return entry.target.clone();
        }
        let target = execution_target(engine, text, from, to).map(Rc::new);
        *cache = Some(TargetCache {
            key,
            target: target.clone(),
        });
        target
    })
}

fn spans(tab_id: u64, engine: DatabaseEngine, revision: u64, text: &str) -> Rc<[(usize, Color32)]> {
    let key = (
        tab_id,
        engine == DatabaseEngine::Redis,
        revision,
        text.len(),
    );
    SPANS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((cached, spans)) = cache.as_ref()
            && *cached == key
        {
            return Rc::clone(spans);
        }
        let mut out = Vec::new();
        for token in highlight(engine, text) {
            let color = match token.kind {
                TokenKind::Keyword => Color32::from_rgb(0xc6, 0x9c, 0xff),
                TokenKind::String => Color32::from_rgb(0x9f, 0xd8, 0x8a),
                TokenKind::Number => Color32::from_rgb(0xf0, 0xb1, 0x4c),
                TokenKind::Comment => theme::FAINT,
                TokenKind::QuotedIdentifier => theme::ACCENT_TEXT,
            };
            out.push((token.from, color));
            out.push((token.to, theme::TEXT));
        }
        let spans: Rc<[(usize, Color32)]> = out.into();
        *cache = Some((key, Rc::clone(&spans)));
        spans
    })
}

fn cached_lines(tab_id: u64, revision: u64, text: &str) -> Rc<[LineSpan]> {
    let key = (tab_id, revision, text.len());
    LINES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((cached, lines)) = cache.as_ref()
            && *cached == key
        {
            return Rc::clone(lines);
        }
        let lines: Rc<[LineSpan]> = layout_lines(text, true).into();
        *cache = Some((key, Rc::clone(&lines)));
        lines
    })
}

impl Workbench {
    pub(super) fn query_ui(&mut self, ui: &mut Ui, rect: Rect, tab_id: u64) {
        let Some(tab) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .map(crate::state::Tab::without_sql)
        else {
            return;
        };
        let engine = self.engine(tab.profile_id);
        let redis = engine == DatabaseEngine::Redis;
        let running = self.busy(RequestKind::Query, Some(tab_id));
        let exporting = self.exporting(tab_id);
        let target = self.tabs.iter().find(|t| t.id == tab_id).and_then(|t| {
            cached_execution_target(
                tab_id,
                engine,
                t.sql_revision,
                &t.sql,
                t.selection.0,
                t.selection.1,
            )
        });
        let run_label = match target.as_ref().map(|t| t.kind) {
            Some(ExecutionKind::Selection) => "Run selection",
            _ if redis => "Run command",
            _ => "Run statement",
        };
        let selection_target = target
            .as_ref()
            .filter(|t| t.kind == ExecutionKind::Selection);
        let embedded_dirty = self.tab_dirty(tab_id);
        let mut run: Option<(String, bool)> = None;
        let run_tip = if redis {
            "Run the selected command (Ctrl+Enter)"
        } else {
            "Run the selected SQL (Ctrl+Enter)"
        };

        // Toolbar.
        let (toolbar, rest) = rect.split_top(theme::TOOLBAR_HEIGHT);
        {
            let mut row = ui.child(toolbar.inset(14.0, 0.0, 14.0, 0.0), Dir::Left);
            let label = if running && self.pending_label(tab_id) == Some("Running query") {
                "Running…"
            } else {
                run_label
            };
            // "Running…" keeps the idle label's width, so Refresh and the
            // title don't shift while a query runs.
            let idle_width = primary_button(run_label)
                .icon(Icon::Play)
                .shortcut("Ctrl+Enter")
                .width(&row);
            let clicked = primary_button(label)
                .icon(Icon::Play)
                .shortcut("Ctrl+Enter")
                .min_width(idle_width)
                .enabled(!running && !exporting && target.is_some())
                .id(Id::new(("run", tab_id)))
                .show(&mut row)
                .on_any_hover_text(run_tip)
                .clicked;
            if clicked {
                run = target.as_ref().map(|t| (t.sql.clone(), false));
                // The click took the keyboard from the editor; give it back.
                self.focus_editor = Some(tab_id);
            }
            let refresh_label = if running && self.pending_label(tab_id) == Some("Refreshing query")
            {
                "Refreshing…"
            } else {
                "Refresh"
            };
            let tip = if tab.last_executed.is_some() {
                "Run the last statement again"
            } else {
                "Run a statement first to enable refresh"
            };
            let refresh = secondary_button(refresh_label)
                .icon(Icon::Refresh)
                .enabled(!running && !exporting && tab.last_executed.is_some() && !embedded_dirty)
                .id(Id::new(("refresh", tab_id)))
                .show(&mut row)
                .on_any_hover_text(tip);
            if refresh.clicked {
                run = tab
                    .last_executed
                    .as_deref()
                    .map(|sql| (sql.to_owned(), true));
                self.focus_editor = Some(tab_id);
            }
            let left = row.available_rect();
            let mut l = row.child(left, Dir::Right);
            l.spacing.x = 10.0;
            let font = theme::bold(15.0);
            let (title, _) = l.ctx.fonts.truncate(&tab.title, font, l.available_width());
            l.label(&title, font, theme::TEXT_STRONG);
            let failed = self
                .query_errors
                .get(&tab_id)
                .is_some_and(|m| m.kind == messages::Kind::Error);
            if let Some(result) = self
                .query_results
                .get(&tab_id)
                .filter(|_| !running && !failed)
            {
                let mut status = format!("Query completed in {} ms", result.duration_ms);
                if tab.embedded.is_none() {
                    status.push_str(&format!(
                        " · {} rows",
                        theme::count(result.row_count as u64)
                    ));
                    if let Some(affected) = result.affected_rows {
                        status.push_str(&format!(" · {} affected", theme::count(affected)));
                    }
                }
                let (r, elided) = l.label_truncated(&status, theme::ui(11.5), theme::MUTED);
                if elided {
                    let id = l.make_id("status");
                    let _ = l.interact(r, id, Sense::HOVER).on_hover_text(status);
                }
            }
        }

        // Editor panel, resizable at its bottom edge (140 px up to 120 px
        // above the bottom).
        let max_h = (rest.height() - 120.0).max(160.0);
        let height = self
            .editor_heights
            .get(&tab_id)
            .copied()
            .unwrap_or(260.0)
            .clamp(140.0, max_h);
        let (panel, below) = rest.split_top(height);
        let inner = panel.inset(14.0, 0.0, 14.0, 12.0);
        let history_w = self
            .history_widths
            .get(&tab_id)
            .copied()
            .unwrap_or(250.0)
            .clamp(200.0, 460.0);
        let (history, card) = inner.split_right(history_w + 10.0);
        let history = history.with_min_x(history.left() + 10.0);
        {
            let mut p = ui.painter();
            p.rect(card, 10.0, theme::BG, Stroke::new(1.0, theme::BORDER));
            p.rect(
                history,
                10.0,
                theme::CHROME,
                Stroke::new(1.0, theme::BORDER),
            );
        }
        // History width: drag its left edge.
        let hedge = Rect::from_ltrb(
            history.left() - 7.0,
            history.top(),
            history.left() - 2.0,
            history.bottom(),
        );
        let hr = ui.interact(
            hedge,
            Id::new(("history-resize", tab_id)),
            Sense::DRAG.unfocusable(),
        );
        if hr.hovered || hr.dragged {
            ui.ctx.set_cursor(CursorIcon::ResizeHorizontal);
        }
        if hr.dragged {
            self.history_widths
                .insert(tab_id, (history_w - hr.drag_delta.x).clamp(200.0, 460.0));
        }
        if let Some(sql) = self.history_ui(ui, history, tab.profile_id)
            && let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab_id)
        {
            t.selection = (sql.len(), sql.len());
            // One undo step, so Ctrl+Z brings back what the pick replaced.
            EditState::with_mut(ui, Id::new(("sql-editor", tab_id)), |st| {
                st.replace_all(&mut t.sql, sql);
            });
            t.bump_sql();
            self.focus_editor = Some(tab_id);
        }
        let card_inner = card.shrink(1.0);
        let (hint, editor_rect) = card_inner.split_bottom(28.0);
        {
            let mut p = ui.painter();
            p.rect_filled(hint, dbm_ui::Radius::bottom(9.0), theme::CHROME);
            p.hline(
                hint.left()..=hint.right(),
                hint.top() + 0.5,
                Stroke::new(1.0, theme::HAIRLINE),
            );
            let text = if redis {
                "Ctrl+Enter runs the outlined command or selection. Results show up to 10,000 rows."
            } else {
                "Ctrl+Enter runs the outlined statement or selection. Results show up to 10,000 rows."
            };
            p.text_truncated(
                hint.left() + 10.0,
                hint.center().y,
                text,
                theme::ui(11.5),
                theme::FAINT,
                hint.width() - 20.0,
            );
        }
        if let Some(sql) =
            self.sql_editor(ui, editor_rect.inset(0.0, 6.0, 6.0, 0.0), tab_id, engine)
        {
            run = Some((sql, false));
        }
        // `.editor-selection-run`: floats top-right while text is selected.
        if let Some(sel) = selection_target {
            let b = primary_button("Run selection")
                .icon(Icon::Play)
                .enabled(!running && !exporting)
                .id(Id::new(("selection-run", tab_id)));
            let w = b.width(ui);
            let r = Rect::from_min_size(
                pos2(card.right() - 10.0 - w, card.top() + 8.0),
                vec2(w, 30.0),
            );
            ui.painter()
                .shadow(r, 6.0, vec2(0.0, 6.0), 18.0, Color32::from_black_alpha(90));
            if b.show_in(ui, r).on_any_hover_text(run_tip).clicked {
                run = Some((sel.sql.clone(), false));
            }
        }
        // The resize edge between editor and results: a 12 px grab area
        // and a small grip.
        let grab = Rect::from_ltrb(
            panel.left(),
            panel.bottom() - 6.0,
            panel.right(),
            panel.bottom() + 6.0,
        );
        let gr = ui.interact(
            grab,
            Id::new(("editor-resize", tab_id)),
            Sense::DRAG.unfocusable(),
        );
        if gr.hovered || gr.dragged {
            ui.ctx.set_cursor(CursorIcon::ResizeVertical);
        }
        if gr.dragged {
            self.editor_heights
                .insert(tab_id, (height + gr.drag_delta.y).clamp(140.0, max_h));
        }
        {
            let mut p = ui.painter();
            let line = if gr.hovered || gr.dragged {
                theme::ACCENT
            } else {
                theme::BORDER
            };
            p.hline(
                panel.left()..=panel.right(),
                panel.bottom() - 0.5,
                Stroke::new(1.0, line),
            );
            p.rect_filled(
                Rect::from_center_size(pos2(panel.center().x, panel.bottom()), vec2(36.0, 3.0)),
                1.5,
                theme::FAINT,
            );
        }

        if let Some((sql, refresh)) = run {
            self.run_query(tab_id, sql, refresh, false);
        }

        let mut c = ui.child(below, Dir::Down);
        c.spacing.y = 0.0;
        if let Some(error) = self.query_errors.get(&tab_id).cloned() {
            match error.opacity(c.ctx, self.now) {
                None => {
                    self.query_errors.remove(&tab_id);
                }
                Some(opacity) => match messages::inline(&mut c, &error, opacity) {
                    messages::Response::Dismiss => {
                        self.query_errors.remove(&tab_id);
                    }
                    messages::Response::Open => {
                        if let Some((path, _)) = &error.export {
                            c.ctx.open_url(&path.to_string_lossy());
                        }
                    }
                    messages::Response::Reveal => {
                        if let Some((path, _)) = &error.export {
                            crate::platform::reveal_path(path);
                        }
                    }
                    messages::Response::None => {}
                },
            }
        }
        let results = c.available_rect();
        self.query_result_ui(&mut c, results, tab_id, tab.profile_id);
    }

    /// The code editor. Returns SQL to run when Command/Ctrl+Enter is pressed.
    fn sql_editor(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        tab_id: u64,
        engine: DatabaseEngine,
    ) -> Option<String> {
        let editor_id = Id::new(("sql-editor", tab_id));
        if self.focus_editor == Some(tab_id) && !self.modal_open() {
            self.focus_editor = None;
            ui.ctx.request_focus(editor_id);
        }
        let focused = ui.ctx.has_focus(editor_id);
        // Also with nothing focused (after a click on a button or the grid),
        // so Ctrl+Enter never silently does nothing on a query tab.
        let run_pressed = (focused || ui.ctx.focused().is_none())
            && !self.modal_open()
            && ui.ctx.consume_key(Modifiers::COMMAND, Key::Enter);
        let explicit_complete =
            focused && !self.modal_open() && ui.ctx.consume_key(Modifiers::COMMAND, Key::Space);
        let completion_scroll_id = editor_id.with("completion-scroll");
        let item_h = 24.0;
        let max_visible_rows = 9usize;
        let mut completion = self
            .completion
            .take()
            .filter(|c| c.tab == tab_id && focused);
        // Completion keys are handled before the editor sees them.
        let mut accept = None;
        if let Some(open) = &mut completion {
            let none = Modifiers::NONE;
            if ui.ctx.consume_key(none, Key::Escape) {
                open.items.clear();
            } else {
                let count = open.items.len().max(1);
                let mut moved = false;
                if ui.ctx.consume_key(none, Key::ArrowDown) {
                    open.selected = (open.selected + 1) % count;
                    moved = true;
                }
                if ui.ctx.consume_key(none, Key::ArrowUp) {
                    open.selected = (open.selected + count - 1) % count;
                    moved = true;
                }
                if moved {
                    let st = ScrollArea::state(ui, completion_scroll_id);
                    let visible_h = open.items.len().min(max_visible_rows) as f32 * item_h;
                    let row_top = open.selected as f32 * item_h;
                    let row_bottom = row_top + item_h;
                    let mut y = st.offset.y;
                    if row_top < y {
                        y = row_top;
                    } else if row_bottom > y + visible_h {
                        y = (row_bottom - visible_h).max(0.0);
                    }
                    ScrollArea::set_offset(ui, completion_scroll_id, vec2(0.0, y));
                }
                if ui.ctx.consume_key(none, Key::Enter) || ui.ctx.consume_key(none, Key::Tab) {
                    accept = Some(open.selected);
                }
            }
        }
        let profile_id = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| t.profile_id);
        let catalog = profile_id.and_then(|id| self.catalogs.get(&id).cloned());
        let tab = self.tabs.iter_mut().find(|t| t.id == tab_id)?;
        let end = tab.selection.1.min(tab.sql.len());
        let accepted = accept.zip(completion.as_ref()).and_then(|(index, open)| {
            let replaceable = open.start <= end && tab.sql.is_char_boundary(open.start);
            Some((open.start, open.items.get(index)?.insert_text.clone())).filter(|_| replaceable)
        });
        if let Some((start, word)) = accepted {
            EditState::with_mut(ui, editor_id, |st| {
                st.replace_range(&mut tab.sql, start..end, &word);
            });
            let cursor = start + word.len();
            tab.selection = (cursor, cursor);
            tab.bump_sql();
            completion = None;
        }
        completion = completion.filter(|c| !c.items.is_empty());

        let font = editor_font();
        let lh = font.line_height();
        let digits_of = |n: usize| (n.max(1).ilog10() + 1) as usize;
        let line_count_key = editor_id.with("line-count");
        let guessed_lines = ui
            .ctx
            .data::<usize>(line_count_key)
            .unwrap_or_else(|| tab.sql.as_bytes().iter().filter(|&&b| b == b'\n').count() + 1);
        let guessed_digits = digits_of(guessed_lines);
        // Gutter: right-aligned numbers left of a hairline.
        let gutter_w = 12.0 + guessed_digits as f32 * ui.ctx.fonts.advance('9', font) + 10.0;
        let (gutter, text_rect) = rect.split_left(gutter_w);
        let rev = tab.sql_revision;
        let was_empty = tab.sql.trim().is_empty();
        let colors = move |text: &str, effective: Option<u64>| {
            spans(tab_id, engine, effective.unwrap_or(rev), text)
        };
        let previous = tab.selection;
        let bg_mark = ui.paint_mark();
        let out = TextEdit::multiline(editor_id, &mut tab.sql)
            .font(font)
            .frameless()
            .margin(EDITOR_MARGIN.x, EDITOR_MARGIN.y)
            .colors(&colors)
            .revision(rev)
            .name("SQL editor")
            .show_in(ui, text_rect);
        tab.selection = out.selection;
        if out.response.changed {
            tab.bump_sql();
        }
        let lines = out
            .lines
            .unwrap_or_else(|| cached_lines(tab_id, tab.sql_revision, &tab.sql));
        let line_count = lines.len();
        if line_count != guessed_lines {
            ui.ctx.insert_data(line_count_key, line_count);
        }
        let scroll = out.scroll;
        let origin = out.text_origin;
        let full_width = Rect::from_ltrb(text_rect.left(), 0.0, rect.right(), 0.0);
        // Paint gutter and active-line/statement bands after TextEdit using its
        // fresh scroll/selection, then reorder them behind TextEdit's shapes so
        // scrolling and caret movement stay single-pass.
        let before_bg = ui.paint_mark();
        let is_focused = focused || ui.ctx.has_focus(editor_id);
        {
            let clip = rect;
            let mut p = ui.painter_at(clip);
            p.vline(
                gutter.right() - 4.5,
                rect.top()..=rect.bottom(),
                Stroke::new(1.0, theme::HAIRLINE),
            );
            let first = ((scroll.y / lh).floor().max(0.0)) as usize;
            let visible = (rect.height() / lh).ceil() as usize + 2;
            let mut label = String::with_capacity(8);
            for n in first..(first + visible).min(line_count) {
                use std::fmt::Write;
                label.clear();
                let _ = write!(&mut label, "{}", n + 1);
                let w = p.fonts().width(&label, font);
                p.text(
                    pos2(gutter.right() - 10.0 - w, origin.y + n as f32 * lh),
                    &label,
                    font,
                    GUTTER_TEXT,
                );
            }
            let row_y = |line: usize| origin.y + line as f32 * lh;
            // `.cm-activeLine`: the caret's row, while focused.
            if is_focused {
                let line = line_of(&lines, tab.selection.1.min(tab.sql.len()));
                p.rect_filled(
                    Rect::from_ltrb(
                        full_width.left(),
                        row_y(line),
                        full_width.right(),
                        row_y(line) + lh,
                    ),
                    0.0,
                    Color32::from_white_alpha(6),
                );
            }
            // `.cm-active-sql-line`: a band, a left bar and hairlines around
            // the statement Ctrl+Enter would run.
            let (from, to) = tab.selection;
            if from == to
                && let Some(t) =
                    cached_execution_target(tab_id, engine, tab.sql_revision, &tab.sql, from, to)
            {
                let a = line_of(&lines, t.from);
                let b = line_of(&lines, t.to);
                let band = Rect::from_ltrb(
                    full_width.left(),
                    row_y(a),
                    full_width.right(),
                    row_y(b) + lh,
                );
                let accent = |alpha: f32| theme::ACCENT.gamma_multiply(alpha);
                p.rect_filled(band, 0.0, accent(0.05));
                p.hline(
                    band.left()..=band.right(),
                    band.top() + 0.5,
                    Stroke::new(1.0, accent(0.2)),
                );
                p.hline(
                    band.left()..=band.right(),
                    band.bottom() - 0.5,
                    Stroke::new(1.0, accent(0.2)),
                );
                p.rect_filled(
                    Rect::from_min_size(
                        pos2(text_rect.left() - 1.0, band.top()),
                        vec2(2.0, band.height()),
                    ),
                    0.0,
                    accent(0.5),
                );
            }
        }
        let painted_bg = ui.paint_mark() - before_bg;
        ui.move_last_behind(bg_mark, painted_bg);
        let digits_changed = digits_of(line_count) != guessed_digits;
        let selection_mode_changed =
            (out.selection.0 == out.selection.1) != (previous.0 == previous.1);
        let empty_changed = out.response.changed && (was_empty != tab.sql.trim().is_empty());
        if digits_changed || selection_mode_changed || empty_changed {
            ui.ctx.request_rerun();
        }
        // Open or refine schema-aware completion after typing or Ctrl+Space.
        let (from, to) = tab.selection;
        if (out.response.changed || explicit_complete) && from == to {
            completion = complete_sql(engine, &tab.sql, to, catalog.as_deref(), explicit_complete)
                .map(|result| {
                    ScrollArea::set_offset(ui, completion_scroll_id, Vec2::ZERO);
                    Completion {
                        tab: tab_id,
                        start: result.replace_from,
                        items: result.items,
                        selected: 0,
                    }
                });
        } else if (out.response.changed || tab.selection != previous) && !explicit_complete {
            completion = None;
        }
        if let Some(open) = &completion {
            let (line, x) = locate(&ui.ctx.fonts, &tab.sql, &lines, font, to);
            let o = out.text_origin;
            let screen = ui.ctx.screen_rect();
            let detail_font = theme::ui(11.0);
            let visible_rows = open.items.len().min(max_visible_rows);
            let content_w = open
                .items
                .iter()
                .take(24)
                .map(|item| {
                    let lw = ui.ctx.fonts.width(&item.label, font);
                    let dw = if item.detail.is_empty() {
                        0.0
                    } else {
                        ui.ctx.fonts.width(&item.detail, detail_font) + 16.0
                    };
                    lw + dw + 28.0
                })
                .fold(280.0_f32, f32::max);
            let max_w = (screen.width() - 16.0).clamp(220.0, 540.0);
            let popup_w = content_w.clamp(280.0_f32.min(max_w), max_w);
            let size = vec2(popup_w, visible_rows as f32 * item_h + 8.0);
            let pad = 6.0;
            let px = (o.x + x).clamp(
                screen.left() + pad,
                (screen.right() - size.x - pad).max(screen.left() + pad),
            );
            let below_y = o.y + (line + 1) as f32 * lh + 2.0;
            let above_y = o.y + line as f32 * lh - size.y - 2.0;
            let py = if below_y + size.y <= screen.bottom() - pad {
                below_y
            } else if above_y >= screen.top() + pad {
                above_y
            } else {
                below_y.clamp(
                    screen.top() + pad,
                    (screen.bottom() - size.y - pad).max(screen.top() + pad),
                )
            };
            let area = Rect::from_min_size(Pos2 { x: px, y: py }, size);
            // Keep editor focus while clicking inside the completion popup so
            // end_frame does not drop focus and destroy it before the pick.
            if ui.ctx.press().is_some_and(|p| area.contains(p)) {
                ui.ctx.request_focus(editor_id);
            }
            let mut picked = None;
            ui.area(Layer::Popup, area, |ui| {
                let _ = ui.interact(area, editor_id.with("completion-bg"), Sense::HOVER);
                ui.painter().shadow(
                    area,
                    6.0,
                    vec2(0.0, 10.0),
                    28.0,
                    Color32::from_black_alpha(120),
                );
                ui.painter().rect(
                    area,
                    6.0,
                    theme::POPOVER,
                    Stroke::new(1.0, theme::BORDER_STRONG),
                );
                let inner = area.shrink(4.0);
                let mut list_ui = ui.child(inner, Dir::Down);
                list_ui.spacing.y = 0.0;
                ScrollArea::vertical(completion_scroll_id)
                    .max_height(inner.height())
                    .show_rows(&mut list_ui, item_h, open.items.len(), |ui, range| {
                        for index in range {
                            let item = &open.items[index];
                            let r = ui.allocate(vec2(ui.available_width(), item_h));
                            let id = editor_id.with(("completion", index));
                            let resp = ui.interact(r, id, Sense::CLICK.unfocusable());
                            let selected = index == open.selected;
                            ui.a11y_with(|| {
                                let name = if item.detail.is_empty() {
                                    item.label.clone()
                                } else {
                                    format!("{} ({})", item.label, item.detail)
                                };
                                let mut node = Node::new(id.0, Role::ListItem, name, r);
                                node.selected = Some(selected);
                                node
                            });
                            let mut p = ui.painter();
                            if selected {
                                p.rect_filled(r, 4.0, theme::ACCENT_STRONG);
                            } else if resp.hovered {
                                p.rect_filled(r, 4.0, Color32::from_white_alpha(16));
                            }
                            let detail_max = (r.width() * 0.42).max(60.0);
                            let detail_w = if item.detail.is_empty() {
                                0.0
                            } else {
                                p.fonts().width(&item.detail, detail_font).min(detail_max)
                            };
                            let label_max = (r.width()
                                - 16.0
                                - if detail_w > 0.0 { detail_w + 10.0 } else { 0.0 })
                            .max(40.0);
                            p.text_truncated(
                                r.left() + 8.0,
                                r.center().y,
                                &item.label,
                                font,
                                if selected {
                                    Color32::WHITE
                                } else {
                                    theme::TEXT
                                },
                                label_max,
                            );
                            if !item.detail.is_empty() {
                                p.text_truncated(
                                    r.right() - 8.0 - detail_w,
                                    r.center().y,
                                    &item.detail,
                                    detail_font,
                                    if selected {
                                        Color32::from_white_alpha(200)
                                    } else {
                                        theme::FAINT
                                    },
                                    detail_max,
                                );
                            }
                            if resp.pressed || resp.clicked {
                                picked = Some(index);
                            }
                        }
                    });
            });
            if let Some(index) = picked
                && open.start <= to
                && tab.sql.is_char_boundary(open.start)
                && let Some(word) = open.items.get(index).map(|i| i.insert_text.clone())
            {
                EditState::with_mut(ui, editor_id, |st| {
                    st.replace_range(&mut tab.sql, open.start..to, &word);
                });
                let cursor = open.start + word.len();
                tab.selection = (cursor, cursor);
                tab.bump_sql();
                ui.ctx.request_focus(editor_id);
                ui.ctx.request_rerun();
                completion = None;
            }
        }
        self.completion = completion;
        let tab = self.tabs.iter().find(|t| t.id == tab_id)?;
        if run_pressed {
            let (from, to) = tab.selection;
            return cached_execution_target(tab_id, engine, tab.sql_revision, &tab.sql, from, to)
                .map(|t| t.sql.clone());
        }
        None
    }

    /// History for the tab's profile and database. Returns SQL the user picked.
    fn history_ui(&mut self, ui: &mut Ui, rect: Rect, profile: Uuid) -> Option<String> {
        let database = self
            .workspaces
            .get(&profile)
            .map(|w| w.profile.default_database.clone())
            .unwrap_or_default();
        let key = (profile, database);
        self.ensure_history(profile);
        let entries = self.histories.get(&key).map_or(&[][..], Vec::as_slice);
        let entries = &entries[..entries.len().min(100)];
        let (head, body) = rect.split_top(36.0);
        {
            let mut p = ui.painter();
            p.text_mid(
                head.left() + 12.0,
                head.center().y,
                "History",
                theme::bold(12.0),
                theme::SECONDARY,
            );
            let count = theme::count(entries.len() as u64);
            let w = p.fonts().width(&count, theme::ui(11.5));
            p.text_mid(
                head.right() - 12.0 - w,
                head.center().y,
                &count,
                theme::ui(11.5),
                theme::FAINT,
            );
            p.hline(
                head.left()..=head.right(),
                head.bottom() - 0.5,
                Stroke::new(1.0, theme::BORDER),
            );
        }
        if entries.is_empty() {
            let redis = self
                .workspaces
                .get(&profile)
                .is_some_and(|w| w.profile.engine == DatabaseEngine::Redis);
            let mut c = ui.child(body.shrink(12.0), Dir::Down);
            c.label_wrapped(
                if redis {
                    "Run a command to start history."
                } else {
                    "Run a query to start history."
                },
                theme::ui(12.5),
                theme::FAINT,
                false,
            );
            return None;
        }
        let mut picked = None;
        let list = body.inset(0.0, 4.0, 0.0, 1.0);
        let mut c = ui.child(list, Dir::Down);
        c.set_clip(list);
        c.spacing.y = 0.0;
        ScrollArea::vertical(Id::new(("history-scroll", profile))).show_rows(
            &mut c,
            48.0,
            entries.len(),
            |ui, rows| {
                for item in &entries[rows] {
                    let entry = &item.entry;
                    let outer = ui.allocate_row(48.0);
                    let rect = outer.shrink2(vec2(4.0, 0.0));
                    let id = item.id;
                    let response = ui.interact(rect, id, Sense::CLICK).on_hover_text_with(|| {
                        format!("{} ms\n\n{}", entry.duration_ms, entry.sql)
                    });
                    ui.a11y_with(|| {
                        let mut node = Node::new(id.0, Role::ListItem, &entry.sql, rect);
                        node.focusable = true;
                        node
                    });
                    let hovered = response.hovered;
                    let mut p = ui.painter();
                    if hovered {
                        p.rect_filled(rect, 6.0, Color32::from_white_alpha(15));
                    }
                    let (glyph, color) = if entry.success {
                        (Icon::Check, theme::SUCCESS)
                    } else {
                        (Icon::Alert, theme::DANGER)
                    };
                    icons::paint(
                        &mut p,
                        Rect::from_center_size(
                            rect.left_top() + vec2(16.0, 16.0),
                            Vec2::splat(12.0),
                        ),
                        glyph,
                        color,
                    );
                    let text_left = rect.left() + 30.0;
                    let font = theme::ui(11.5);
                    p.text_truncated(
                        text_left,
                        rect.top() + 9.0 + font.line_height() / 2.0,
                        &item.one_line,
                        font,
                        if hovered {
                            theme::TEXT
                        } else {
                            theme::SECONDARY
                        },
                        rect.right() - text_left - 10.0,
                    );
                    p.text(
                        pos2(text_left, rect.top() + 29.0),
                        &item.time_label,
                        theme::ui(11.0),
                        theme::FAINT,
                    );
                    if response.clicked {
                        picked = Some(entry.sql.clone());
                    }
                }
            },
        );
        picked
    }

    fn query_result_ui(&mut self, ui: &mut Ui, rect: Rect, tab_id: u64, profile: Uuid) {
        let Some(result) = self.query_results.get(&tab_id) else {
            let text = "Results will appear here.";
            let w = ui.ctx.fonts.width(text, theme::ui(12.5));
            ui.painter().text_mid(
                rect.center().x - w / 2.0,
                rect.center().y,
                text,
                theme::ui(12.5),
                theme::FAINT,
            );
            return;
        };
        if self.tables.contains_key(&tab_id) {
            self.table_ui(ui, rect, tab_id, profile, true);
            return;
        }
        let mut c = ui.child(rect, Dir::Down);
        c.spacing.y = 0.0;
        for notice in &result.notices {
            let mut row = c.child(c.available_rect().inset(14.0, 6.0, 14.0, 0.0), Dir::Down);
            let r = row.label_wrapped(notice, theme::ui(11.5), theme::MUTED, false);
            c.advance_past(r.expand(0.0).with_max_y(r.bottom() + 6.0));
        }
        if result.columns.is_empty() {
            // `.query-empty`: a statement with no result set.
            let text = "Statement completed without a result set.";
            let w = c.ctx.fonts.width(text, theme::ui(12.5));
            c.painter().text_mid(
                rect.center().x - w / 2.0,
                rect.center().y,
                text,
                theme::ui(12.5),
                theme::FAINT,
            );
            return;
        }
        let enabled = !self.busy(RequestKind::Query, Some(tab_id)) && !self.exporting(tab_id);
        let rows = result.rows.len() as u64;
        let truncated = result.truncated;
        c.add_space(6.0);
        let bar = c.allocate_row(28.0).inset(14.0, 0.0, 14.0, 0.0);
        let (copy, export) = {
            let mut row = c.child(bar, Dir::Right);
            let was_enabled = row.is_enabled();
            row.set_enabled(enabled);
            let copy = copy_icon_button(
                &mut row,
                enabled,
                Id::new(("query-copy", tab_id)),
                Some(&format!("Copy results ({})", theme::count(rows))),
                "Copy results as CSV with headers",
            )
            .clicked;
            let saving = if self.exporting(tab_id) {
                "Saving…"
            } else {
                "Save CSV"
            };
            let export = icon_button(
                &mut row,
                Icon::Download,
                Some(saving),
                "Save the displayed query results to a CSV file",
            )
            .clicked;
            row.replace_enabled(was_enabled);
            if truncated {
                row.label(
                    &format!("Showing first {} rows.", theme::count(rows)),
                    theme::ui(11.5),
                    theme::MODIFIED,
                );
            }
            (copy, export)
        };
        c.add_space(6.0);
        if copy {
            let columns: Vec<_> = result.columns.iter().map(|c| c.name.clone()).collect();
            c.ctx.copy_text(&csv_document(&columns, &result.rows));
            let noun = if rows == 1 { "row" } else { "rows" };
            self.show_toast(
                format!("Copied {} result {noun} as CSV.", theme::count(rows)),
                true,
            );
        }
        let grid_rect = c.available_rect().inset(14.0, 0.0, 14.0, 12.0);
        let result = self.query_results.get(&tab_id).expect("checked above");
        let numeric: Vec<bool> = result
            .columns
            .iter()
            .map(|c| dbm_core::cell_values::numeric_column(&c.data_type))
            .collect();
        let widths_id = Id::new(("result-widths", tab_id));
        let col_count = result.columns.len();
        let mut widths = std::mem::take(c.ctx.data_mut::<Vec<f32>>(widths_id, Vec::new));
        if widths.len() != col_count {
            // Like the desktop's auto-width table, columns share the full
            // width when they would otherwise leave it empty.
            let w = ((grid_rect.width() - 2.0) / col_count as f32).max(DEFAULT_COLUMN_WIDTH);
            widths.clear();
            widths.resize(col_count, w);
        }
        let mut cell_copied = false;
        {
            let mut g = c.child(grid_rect, Dir::Down);
            g.set_clip(grid_rect.shrink(1.0));
            let columns = &result.columns;
            let rows = &result.rows;
            grid::grid(
                &mut g,
                grid_rect.shrink(1.0),
                Id::new(("result", tab_id)),
                &mut widths,
                rows.len(),
                |ui, column, r| grid::static_header(ui, r, &columns[column].name, numeric[column]),
                |_, _, _, _| {},
                |ui, row, column, r| {
                    if let Some(value) = rows[row].get(column)
                        && grid::value_cell(
                            ui,
                            r,
                            Id::new(("result-cell-copy", tab_id, row, column)),
                            value,
                            None,
                            false,
                            numeric[column],
                            true,
                        )
                    {
                        cell_copied = true;
                    }
                },
            );
        }
        if cell_copied {
            self.show_toast("Copied value.", true);
        }
        c.painter()
            .rect_stroke(grid_rect, 10.0, Stroke::new(1.0, theme::BORDER));
        *c.ctx.data_mut::<Vec<f32>>(widths_id, Vec::new) = widths;
        if export {
            self.save_result(tab_id);
        }
    }
}
