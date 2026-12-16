//! Drives the whole view on the demo fixture with key and text events, the
//! way the window feeds them, and checks what the keyboard does. No window
//! or renderer is involved, so these run on every platform.

use std::rc::Rc;
use std::sync::Arc;

use dbm_desktop::worker::Command;
use dbm_ui::a11y::Tree;
use dbm_ui::ctx::NullPlatform;
use dbm_ui::input::{Button, Event, Key, Modifiers};
use dbm_ui::text::MonoMetrics;
use dbm_ui::{Context, Fonts, Id, Layer, RawInput, Rect, Ui, pos2, vec2};

use super::View;
use crate::state::{TabKind, Workbench};
use crate::store::Store;

struct Harness {
    ctx: Context,
    view: View,
    time: f64,
    last_a11y: Tree,
}

impl Harness {
    /// The demo with its first (PostgreSQL) connection open.
    fn connected() -> Self {
        let app = Workbench::new(Arc::new(|| {}), true);
        let mut view = View::new(app, Store::open(true));
        view.app.sidebar_collapsed = false;
        let ctx = Context::new(
            Fonts::new(Box::new(MonoMetrics)),
            Rc::new(NullPlatform::default()),
        );
        let mut harness = Harness {
            ctx,
            view,
            time: 0.0,
            last_a11y: Tree::default(),
        };
        harness.settle();
        let app = &mut harness.view.app;
        let id = app.profiles[0].id;
        app.active_profile = Some(id);
        app.send(Command::Connect(id), "Connecting", Some(id));
        harness.settle();
        harness
    }

    /// One presented frame: the events, then reruns until layout is stable.
    fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.05;
        let modifiers = events
            .iter()
            .find_map(|event| match event {
                Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let screen = vec2(1280.0, 800.0);
        let mut events = Some(events);
        for _ in 0..4 {
            self.ctx.begin_frame(RawInput {
                events: events.take().unwrap_or_default(),
                screen,
                time: self.time,
                modifiers,
            });
            {
                let mut ui = Ui::root(
                    &mut self.ctx,
                    Rect::from_min_size(pos2(0.0, 0.0), screen),
                    Layer::Background,
                );
                self.view.update(&mut ui);
            }
            let out = self.ctx.end_frame();
            if !out.rerun {
                self.last_a11y = out.a11y;
                break;
            }
        }
    }

    /// Frames until the worker has answered everything.
    fn settle(&mut self) {
        let start = std::time::Instant::now();
        let mut idle = 0;
        while idle < 3 {
            assert!(start.elapsed().as_secs() < 20, "the demo worker is stuck");
            self.frame(Vec::new());
            let app = &self.view.app;
            if app.pending_requests.is_empty() && app.queued.is_empty() {
                idle += 1;
            } else {
                idle = 0;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }

    fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.frame(vec![Event::Key {
            key,
            pressed: true,
            modifiers,
        }]);
        self.settle();
    }

    fn text(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.to_owned())]);
    }

    fn app(&mut self) -> &mut Workbench {
        &mut self.view.app
    }

    fn active_tab(&self) -> u64 {
        self.view.app.active_tab.expect("an active tab")
    }

    fn sql(&self) -> String {
        let tab = self.active_tab();
        let tab = self.view.app.tabs.iter().find(|t| t.id == tab).unwrap();
        tab.sql.clone()
    }

    fn editor(&self) -> Id {
        Id::new(("sql-editor", self.active_tab()))
    }

    /// Opens the demo's `public.users` table and waits for its page.
    fn open_users(&mut self) -> u64 {
        let profile = self.view.app.active_profile.unwrap();
        self.app()
            .open_table(profile, "public".into(), "users".into());
        self.settle();
        let tab = self.active_tab();
        assert!(self.view.app.tables[&tab].page.is_some());
        tab
    }
}

#[test]
fn connecting_lands_in_the_editor_ready_to_type_and_run() {
    let mut h = Harness::connected();
    assert_eq!(
        h.ctx.focused(),
        Some(h.editor()),
        "the editor has the caret"
    );
    h.key(Modifiers::COMMAND, Key::Enter);
    let tab = h.active_tab();
    assert!(h.view.app.query_results.contains_key(&tab));

    // A new tab takes the caret too, and typing goes into it.
    h.key(Modifiers::COMMAND, Key::T);
    assert_ne!(h.active_tab(), tab);
    assert_eq!(h.ctx.focused(), Some(h.editor()));
    let before = h.sql();
    h.text("x");
    assert_eq!(h.sql().len(), before.len() + 1);
}

#[test]
fn a_failed_querys_error_stays_while_other_messages_fade() {
    use crate::messages::Message;
    let mut h = Harness::connected();
    let tab = h.active_tab();
    let now = h.time;
    for (message, stays) in [
        (
            Message::error("syntax error at or near \"FORM\"", now).kept(),
            true,
        ),
        (Message::error("Couldn't open the save dialog", now), false),
    ] {
        h.app().query_errors.insert(tab, message);
        h.frame(Vec::new());
        assert!(h.view.app.query_errors.contains_key(&tab));
        h.time += 60.0;
        h.frame(Vec::new());
        assert_eq!(h.view.app.query_errors.contains_key(&tab), stays);
        h.time = now;
    }
    // The next run replaces the kept error.
    h.app()
        .query_errors
        .insert(tab, Message::error("boom", now).kept());
    h.key(Modifiers::COMMAND, Key::Enter);
    assert!(!h.view.app.query_errors.contains_key(&tab));
}

#[test]
fn closing_a_tab_frees_its_editor_history() {
    use dbm_ui::text_edit::EditState;
    let mut h = Harness::connected();
    h.key(Modifiers::COMMAND, Key::T);
    let editor = h.editor();
    h.text("x");
    assert!(h.ctx.data::<EditState>(editor).is_some());
    h.key(Modifiers::COMMAND, Key::W);
    assert_eq!(h.view.app.tabs.len(), 1);
    assert!(h.ctx.data::<EditState>(editor).is_none());
}

#[test]
fn enter_and_space_type_into_the_editor() {
    let mut h = Harness::connected();
    let before = h.sql();
    // The window sends Enter as a key only, and Space as a key and as text.
    h.key(Modifiers::NONE, Key::Enter);
    h.frame(vec![
        Event::Key {
            key: Key::Space,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
        Event::Text(" ".into()),
    ]);
    assert_eq!(h.sql().len(), before.len() + 2);
    assert_eq!(h.sql().matches('\n').count(), 1);
    assert_eq!(h.ctx.focused(), Some(h.editor()));
}

#[test]
fn ctrl_enter_runs_the_query_when_nothing_has_focus() {
    let mut h = Harness::connected();
    let editor = h.editor();
    h.ctx.surrender_focus(editor);
    h.frame(Vec::new());
    assert_eq!(h.ctx.focused(), None);
    h.key(Modifiers::COMMAND, Key::Enter);
    let tab = h.active_tab();
    assert!(h.view.app.query_results.contains_key(&tab));
}

#[test]
fn escape_reverts_a_cell_edit_and_enter_stages_it() {
    let mut h = Harness::connected();
    let tab = h.open_users();
    for (key, staged) in [(Key::Escape, false), (Key::Enter, true)] {
        let state = h.app().tables.get_mut(&tab).unwrap();
        state.editing = Some((1, 2));
        state.focus_editor = true;
        h.frame(Vec::new());
        h.text("edited");
        assert!(h.view.app.tables[&tab].drafts.contains_key(&(1, 2)));
        h.key(Modifiers::NONE, key);
        let state = &h.view.app.tables[&tab];
        assert_eq!((state.drafts.len(), state.editing), (0, None), "{key:?}");
        assert_eq!(!state.pending.is_empty(), staged, "{key:?}");
    }
}

#[test]
fn switching_tabs_from_the_keyboard_returns_the_caret_to_the_editor() {
    let mut h = Harness::connected();
    let query = h.active_tab();
    let table = h.open_users();
    assert_eq!(h.view.app.tabs.len(), 2);

    let control_tab = Modifiers {
        ctrl: true,
        ..Modifiers::NONE
    };
    h.key(control_tab, Key::Tab);
    assert_eq!(h.active_tab(), query);
    assert_eq!(h.ctx.focused(), Some(h.editor()));
    h.key(control_tab, Key::Tab);
    assert_eq!(h.active_tab(), table, "wraps around");
    let back = Modifiers {
        shift: true,
        ..control_tab
    };
    h.key(back, Key::Tab);
    assert_eq!(h.active_tab(), query);
    let tab = h.view.app.tabs.iter().find(|t| t.id == query).unwrap();
    assert_eq!(tab.kind, TabKind::Query);
}

#[test]
fn f5_reruns_the_query_and_reloads_the_table() {
    let mut h = Harness::connected();
    let query = h.active_tab();
    // Nothing has run yet, so there is nothing to refresh.
    h.key(Modifiers::NONE, Key::F5);
    assert!(!h.view.app.query_results.contains_key(&query));
    h.key(Modifiers::COMMAND, Key::Enter);
    h.app().query_results.remove(&query);
    h.key(Modifiers::NONE, Key::F5);
    assert!(h.view.app.query_results.contains_key(&query));
    h.app().query_results.remove(&query);
    h.key(Modifiers::COMMAND, Key::R);
    assert!(h.view.app.query_results.contains_key(&query));

    let table = h.open_users();
    h.app().tables.get_mut(&table).unwrap().page = None;
    h.key(Modifiers::NONE, Key::F5);
    assert!(h.view.app.tables[&table].page.is_some());
}

#[test]
fn ctrl_s_saves_staged_changes() {
    let mut h = Harness::connected();
    let tab = h.open_users();
    // Nothing staged: nothing is sent.
    h.key(Modifiers::COMMAND, Key::S);
    assert!(h.view.app.tables[&tab].message.is_none());

    // An edit still being typed is staged and saved with the rest.
    let state = h.app().tables.get_mut(&tab).unwrap();
    state.editing = Some((1, 2));
    state.focus_editor = true;
    h.frame(Vec::new());
    h.text("edited");
    h.key(Modifiers::COMMAND, Key::S);
    let state = &h.view.app.tables[&tab];
    assert!(state.drafts.is_empty() && state.editing.is_none());
    assert_eq!(state.pending.len(), 1);
    // The demo's sample data refuses saves, which shows the save was sent.
    let message = state.message.as_ref().expect("the save's answer");
    assert_eq!(message.text, dbm_core::demo::SAVE_REFUSED);
}

#[test]
fn a_dialog_takes_the_keyboard_from_the_editor() {
    let mut h = Harness::connected();
    let before = h.sql();
    h.key(Modifiers::COMMAND, Key::N);
    assert!(h.view.app.profile_form.is_some());
    h.text("Staging");
    assert_eq!(h.sql(), before, "typing does not reach the editor behind");
    assert_eq!(h.view.app.profile_form.as_ref().unwrap().name, "Staging");
    // Tab stays inside the dialog instead of walking the window behind it.
    let name = h.ctx.focused();
    let mut seen = vec![name];
    for _ in 0..60 {
        h.key(Modifiers::NONE, Key::Tab);
        assert_ne!(h.ctx.focused(), Some(h.editor()));
        if h.ctx.focused() == name {
            break;
        }
        seen.push(h.ctx.focused());
    }
    assert_eq!(h.ctx.focused(), name, "Tab wraps within the dialog");
    assert!(seen.len() > 3, "{seen:?}");
    // One Escape closes the dialog even with a field focused, and the
    // keyboard goes back to the editor.
    h.key(Modifiers::NONE, Key::Escape);
    assert!(h.view.app.profile_form.is_none());
    assert_eq!(h.ctx.focused(), Some(h.editor()));
    h.text("x");
    assert_eq!(h.sql().len(), before.len() + 1);
}

#[test]
fn enter_answers_a_confirmation_with_its_default_button() {
    let mut h = Harness::connected();
    let tab = h.active_tab();
    h.key(Modifiers::COMMAND, Key::A);
    h.text("DELETE FROM users");
    h.key(Modifiers::COMMAND, Key::Enter);
    assert!(h.view.app.confirm_query.is_some());
    // Destructive: Cancel has the keyboard, so Enter runs nothing.
    h.key(Modifiers::NONE, Key::Enter);
    assert!(h.view.app.confirm_query.is_none());
    assert!(!h.view.app.query_results.contains_key(&tab));
    assert_eq!(
        h.sql(),
        "DELETE FROM users",
        "Enter did not reach the editor"
    );
    assert_eq!(h.ctx.focused(), Some(h.editor()));

    // Not destructive: the main action is the default. "Later" is a click.
    h.app().updates.state = dbm_desktop::updates::State::Failed("Access is denied.".into());
    h.app().updates.failure_open = true;
    h.frame(Vec::new());
    h.key(Modifiers::NONE, Key::Enter);
    assert!(!h.view.app.updates.failure_open, "Download was pressed");
}

#[test]
fn keys_do_not_reach_the_table_behind_a_dialog() {
    let mut h = Harness::connected();
    let tab = h.open_users();
    h.app()
        .tables
        .get_mut(&tab)
        .unwrap()
        .click_row(2, false, false);
    h.frame(Vec::new());
    h.app().confirm_export = Some(tab);
    h.key(Modifiers::NONE, Key::Delete);
    assert!(h.view.app.tables[&tab].pending.is_empty());
    h.key(Modifiers::NONE, Key::Escape);
    assert_eq!(h.view.app.confirm_export, None);
    assert_eq!(h.view.app.tables[&tab].selected.len(), 1, "still selected");
    // With the dialog gone, Delete stages the selected row again.
    h.key(Modifiers::NONE, Key::Delete);
    assert_eq!(h.view.app.tables[&tab].pending.len(), 1);
}

#[test]
fn double_clicking_query_tab_keeps_rename_open() {
    let mut h = Harness::connected();
    let tab = h.active_tab();
    let tab_rect = h
        .ctx
        .data::<Rect>(Id::new(("tab-rect", tab)))
        .expect("query tab rect recorded");
    let p = tab_rect.center();
    // Hover, then double-click the query tab.
    h.frame(vec![Event::PointerMoved(p)]);
    h.frame(vec![Event::PointerButton {
        pos: p,
        button: Button::Primary,
        pressed: true,
        double: true,
    }]);
    h.frame(vec![Event::PointerButton {
        pos: p,
        button: Button::Primary,
        pressed: false,
        double: false,
    }]);
    assert!(
        h.view.app.renaming.is_some(),
        "double-clicking a query tab must not immediately cancel rename"
    );
    assert_eq!(h.ctx.focused(), Some(Id::new(("tab-title-input", tab))));
}

#[test]
fn clicking_sql_completion_inserts_word_and_supports_undo() {
    let mut h = Harness::connected();
    let tab = h.active_tab();
    h.key(Modifiers::COMMAND, Key::A);
    h.text("SEL");
    let open = h
        .view
        .app
        .completion
        .as_ref()
        .expect("completion popup should open after typing SEL");
    let expected = open.items[0].insert_text.clone();
    let item_id = Id::new(("sql-editor", tab)).with(("completion", 0usize));
    let item_rect = h
        .last_a11y
        .get(item_id.0)
        .expect("completion item in accessibility tree")
        .rect;
    let p = item_rect.center();
    h.frame(vec![Event::PointerMoved(p)]);
    h.frame(vec![Event::PointerButton {
        pos: p,
        button: Button::Primary,
        pressed: true,
        double: false,
    }]);
    h.frame(vec![Event::PointerButton {
        pos: p,
        button: Button::Primary,
        pressed: false,
        double: false,
    }]);
    assert_eq!(h.sql(), expected);
    assert!(h.view.app.completion.is_none());
    assert_eq!(h.ctx.focused(), Some(h.editor()));
    // Undo brings back the typed prefix.
    h.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(h.sql(), "SEL");
}

#[test]
fn typing_alias_dot_opens_table_columns_and_tab_inserts_column() {
    let mut h = Harness::connected();
    h.settle();
    h.key(Modifiers::COMMAND, Key::A);
    h.text("SELECT * FROM users u WHERE u.");
    let open = h
        .view
        .app
        .completion
        .as_ref()
        .expect("dot completion should open for alias u");
    let labels: Vec<&str> = open.items.iter().map(|i| i.label.as_str()).collect();
    assert!(labels.contains(&"id"));
    assert!(labels.contains(&"email"));
    assert!(labels.contains(&"created_at"));
    // Move to the second column (`email`) and accept with Tab.
    h.key(Modifiers::NONE, Key::ArrowDown);
    h.key(Modifiers::NONE, Key::Tab);
    assert_eq!(h.sql(), "SELECT * FROM users u WHERE u.email");
    assert!(h.view.app.completion.is_none());
}

#[test]
fn typing_join_space_suggests_fk_tables_and_on_clauses() {
    let mut h = Harness::connected();
    h.settle();
    h.key(Modifiers::COMMAND, Key::A);
    h.text("SELECT * FROM users u JOIN ");
    let open = h
        .view
        .app
        .completion
        .as_ref()
        .expect("JOIN space should open FK join suggestions");
    assert!(
        open.items
            .iter()
            .any(|item| item.label == "orders ON orders.user_id = u.id"
                && item.detail == "fk · users"),
        "items={:?}",
        open.items
    );
    // Filter down to orders and accept with Tab.
    h.text("ord");
    h.key(Modifiers::NONE, Key::Tab);
    assert_eq!(
        h.sql(),
        "SELECT * FROM users u JOIN orders ON orders.user_id = u.id"
    );
    assert!(h.view.app.completion.is_none());
}

#[test]
fn closing_table_tab_frees_inspector_scroll_state() {
    let mut h = Harness::connected();
    let tab = h.open_users();
    h.app()
        .tables
        .get_mut(&tab)
        .unwrap()
        .click_row(0, false, false);
    h.frame(Vec::new());
    let inspector_scroll = Id::new(("inspector", tab, false));
    // Simulate scrolled inspector state stored under the ScrollArea's exact key.
    h.ctx.insert_data(
        inspector_scroll,
        dbm_ui::scroll::ScrollState {
            offset: vec2(0.0, 42.0),
            ..Default::default()
        },
    );
    assert!(
        h.ctx
            .data::<dbm_ui::scroll::ScrollState>(inspector_scroll)
            .is_some()
    );
    h.key(Modifiers::COMMAND, Key::W);
    assert!(
        h.ctx
            .data::<dbm_ui::scroll::ScrollState>(inspector_scroll)
            .is_none(),
        "closing a tab should remove its inspector scroll state"
    );
}

#[test]
fn filtered_select_results_are_editable_and_save_via_ctrl_s() {
    let mut h = Harness::connected();
    let tab = h.active_tab();
    h.key(Modifiers::COMMAND, Key::A);
    h.text("SELECT * FROM users WHERE id = 1");
    h.key(Modifiers::COMMAND, Key::Enter);
    let t = h.view.app.tabs.iter().find(|t| t.id == tab).unwrap();
    assert!(
        t.embedded.is_none(),
        "filtered query stays in query-result mode"
    );
    let state = h
        .view
        .app
        .tables
        .get(&tab)
        .expect("filtered single-table SELECT should be editable");
    assert!(state.is_query_result());
    assert!(state.page.is_some());

    // Edit a non-PK cell and press Ctrl+S to stage and save.
    let state = h.app().tables.get_mut(&tab).unwrap();
    state.editing = Some((0, 2));
    state.focus_editor = true;
    h.frame(Vec::new());
    h.text("edited-from-query");
    h.key(Modifiers::COMMAND, Key::S);
    let state = &h.view.app.tables[&tab];
    assert!(state.drafts.is_empty() && state.editing.is_none());
    assert_eq!(state.pending.len(), 1);
    let message = state.message.as_ref().expect("the save's answer");
    assert_eq!(message.text, dbm_core::demo::SAVE_REFUSED);
}

#[test]
fn copy_results_shows_toast_and_temporary_copied_state() {
    use dbm_ui::input::A11yAction;
    let mut h = Harness::connected();
    let tab = h.active_tab();
    h.key(Modifiers::COMMAND, Key::Enter);
    h.frame(Vec::new());

    let copy_id = Id::new(("query-copy", tab));
    let before = h
        .last_a11y
        .get(copy_id.0)
        .expect("Copy results button should be drawn");
    assert_eq!(before.name, "Copy results (12)");

    h.frame(vec![Event::A11y(A11yAction::Invoke(copy_id.0))]);
    let toast = h
        .view
        .app
        .toast
        .as_ref()
        .expect("clicking Copy results should show a toast");
    assert!(toast.success);
    assert_eq!(toast.message.text, "Copied 12 result rows as CSV.");
    assert!(
        h.ctx.data::<f64>(copy_id.with("copied-at")).is_some(),
        "button should record copied timestamp for checkmark flash"
    );

    // Next frame shows "Copied" on the button itself, then reverts after 1.5s.
    h.frame(Vec::new());
    let during = h.last_a11y.get(copy_id.0).unwrap();
    assert_eq!(during.name, "Copied");

    h.time += 2.0;
    h.frame(Vec::new());
    let after = h.last_a11y.get(copy_id.0).unwrap();
    assert_eq!(after.name, "Copy results (12)");
}
