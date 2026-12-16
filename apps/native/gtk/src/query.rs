//! Query tabs: toolbar (title, completion status, Refresh, Run), the code
//! editor with line numbers, SQL/Redis highlighting, the active statement
//! band and keyword completion, the per-profile history, and the results:
//! a read-only grid or, for `SELECT * FROM table`, the editable table view.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use dbm_core::models::DatabaseEngine;
use dbm_core::sql_complete::{CompletionItem, complete as complete_sql};
use dbm_core::sql_text::{ExecutionKind, TokenKind, execution_target, highlight};
use gtk::prelude::*;

use crate::app::{App, set_text};
use crate::grid::ResultGrid;
use crate::icons::{self, Icon};
use crate::messages::Slot;
use crate::state::{Kind, RequestKind, State, count};
use crate::table::TableView;
use crate::ui;

const KEYWORD: &str = "#c69cff";
const STRING: &str = "#9fd88a";
const NUMBER: &str = "#f0b14c";
const COMMENT: &str = "#808087";
const QUOTED: &str = "#7db6ff";
/// Debounce full-buffer syntax highlighting above this size (~50 ms).
const LARGE_BUFFER_HIGHLIGHT_BYTES: usize = 4096;

type CachedTarget = (
    u64,
    (usize, usize),
    Option<dbm_core::sql_text::ExecutionTarget>,
);

pub struct QueryView {
    pub root: gtk::Box,
    tab_id: u64,
    engine: DatabaseEngine,
    title: gtk::Label,
    status: gtk::Label,
    refresh: gtk::Button,
    run: gtk::Button,
    selection_run: gtk::Button,
    pub editor: gtk::TextView,
    buffer: gtk::TextBuffer,
    gutter: gtk::DrawingArea,
    hint: gtk::Label,
    tags: Tags,
    line_marks: (gtk::TextMark, gtk::TextMark),
    stmt_marks: (gtk::TextMark, gtk::TextMark),
    has_line_tag: Cell<bool>,
    has_stmt_tag: Cell<bool>,
    history_count: gtk::Label,
    history: gtk::ListBox,
    history_stack: gtk::Stack,
    history_ids: RefCell<Vec<uuid::Uuid>>,
    history_initialized: Cell<bool>,
    message: Slot,
    results: gtk::Stack,
    actions: gtk::Box,
    copy: gtk::Button,
    save: gtk::Button,
    truncated: gtk::Label,
    notices: gtk::Box,
    notices_signature: RefCell<String>,
    grid: ResultGrid,
    table: RefCell<Option<Rc<TableView>>>,
    completion: gtk::Popover,
    completion_scroller: gtk::ScrolledWindow,
    completion_list: gtk::ListBox,
    /// The open completion: replacement range (bytes) and its items.
    completion_state: RefCell<Option<(usize, usize, Vec<CompletionItem>)>>,
    /// Set while the view writes the buffer itself.
    writing: Cell<bool>,
    /// Coalesces highlight / active-statement / run-button updates per idle turn.
    pending_editor_sync: Cell<bool>,
    needs_highlight: Cell<bool>,
    highlight_timer: RefCell<Option<gtk::glib::SourceId>>,
    buffer_revision: Cell<u64>,
    buffer_is_ascii: Cell<bool>,
    cached_target: RefCell<Option<CachedTarget>>,
    last_active_line: Cell<Option<i32>>,
    last_active_range: Cell<Option<(i32, i32)>>,
    last_line_count: Cell<i32>,
    gutter_layout: RefCell<Option<gtk::pango::Layout>>,
}

struct Tags {
    kinds: [gtk::TextTag; 5],
    active: gtk::TextTag,
    line: gtk::TextTag,
}

impl QueryView {
    pub fn new(app: &App, tab_id: u64, engine: DatabaseEngine) -> Rc<Self> {
        let redis = engine == DatabaseEngine::Redis;
        let root = ui::vbox(0);
        root.add_css_class("canvas");
        // Toolbar.
        let toolbar = ui::hbox(8);
        toolbar.add_css_class("query-toolbar");
        let title = ui::ellipsized("", &["bold", "size-15", "strong"]);
        let status = ui::ellipsized("", &["size-11-5", "muted"]);
        status.set_hexpand(true);
        let refresh = ui::button(
            "secondary-button",
            Some(Icon::Refresh),
            "Refresh",
            "Run the last statement again",
        );
        let run = ui::primary_with_shortcut(Icon::Play, "Run statement", "Ctrl+Enter");
        run.set_tooltip_text(Some(if redis {
            "Run the selected command (Ctrl+Enter)"
        } else {
            "Run the selected SQL (Ctrl+Enter)"
        }));
        toolbar.append(&title);
        toolbar.append(&status);
        toolbar.append(&refresh);
        toolbar.append(&run);
        // Editor.
        let table = gtk::TextTagTable::new();
        let kinds = [KEYWORD, STRING, NUMBER, COMMENT, QUOTED]
            .map(|color| gtk::TextTag::builder().foreground(color).build());
        let active = gtk::TextTag::builder()
            .paragraph_background("rgba(76,154,255,0.07)")
            .build();
        let line = gtk::TextTag::builder()
            .paragraph_background("rgba(255,255,255,0.024)")
            .build();
        table.add(&line);
        table.add(&active);
        for tag in &kinds {
            table.add(tag);
        }
        let buffer = gtk::TextBuffer::new(Some(&table));
        let editor = gtk::TextView::with_buffer(&buffer);
        editor.add_css_class("code");
        editor.set_monospace(true);
        editor.set_wrap_mode(gtk::WrapMode::None);
        editor.set_top_margin(6);
        editor.set_left_margin(10);
        editor.set_vexpand(true);
        editor.set_hexpand(true);
        editor.update_property(&[gtk::accessible::Property::Label(if redis {
            "Redis command editor"
        } else {
            "SQL editor"
        })]);
        let gutter = gtk::DrawingArea::new();
        gutter.add_css_class("gutter-line");
        gutter.set_content_width(36);
        editor.set_gutter(gtk::TextWindowType::Left, Some(&gutter));
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&editor));
        scroller.set_vexpand(true);
        let hint = ui::label(
            if redis {
                "Ctrl+Enter runs the outlined command or selection. Results show up to 10,000 rows."
            } else {
                "Ctrl+Enter runs the outlined statement or selection. Results show up to 10,000 rows."
            },
            &["editor-hint"],
        );
        hint.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let selection_run = ui::button("primary", Some(Icon::Play), "Run selection", "");
        selection_run.set_halign(gtk::Align::End);
        selection_run.set_valign(gtk::Align::Start);
        selection_run.set_margin_top(8);
        selection_run.set_margin_end(10);
        selection_run.set_visible(false);
        let editor_overlay = gtk::Overlay::new();
        editor_overlay.set_child(Some(&scroller));
        editor_overlay.add_overlay(&selection_run);
        let editor_card = ui::vbox(0);
        editor_card.add_css_class("card");
        editor_card.set_overflow(gtk::Overflow::Hidden);
        editor_card.append(&editor_overlay);
        editor_card.append(&hint);
        // History.
        let history_header = ui::hbox(8);
        history_header.add_css_class("history-header");
        let history_title = ui::label("History", &["bold", "size-12", "secondary"]);
        history_title.set_hexpand(true);
        let history_count = ui::label("0", &["size-11-5", "faint"]);
        history_header.append(&history_title);
        history_header.append(&history_count);
        let history = gtk::ListBox::new();
        history.set_selection_mode(gtk::SelectionMode::None);
        history.add_css_class("history-list");
        let history_scroller = gtk::ScrolledWindow::new();
        history_scroller.set_hscrollbar_policy(gtk::PolicyType::Never);
        history_scroller.set_child(Some(&history));
        let empty = ui::label(
            if redis {
                "Run a command to start history."
            } else {
                "Run a query to start history."
            },
            &["size-12-5", "faint"],
        );
        empty.set_wrap(true);
        empty.set_margin_start(12);
        empty.set_margin_end(12);
        empty.set_margin_top(12);
        empty.set_valign(gtk::Align::Start);
        let history_stack = gtk::Stack::new();
        history_stack.add_named(&empty, Some("empty"));
        history_stack.add_named(&history_scroller, Some("list"));
        history_stack.set_vexpand(true);
        let history_card = ui::vbox(0);
        history_card.add_css_class("card");
        history_card.add_css_class("chrome");
        history_card.set_overflow(gtk::Overflow::Hidden);
        history_card.set_size_request(200, -1);
        history_card.append(&history_header);
        history_card.append(&history_stack);
        let top = gtk::Paned::new(gtk::Orientation::Horizontal);
        top.set_start_child(Some(&editor_card));
        top.set_end_child(Some(&history_card));
        top.set_resize_end_child(false);
        top.set_shrink_end_child(false);
        top.set_shrink_start_child(false);
        top.add_css_class("editor-split");
        top.set_margin_start(14);
        top.set_margin_end(14);
        // The split's 12 px separator is the gap above the results.
        // Results.
        let message = Slot::new();
        let copy = ui::button(
            "toolbar-button",
            Some(Icon::Copy),
            "Copy results",
            "Copy results as CSV with headers",
        );
        let save = ui::button(
            "toolbar-button",
            Some(Icon::Download),
            "Save CSV",
            "Save the displayed query results to a CSV file",
        );
        let truncated = ui::label("", &["size-11-5", "modified-text"]);
        let actions = ui::hbox(4);
        actions.set_margin_start(14);
        actions.set_margin_end(14);
        actions.set_margin_top(6);
        actions.set_margin_bottom(6);
        actions.append(&copy);
        actions.append(&save);
        actions.append(&truncated);
        let notices = ui::vbox(2);
        notices.set_margin_start(14);
        notices.set_margin_end(14);
        let handle = app.clone();
        let toast_app = app.clone();
        let grid = ResultGrid::new(
            move |row, column, visit| {
                let Ok(state) = handle.state.try_borrow() else {
                    return false;
                };
                let value = state
                    .query_results
                    .get(&tab_id)
                    .and_then(|result| result.rows.get(row))
                    .and_then(|values| values.get(column))
                    .unwrap_or(&serde_json::Value::Null);
                visit(value);
                true
            },
            move || {
                toast_app.update(|state| state.show_toast("Copied value.", true));
            },
        );
        let grid_card = ui::vbox(0);
        grid_card.add_css_class("card");
        grid_card.set_overflow(gtk::Overflow::Hidden);
        grid_card.set_margin_start(14);
        grid_card.set_margin_end(14);
        grid_card.set_margin_bottom(12);
        grid_card.append(&grid.root);
        let grid_page = ui::vbox(0);
        grid_page.append(&actions);
        grid_page.append(&notices);
        grid_page.append(&grid_card);
        let placeholder = ui::label("Results will appear here.", &["empty-state"]);
        placeholder.set_xalign(0.5);
        let done = ui::label(
            "Statement completed without a result set.",
            &["empty-state"],
        );
        done.set_xalign(0.5);
        let results = gtk::Stack::new();
        results.set_vexpand(true);
        results.add_named(&placeholder, Some("placeholder"));
        results.add_named(&done, Some("empty"));
        results.add_named(&grid_page, Some("grid"));
        let bottom = ui::vbox(0);
        bottom.append(&message.root);
        bottom.append(&results);
        let split = gtk::Paned::new(gtk::Orientation::Vertical);
        split.add_css_class("editor-split");
        split.set_start_child(Some(&top));
        split.set_end_child(Some(&bottom));
        split.set_position(260);
        split.set_shrink_start_child(false);
        split.set_shrink_end_child(false);
        split.set_vexpand(true);
        root.append(&toolbar);
        root.append(&split);
        // Completion.
        let completion_list = gtk::ListBox::new();
        completion_list.add_css_class("completion");
        completion_list.set_selection_mode(gtk::SelectionMode::Single);
        let completion_scroller = gtk::ScrolledWindow::new();
        completion_scroller.set_hscrollbar_policy(gtk::PolicyType::Never);
        completion_scroller.set_vscrollbar_policy(gtk::PolicyType::Automatic);
        completion_scroller.set_propagate_natural_height(true);
        completion_scroller.set_propagate_natural_width(true);
        completion_scroller.set_min_content_width(260);
        completion_scroller.set_max_content_width(540);
        completion_scroller.set_max_content_height(224);
        completion_scroller.set_child(Some(&completion_list));
        let completion = gtk::Popover::new();
        completion.set_has_arrow(false);
        completion.set_autohide(false);
        completion.set_can_focus(false);
        completion.set_position(gtk::PositionType::Bottom);
        completion.set_child(Some(&completion_scroller));
        completion.set_parent(&editor);
        ui::release_when_closed(&completion);
        let start_iter = buffer.start_iter();
        let line_marks = (
            buffer.create_mark(None, &start_iter, true),
            buffer.create_mark(None, &start_iter, false),
        );
        let stmt_marks = (
            buffer.create_mark(None, &start_iter, true),
            buffer.create_mark(None, &start_iter, false),
        );
        let view = Rc::new(Self {
            root,
            tab_id,
            engine,
            title,
            status,
            refresh,
            run,
            selection_run,
            editor,
            buffer,
            gutter,
            hint,
            tags: Tags {
                kinds,
                active,
                line,
            },
            line_marks,
            stmt_marks,
            has_line_tag: Cell::new(false),
            has_stmt_tag: Cell::new(false),
            history_count,
            history,
            history_stack,
            history_ids: RefCell::new(Vec::new()),
            history_initialized: Cell::new(false),
            message,
            results,
            actions,
            copy,
            save,
            truncated,
            notices,
            notices_signature: RefCell::new(String::new()),
            grid,
            table: RefCell::new(None),
            completion,
            completion_scroller,
            completion_list,
            completion_state: RefCell::new(None),
            writing: Cell::new(false),
            pending_editor_sync: Cell::new(false),
            needs_highlight: Cell::new(false),
            highlight_timer: RefCell::new(None),
            buffer_revision: Cell::new(0),
            cached_target: RefCell::new(None),
            last_active_line: Cell::new(None),
            last_active_range: Cell::new(None),
            last_line_count: Cell::new(0),
            buffer_is_ascii: Cell::new(true),
            gutter_layout: RefCell::new(None),
        });
        view.connect(app, &scroller);
        view
    }

    fn connect(self: &Rc<Self>, app: &App, scroller: &gtk::ScrolledWindow) {
        let tab_id = self.tab_id;
        let weak = Rc::downgrade(self);
        self.gutter.set_draw_func(move |area, cr, width, _| {
            if let Some(view) = weak.upgrade() {
                view.draw_gutter(area, cr, width);
            }
        });
        let gutter = self.gutter.clone();
        scroller
            .vadjustment()
            .connect_value_changed(move |_| gutter.queue_draw());
        let handle = app.clone();
        let weak = Rc::downgrade(self);
        self.run.connect_clicked(move |_| {
            let view = weak.upgrade();
            handle.update(|state| {
                if let Some(view) = &view {
                    view.sync_selection_now(state);
                }
                if let Some(sql) = target(state, tab_id).map(|t| t.sql) {
                    state.run_query(tab_id, sql, false, false);
                }
            });
        });
        let handle = app.clone();
        let weak = Rc::downgrade(self);
        self.selection_run.connect_clicked(move |_| {
            let view = weak.upgrade();
            handle.update(|state| {
                if let Some(view) = &view {
                    view.sync_selection_now(state);
                }
                if let Some(sql) = target(state, tab_id).map(|t| t.sql) {
                    state.run_query(tab_id, sql, false, false);
                }
            });
        });
        let handle = app.clone();
        self.refresh.connect_clicked(move |_| {
            handle.update(|state| {
                if let Some(sql) = state.tab(tab_id).and_then(|t| t.last_executed.clone()) {
                    state.run_query(tab_id, sql, true, false);
                }
            });
        });
        let handle = app.clone();
        self.copy.connect_clicked(move |button| {
            handle.update(|state| state.copy_result(tab_id));
            let restore_app = handle.clone();
            ui::flash_copied(button, true, 14, move |button| {
                button.set_child(Some(&ui::icon_label(Some(Icon::Copy), "Copy results", 14)));
                button.set_tooltip_text(Some("Copy results as CSV with headers"));
                restore_app.queue_render();
            });
        });
        let handle = app.clone();
        self.save
            .connect_clicked(move |_| handle.update(|state| state.save_result(tab_id)));
        // Text and selection.
        let handle = app.clone();
        let weak = Rc::downgrade(self);
        self.buffer.connect_changed(move |buffer| {
            let Some(view) = weak.upgrade() else { return };
            let text = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), false)
                .to_string();
            let line_count = buffer.line_count();
            if view.last_line_count.replace(line_count) != line_count {
                view.gutter.queue_draw();
            }
            view.buffer_is_ascii.set(text.is_ascii());
            let (from, to) = view.selection_bytes(&text);
            let typed = !view.writing.get();
            if typed {
                view.refine_completion(&handle, &text, from, to, false);
            }
            view.buffer_revision
                .set(view.buffer_revision.get().wrapping_add(1));
            handle.quiet(|state| {
                if let Some(tab) = state.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.sql = text;
                    tab.selection = (from, to);
                }
            });
            view.schedule_editor_sync(&handle, true);
        });
        let handle = app.clone();
        let weak = Rc::downgrade(self);
        self.buffer.connect_mark_set(move |_, _, mark| {
            let Some(view) = weak.upgrade() else { return };
            if mark.name().as_deref() != Some("insert")
                && mark.name().as_deref() != Some("selection_bound")
            {
                return;
            }
            view.schedule_editor_sync(&handle, false);
        });
        // Keys: Ctrl+Enter runs; completion keys go to the open list.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let handle = app.clone();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(view) = weak.upgrade() else {
                return gtk::glib::Propagation::Proceed;
            };
            let control = modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK);
            if control && matches!(key, gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter) {
                view.close_completion();
                handle.update(|state| {
                    view.sync_selection_now(state);
                    if let Some(sql) = target(state, tab_id).map(|t| t.sql) {
                        state.run_query(tab_id, sql, false, false);
                    }
                });
                return gtk::glib::Propagation::Stop;
            }
            if control && key == gtk::gdk::Key::space {
                let text = view
                    .buffer
                    .text(&view.buffer.start_iter(), &view.buffer.end_iter(), false)
                    .to_string();
                let (from, to) = view.selection_bytes(&text);
                view.refine_completion(&handle, &text, from, to, true);
                return gtk::glib::Propagation::Stop;
            }
            if view.completion_key(key) {
                return gtk::glib::Propagation::Stop;
            }
            gtk::glib::Propagation::Proceed
        });
        self.editor.add_controller(keys);
        // The list belongs to the caret: it goes when the keyboard does.
        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(self);
        focus.connect_leave(move |_| {
            if let Some(view) = weak.upgrade() {
                view.close_completion();
            }
        });
        self.editor.add_controller(focus);
        let weak = Rc::downgrade(self);
        self.completion_list.connect_row_activated(move |_, row| {
            if let Some(view) = weak.upgrade() {
                view.accept_completion(row.index() as usize);
            }
        });
        let handle = app.clone();
        self.history.connect_row_activated(move |_, row| {
            let Ok(index) = usize::try_from(row.index()) else {
                return;
            };
            handle.update(|state| {
                let Some(profile) = state.tab(tab_id).map(|t| t.profile_id) else {
                    return;
                };
                let Some(database) = state
                    .workspaces
                    .get(&profile)
                    .map(|w| w.profile.default_database.clone())
                else {
                    return;
                };
                if let Some(entry) = state
                    .histories
                    .get(&(profile, database))
                    .and_then(|e| e.get(index))
                {
                    let sql = entry.sql.clone();
                    state.pick_history(tab_id, sql);
                }
            });
        });
    }

    /// The embedded table viewer, while a `SELECT *` result shows.
    pub fn table_view(&self) -> Option<Rc<TableView>> {
        self.table.borrow().clone()
    }

    /// Drops the result's row widgets while the tab is in the background.
    pub fn park(&self) {
        self.grid.park();
        if let Some(table) = self.table.borrow().as_ref() {
            table.park();
        }
    }

    pub fn unpark(&self) {
        self.grid.unpark();
        if let Some(table) = self.table.borrow().as_ref() {
            table.unpark();
        }
    }

    fn cancel_highlight_timer(&self) {
        if let Some(source) = self.highlight_timer.borrow_mut().take() {
            source.remove();
        }
    }

    pub fn teardown(&self) {
        self.cancel_highlight_timer();
        self.completion.unparent();
        if let Some(table) = self.table.borrow().as_ref() {
            table.teardown();
        }
    }

    /// Replaces the editor text (a new tab or a history pick).
    pub fn set_text(&self, text: &str) {
        self.writing.set(true);
        self.buffer_is_ascii.set(text.is_ascii());
        self.has_line_tag.set(false);
        self.has_stmt_tag.set(false);
        self.last_active_line.set(None);
        self.last_active_range.set(None);
        self.buffer.set_text(text);
        self.buffer.place_cursor(&self.buffer.end_iter());
        self.writing.set(false);
    }

    /// Replaces the editor text as one undoable step (a History pick), so
    /// Ctrl+Z brings back what it replaced. `set_text` clears the undo
    /// history instead.
    pub fn replace_text(&self, text: &str) {
        self.close_completion();
        self.writing.set(true);
        self.buffer.begin_user_action();
        let (mut start, mut end) = self.buffer.bounds();
        self.buffer.delete(&mut start, &mut end);
        self.buffer.insert(&mut start, text);
        self.buffer.end_user_action();
        self.buffer.place_cursor(&self.buffer.end_iter());
        self.writing.set(false);
    }

    /// Synchronizes the buffer's current selection into `state` immediately so
    /// run actions never see a stale selection from a deferred idle sync.
    pub fn sync_selection_now(&self, state: &mut State) {
        if let Some(tab) = state.tabs.iter_mut().find(|t| t.id == self.tab_id) {
            tab.selection = self.selection_bytes(&tab.sql);
        }
    }

    fn selection_bytes(&self, text: &str) -> (usize, usize) {
        let insert = self.buffer.iter_at_mark(&self.buffer.get_insert());
        let bound = self.buffer.iter_at_mark(&self.buffer.selection_bound());
        let ascii = self.buffer_is_ascii.get();
        (
            char_to_byte_hint(text, bound.offset() as usize, ascii),
            char_to_byte_hint(text, insert.offset() as usize, ascii),
        )
    }

    fn cached_target(
        &self,
        text: &str,
        from: usize,
        to: usize,
    ) -> Option<dbm_core::sql_text::ExecutionTarget> {
        let rev = self.buffer_revision.get();
        if let Some((cached_rev, cached_sel, ref cached)) = *self.cached_target.borrow()
            && cached_rev == rev
            && cached_sel == (from, to)
        {
            return cached.clone();
        }
        let target = execution_target(self.engine, text, from, to);
        *self.cached_target.borrow_mut() = Some((rev, (from, to), target.clone()));
        target
    }

    fn schedule_editor_sync(self: &Rc<Self>, app: &App, highlight: bool) {
        if highlight {
            self.needs_highlight.set(true);
        }
        if self.pending_editor_sync.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        let handle = app.clone();
        gtk::glib::idle_add_local_once(move || {
            let Some(view) = weak.upgrade() else { return };
            view.pending_editor_sync.set(false);
            let do_highlight = view.needs_highlight.replace(false);
            let mut selection_moved = false;
            handle.quiet(|state| {
                if let Some(tab) = state.tabs.iter_mut().find(|t| t.id == view.tab_id) {
                    let (from, to) = view.selection_bytes(&tab.sql);
                    if tab.selection != (from, to) {
                        tab.selection = (from, to);
                        selection_moved = true;
                    }
                }
            });
            if !do_highlight && !selection_moved {
                return;
            }
            if selection_moved && !do_highlight {
                view.close_completion();
            }
            if let Ok(state) = handle.state.try_borrow()
                && let Some(tab) = state.tab(view.tab_id)
            {
                if do_highlight {
                    view.cancel_highlight_timer();
                    view.last_active_line.set(None);
                    view.last_active_range.set(None);
                    if tab.sql.len() > LARGE_BUFFER_HIGHLIGHT_BYTES {
                        let weak2 = Rc::downgrade(&view);
                        let handle2 = handle.clone();
                        let source = gtk::glib::timeout_add_local_once(
                            std::time::Duration::from_millis(50),
                            move || {
                                let Some(view) = weak2.upgrade() else { return };
                                view.highlight_timer.borrow_mut().take();
                                if let Ok(state) = handle2.state.try_borrow()
                                    && let Some(tab) = state.tab(view.tab_id)
                                {
                                    view.highlight(&tab.sql);
                                    let active_target = view.mark_active(
                                        &tab.sql,
                                        tab.selection.0,
                                        tab.selection.1,
                                    );
                                    view.refresh_run_controls(&state, active_target.as_ref());
                                }
                            },
                        );
                        *view.highlight_timer.borrow_mut() = Some(source);
                        return;
                    }
                    view.highlight(&tab.sql);
                }
                let active_target = view.mark_active(&tab.sql, tab.selection.0, tab.selection.1);
                view.refresh_run_controls(&state, active_target.as_ref());
            }
        });
    }

    fn highlight(&self, text: &str) {
        let (start, end) = self.buffer.bounds();
        for tag in &self.tags.kinds {
            self.buffer.remove_tag(tag, &start, &end);
        }
        let ascii = self.buffer_is_ascii.get();
        let mut iter = self.buffer.start_iter();
        let mut byte_pos = 0usize;
        for token in highlight(self.engine, text) {
            let tag = &self.tags.kinds[match token.kind {
                TokenKind::Keyword => 0,
                TokenKind::String => 1,
                TokenKind::Number => 2,
                TokenKind::Comment => 3,
                TokenKind::QuotedIdentifier => 4,
            }];
            let token_from = token.from.min(text.len());
            let token_to = token.to.min(text.len());
            if token_from < byte_pos {
                iter.set_offset(byte_to_char_hint(text, token_from, ascii) as i32);
                byte_pos = token_from;
            } else if token_from > byte_pos {
                let delta = if ascii {
                    token_from - byte_pos
                } else {
                    text[byte_pos..token_from].chars().count()
                };
                byte_pos = token_from;
                iter.forward_chars(delta as i32);
            }
            let from_iter = iter;
            if token_to > byte_pos {
                let delta = if ascii {
                    token_to - byte_pos
                } else {
                    text[byte_pos..token_to].chars().count()
                };
                byte_pos = token_to;
                iter.forward_chars(delta as i32);
            }
            self.buffer.apply_tag(tag, &from_iter, &iter);
        }
    }

    /// The band under the statement Ctrl+Enter runs, and the cursor's line.
    fn mark_active(
        &self,
        text: &str,
        from: usize,
        to: usize,
    ) -> Option<dbm_core::sql_text::ExecutionTarget> {
        let insert = self.buffer.iter_at_mark(&self.buffer.get_insert());
        let line_num = insert.line();
        if self.last_active_line.get() != Some(line_num) {
            if self.has_line_tag.get() {
                let prev_start = self.buffer.iter_at_mark(&self.line_marks.0);
                let prev_end = self.buffer.iter_at_mark(&self.line_marks.1);
                self.buffer
                    .remove_tag(&self.tags.line, &prev_start, &prev_end);
            }
            let mut line_start = insert;
            line_start.set_line_offset(0);
            let mut line_end = insert;
            if !line_end.ends_line() {
                line_end.forward_to_line_end();
            }
            self.buffer
                .apply_tag(&self.tags.line, &line_start, &line_end);
            self.buffer.move_mark(&self.line_marks.0, &line_start);
            self.buffer.move_mark(&self.line_marks.1, &line_end);
            self.has_line_tag.set(true);
            self.last_active_line.set(Some(line_num));
        }
        let ascii = self.buffer_is_ascii.get();
        let target = self.cached_target(text, from, to);
        let active_range = (from == to).then_some(target.as_ref()).flatten().map(|t| {
            (
                byte_to_char_hint(text, t.from.min(text.len()), ascii) as i32,
                byte_to_char_hint(text, t.to.min(text.len()), ascii) as i32,
            )
        });
        if self.last_active_range.get() != active_range {
            if self.has_stmt_tag.get() {
                let prev_start = self.buffer.iter_at_mark(&self.stmt_marks.0);
                let prev_end = self.buffer.iter_at_mark(&self.stmt_marks.1);
                self.buffer
                    .remove_tag(&self.tags.active, &prev_start, &prev_end);
                self.has_stmt_tag.set(false);
            }
            if let Some((a_off, b_off)) = active_range {
                let a = self.buffer.iter_at_offset(a_off);
                let b = self.buffer.iter_at_offset(b_off);
                self.buffer.apply_tag(&self.tags.active, &a, &b);
                self.buffer.move_mark(&self.stmt_marks.0, &a);
                self.buffer.move_mark(&self.stmt_marks.1, &b);
                self.has_stmt_tag.set(true);
            }
            self.last_active_range.set(active_range);
        }
        target
    }

    fn draw_gutter(&self, area: &gtk::DrawingArea, cr: &gtk::cairo::Context, width: i32) {
        use std::fmt::Write;
        let lines = self.buffer.line_count().max(1);
        let digits = ((lines as u32).ilog10() as i32 + 1).max(2);
        let wanted = digits * 8 + 14;
        if area.content_width() != wanted {
            area.set_content_width(wanted);
        }
        cr.set_source_rgb(
            0x16 as f64 / 255.0,
            0x16 as f64 / 255.0,
            0x18 as f64 / 255.0,
        );
        cr.paint().ok();
        cr.set_source_rgb(
            0x20 as f64 / 255.0,
            0x20 as f64 / 255.0,
            0x23 as f64 / 255.0,
        );
        cr.rectangle(f64::from(width) - 1.0, 0.0, 1.0, f64::from(area.height()));
        cr.fill().ok();
        cr.set_source_rgb(
            0x5c as f64 / 255.0,
            0x5c as f64 / 255.0,
            0x62 as f64 / 255.0,
        );
        let mut layout_slot = self.gutter_layout.borrow_mut();
        let layout = layout_slot.get_or_insert_with(|| area.create_pango_layout(None));
        pangocairo::functions::update_layout(cr, layout);
        let mut number = String::with_capacity(8);
        let visible = self.editor.visible_rect();
        let (mut iter, _) = self.editor.line_at_y(visible.y());
        loop {
            let (y, height) = self.editor.line_yrange(&iter);
            if y > visible.y() + visible.height() {
                break;
            }
            let (_, window_y) =
                self.editor
                    .buffer_to_window_coords(gtk::TextWindowType::Left, 0, y);
            number.clear();
            let _ = write!(&mut number, "{}", iter.line() + 1);
            layout.set_text(&number);
            let (text_width, text_height) = layout.pixel_size();
            cr.move_to(
                f64::from(width - 8 - text_width),
                f64::from(window_y) + f64::from(height - text_height) / 2.0,
            );
            pangocairo::functions::show_layout(cr, layout);
            if !iter.forward_line() {
                break;
            }
        }
    }

    // ---- completion -----------------------------------------------------

    /// Opens or refines schema-aware completion at the cursor.
    fn refine_completion(&self, app: &App, text: &str, from: usize, to: usize, explicit: bool) {
        if from != to {
            self.close_completion();
            return;
        }
        let catalog = app.state.try_borrow().ok().and_then(|state| {
            let profile_id = state.tab(self.tab_id)?.profile_id;
            state.catalogs.get(&profile_id).cloned()
        });
        let Some(result) = complete_sql(self.engine, text, to, catalog.as_deref(), explicit) else {
            self.close_completion();
            return;
        };
        ui::clear_list(&self.completion_list);
        for item in &result.items {
            let row = ui::hbox(12);
            let name = ui::ellipsized(&item.label, &["completion-label"]);
            name.set_hexpand(true);
            row.append(&name);
            if !item.detail.is_empty() {
                let detail = ui::ellipsized(&item.detail, &["completion-detail"]);
                detail.set_xalign(1.0);
                row.append(&detail);
            }
            self.completion_list.append(&row);
        }
        if let Some(row) = self.completion_list.row_at_index(0) {
            self.completion_list.select_row(Some(&row));
        }
        self.completion_scroller.vadjustment().set_value(0.0);
        let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert());
        let location = self.editor.iter_location(&cursor);
        let (x, y) = self.editor.buffer_to_window_coords(
            gtk::TextWindowType::Widget,
            location.x(),
            location.y(),
        );
        self.completion
            .set_pointing_to(Some(&gtk::gdk::Rectangle::new(x, y, 1, location.height())));
        *self.completion_state.borrow_mut() =
            Some((result.replace_from, result.replace_to, result.items));
        self.completion.popup();
    }

    fn close_completion(&self) {
        if self.completion_state.borrow_mut().take().is_some() {
            self.completion.popdown();
        }
    }

    fn completion_key(&self, key: gtk::gdk::Key) -> bool {
        let Some(count) = self
            .completion_state
            .borrow()
            .as_ref()
            .map(|(_, _, i)| i.len())
        else {
            return false;
        };
        let selected = self
            .completion_list
            .selected_row()
            .map_or(0, |r| r.index() as usize);
        let select = |index: usize| {
            if let Some(row) = self.completion_list.row_at_index(index as i32) {
                self.completion_list.select_row(Some(&row));
                if let Some(bounds) = row.compute_bounds(&self.completion_list) {
                    let adj = self.completion_scroller.vadjustment();
                    let top = f64::from(bounds.y());
                    let bottom = top + f64::from(bounds.height());
                    let view_top = adj.value();
                    let view_bottom = view_top + adj.page_size();
                    if top < view_top {
                        adj.set_value(top);
                    } else if bottom > view_bottom {
                        adj.set_value((bottom - adj.page_size()).max(0.0));
                    }
                }
            }
        };
        match key {
            gtk::gdk::Key::Escape => self.close_completion(),
            gtk::gdk::Key::Down => select((selected + 1) % count),
            gtk::gdk::Key::Up => select((selected + count - 1) % count),
            gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter | gtk::gdk::Key::Tab => {
                self.accept_completion(selected);
            }
            _ => return false,
        }
        true
    }

    fn accept_completion(&self, index: usize) {
        let Some((start, _, items)) = self.completion_state.borrow_mut().take() else {
            return;
        };
        self.completion.popdown();
        let Some(item) = items.get(index) else { return };
        let text = self
            .buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), false)
            .to_string();
        let (_, to) = self.selection_bytes(&text);
        if start > to || !text.is_char_boundary(start) {
            return;
        }
        let ascii = self.buffer_is_ascii.get();
        let from_off = byte_to_char_hint(&text, start, ascii) as i32;
        let end_off = byte_to_char_hint(&text, to, ascii) as i32;
        let mut from = self.buffer.iter_at_offset(from_off);
        let mut end = self.buffer.iter_at_offset(end_off);
        self.writing.set(true);
        self.buffer.begin_user_action();
        self.buffer.delete(&mut from, &mut end);
        self.buffer.insert(&mut from, &item.insert_text);
        self.buffer.end_user_action();
        self.writing.set(false);
        self.editor.grab_focus();
    }

    // ---- rendering ------------------------------------------------------

    fn refresh_run_controls(
        &self,
        state: &State,
        target: Option<&dbm_core::sql_text::ExecutionTarget>,
    ) {
        let tab_id = self.tab_id;
        let redis = self.engine == DatabaseEngine::Redis;
        let running = state.busy(RequestKind::Query, Some(tab_id));
        let exporting = state.exporting(tab_id);
        let label = state.pending_label(tab_id);
        let selection = target.is_some_and(|t| t.kind == ExecutionKind::Selection);
        let run_label = if running && label == Some("Running query") {
            "Running…"
        } else if selection {
            "Run selection"
        } else if redis {
            "Run command"
        } else {
            "Run statement"
        };
        // "Running…" keeps the idle label's width, so Refresh and the title
        // don't shift while a query runs.
        if run_label == "Running…" {
            if self.run.width_request() < 0 && self.run.width() > 0 {
                self.run.set_width_request(self.run.width());
            }
        } else {
            self.run.set_width_request(-1);
        }
        ui::set_button_text(&self.run, run_label);
        self.run
            .set_sensitive(!running && !exporting && target.is_some());
        self.selection_run.set_visible(selection);
        self.selection_run.set_sensitive(!running && !exporting);
    }

    pub fn refresh(&self, app: &App, state: &State) {
        let tab_id = self.tab_id;
        let Some(tab) = state.tab(tab_id) else { return };
        let running = state.busy(RequestKind::Query, Some(tab_id));
        let exporting = state.exporting(tab_id);
        let target = self.cached_target(&tab.sql, tab.selection.0, tab.selection.1);
        let label = state.pending_label(tab_id);
        self.refresh_run_controls(state, target.as_ref());
        let refreshing = running && label == Some("Refreshing query");
        ui::set_button_text(
            &self.refresh,
            if refreshing {
                "Refreshing…"
            } else {
                "Refresh"
            },
        );
        self.refresh.set_sensitive(
            !running && !exporting && tab.last_executed.is_some() && !state.tab_dirty(tab_id),
        );
        self.refresh
            .set_tooltip_text(Some(if tab.last_executed.is_some() {
                "Run the last statement again"
            } else {
                "Run a statement first to enable refresh"
            }));
        set_text(&self.title, &tab.title);
        let error = state
            .query_errors
            .get(&tab_id)
            .is_some_and(|m| m.kind == Kind::Error);
        let status = match state.query_results.get(&tab_id) {
            Some(result) if !running && !error => {
                let mut status = format!("Query completed in {} ms", result.duration_ms);
                if tab.embedded.is_none() {
                    status.push_str(&format!(" · {} rows", count(result.row_count as u64)));
                    if let Some(affected) = result.affected_rows {
                        status.push_str(&format!(" · {} affected", count(affected)));
                    }
                }
                status
            }
            _ => String::new(),
        };
        set_text(&self.status, &status);
        self.status.set_tooltip_text(Some(&status));
        self.refresh_history(state, tab.profile_id);
        self.message
            .render(app, state.query_errors.get(&tab_id), move |app| {
                app.update(|state| {
                    state.query_errors.remove(&tab_id);
                });
            });
        self.refresh_results(app, state, running, exporting);
        let _ = &self.hint;
    }

    fn refresh_history(&self, state: &State, profile: uuid::Uuid) {
        let database = state
            .workspaces
            .get(&profile)
            .map(|w| w.profile.default_database.clone())
            .unwrap_or_default();
        let entries = state
            .histories
            .get(&(profile, database))
            .map_or(&[][..], Vec::as_slice);
        let entries = &entries[..entries.len().min(100)];
        let mut prev_ids = self.history_ids.borrow_mut();
        if self.history_initialized.get()
            && prev_ids.len() == entries.len()
            && prev_ids.iter().zip(entries).all(|(id, e)| *id == e.id)
        {
            return;
        }
        let new_ids: Vec<uuid::Uuid> = entries.iter().map(|e| e.id).collect();
        self.history_initialized.set(true);
        set_text(&self.history_count, &count(entries.len() as u64));
        self.history_stack
            .set_visible_child_name(if entries.is_empty() { "empty" } else { "list" });
        // Fast path: k new entries prepended onto the existing list (the usual
        // case after running a query) without rebuilding up to 100 unchanged rows.
        let prepended = if !prev_ids.is_empty() && !new_ids.is_empty() {
            new_ids
                .iter()
                .position(|id| *id == prev_ids[0])
                .filter(|&k| {
                    let overlap = new_ids.len() - k;
                    overlap <= prev_ids.len() && new_ids[k..] == prev_ids[..overlap]
                })
        } else {
            None
        };
        if let Some(k) = prepended {
            for entry in entries[..k].iter().rev() {
                self.history.prepend(&build_history_row(entry));
            }
            while let Some(extra) = self.history.row_at_index(entries.len() as i32) {
                self.history.remove(&extra);
            }
        } else {
            ui::clear_list(&self.history);
            for entry in entries {
                self.history.append(&build_history_row(entry));
            }
        }
        *prev_ids = new_ids;
    }

    fn clear_table(&self) {
        if let Some(table) = self.table.borrow_mut().take() {
            table.teardown();
            self.results.remove(&table.root);
        }
    }

    fn refresh_results(&self, app: &App, state: &State, running: bool, exporting: bool) {
        let tab_id = self.tab_id;
        let Some(tab) = state.tab(tab_id) else { return };
        let Some(result) = state.query_results.get(&tab_id) else {
            self.grid.clear();
            self.clear_table();
            self.show_page("placeholder");
            return;
        };
        if tab.embedded.is_some() || state.tables.contains_key(&tab_id) {
            self.grid.clear();
            let table = self
                .table
                .borrow_mut()
                .get_or_insert_with(|| {
                    let view = TableView::new(app, tab_id, true);
                    self.results.add_named(&view.root, Some("table"));
                    view
                })
                .clone();
            table.refresh(app, state);
            self.show_page("table");
            return;
        }
        self.clear_table();
        if result.columns.is_empty() {
            self.grid.clear();
            self.show_page("empty");
            return;
        }
        let enabled = !running && !exporting;
        let copying = state.copying_results.contains(&tab_id);
        self.actions.set_sensitive(enabled);
        self.copy.set_sensitive(enabled && !copying);
        ui::set_button_text(
            &self.copy,
            &if copying {
                "Copying…".to_owned()
            } else {
                format!("Copy results ({})", count(result.rows.len() as u64))
            },
        );
        ui::set_button_text(&self.save, if exporting { "Saving…" } else { "Save CSV" });
        self.truncated.set_visible(result.truncated);
        if result.truncated {
            set_text(
                &self.truncated,
                &format!("Showing first {} rows.", count(result.rows.len() as u64)),
            );
        }
        let notices = result.notices.join("\n");
        if *self.notices_signature.borrow() != notices {
            ui::clear(&self.notices);
            for notice in &result.notices {
                self.notices
                    .append(&ui::label(notice, &["size-11-5", "muted"]));
            }
            *self.notices_signature.borrow_mut() = notices;
        }
        let version = state
            .query_result_versions
            .get(&tab_id)
            .copied()
            .unwrap_or(0);
        self.grid.show(version, &result.columns, &result.rows);
        self.show_page("grid");
    }

    fn show_page(&self, name: &str) {
        if self.results.visible_child_name().as_deref() != Some(name) {
            self.results.set_visible_child_name(name);
        }
    }
}

impl Drop for QueryView {
    fn drop(&mut self) {
        self.cancel_highlight_timer();
    }
}

fn build_history_row(entry: &dbm_core::models::QueryHistoryEntry) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.add_css_class("history-row");
    let content = ui::hbox(8);
    let glyph = icons::image(
        if entry.success {
            Icon::Check
        } else {
            Icon::Alert
        },
        12,
    );
    glyph.add_css_class(if entry.success {
        "success-text"
    } else {
        "danger-text"
    });
    glyph.set_valign(gtk::Align::Start);
    glyph.set_margin_top(4);
    let text = ui::vbox(4);
    text.set_hexpand(true);
    let one_line = one_line_preview(&entry.sql, 200);
    text.append(&ui::ellipsized(&one_line, &["size-11-5", "secondary"]));
    let time = entry
        .executed_at
        .with_timezone(&chrono::Local)
        .format("%-I:%M:%S %p")
        .to_string();
    text.append(&ui::label(&time, &["size-11", "faint"]));
    content.append(&glyph);
    content.append(&text);
    row.set_child(Some(&content));
    let tip_sql: String = entry.sql.chars().take(2000).collect();
    row.set_tooltip_text(Some(&format!("{} ms\n\n{}", entry.duration_ms, tip_sql)));
    row
}

/// Byte offset where the ASCII identifier immediately preceding `to` begins.
/// Uses UTF-8 character lengths so multibyte characters before the cursor
/// never split a UTF-8 sequence.
#[cfg(test)]
fn completion_word_start(text: &str, to: usize) -> usize {
    let to = text.floor_char_boundary(to.min(text.len()));
    text[..to]
        .char_indices()
        .rev()
        .find(|&(_, c)| !(c.is_ascii_alphanumeric() || c == '_'))
        .map_or(0, |(i, c)| i + c.len_utf8())
}

fn one_line_preview(s: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(s.len().min(max_chars));
    let mut in_ws = true;
    let mut len = 0;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !in_ws {
                out.push(' ');
                len += 1;
                in_ws = true;
                if len >= max_chars {
                    break;
                }
            }
        } else {
            out.push(ch);
            len += 1;
            in_ws = false;
            if len >= max_chars {
                break;
            }
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// What Ctrl+Enter runs in a tab: its selection or the statement under the
/// cursor.
pub fn target(state: &State, tab_id: u64) -> Option<dbm_core::sql_text::ExecutionTarget> {
    let tab = state.tab(tab_id)?;
    execution_target(
        state.engine(tab.profile_id),
        &tab.sql,
        tab.selection.0,
        tab.selection.1,
    )
}

fn byte_to_char_hint(text: &str, byte_offset: usize, ascii: bool) -> usize {
    let clamped = byte_offset.min(text.len());
    if ascii {
        clamped
    } else {
        text[..text.floor_char_boundary(clamped)].chars().count()
    }
}

fn char_to_byte_hint(text: &str, char_offset: usize, ascii: bool) -> usize {
    if ascii {
        char_offset.min(text.len())
    } else {
        text.char_indices()
            .nth(char_offset)
            .map_or(text.len(), |(i, _)| i)
    }
}

/// Maps a UTF-8 byte offset onto a GTK character offset without allocating a
/// full offset table.
#[cfg(test)]
fn byte_to_char(text: &str, byte_offset: usize) -> usize {
    byte_to_char_hint(text, byte_offset, text.is_ascii())
}

/// Maps a GTK character offset onto a UTF-8 byte offset.
#[cfg(test)]
fn char_to_byte(text: &str, char_offset: usize) -> usize {
    char_to_byte_hint(text, char_offset, text.is_ascii())
}

#[cfg(test)]
mod tests {
    #[test]
    fn byte_and_char_offsets_map_multibyte_text() {
        let text = "aé;b";
        let expected = [0, 1, 1, 2, 3, 4];
        for (byte, &ch) in expected.iter().enumerate() {
            assert_eq!(super::byte_to_char(text, byte), ch);
        }
        assert_eq!(super::char_to_byte(text, 0), 0);
        assert_eq!(super::char_to_byte(text, 1), 1);
        assert_eq!(super::char_to_byte(text, 2), 3);
        assert_eq!(super::char_to_byte(text, 3), 4);
        assert_eq!(super::char_to_byte(text, 4), 5);
    }

    #[test]
    fn completion_word_start_handles_multibyte_utf8() {
        let cases = [
            ("", 0, ""),
            ("SELECT foo", "SELECT foo".len(), "foo"),
            ("café", "café".len(), ""),
            ("café_sel", "café_sel".len(), "_sel"),
            ("SELECT '中文'sel", "SELECT '中文'sel".len(), "sel"),
            ("中文sel", "中文sel".len(), "sel"),
            ("😀", "😀".len(), ""),
            ("😀abc", "😀abc".len(), "abc"),
        ];
        for (text, to, expected) in cases {
            let start = super::completion_word_start(text, to);
            assert_eq!(&text[start..to], expected, "text={text:?}");
        }
    }
}
