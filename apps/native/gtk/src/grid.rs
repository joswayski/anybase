//! Data grids on `GtkColumnView`: only visible rows get widgets, so 10,000
//! result rows scroll as smoothly as one page. This module holds the
//! read-only query result grid and the cell pieces the table grid shares.

use std::cell::{Cell as StdCell, RefCell};
use std::rc::Rc;

use dbm_core::cell_values::numeric_column;
use dbm_core::models::QueryColumn;
use dbm_core::sql_text::display_value;
use gtk::glib::{self, BoxedAnyObject};
use gtk::prelude::*;
use serde_json::Value;

use crate::icons::Icon;
use crate::state::display_prefix;
use crate::ui;

/// Borrowing lookup for a query result cell value: invokes `f` with the value
/// and returns `true`, or returns `false` if the owning state is currently
/// borrowed mutably.
pub type Values = Rc<dyn Fn(usize, usize, &mut dyn FnMut(&Value)) -> bool>;

/// One cell: the value, NULL in faint italics, and a copy button that shows
/// while the cell is hovered.
pub struct Cell {
    pub root: gtk::Box,
    pub label: gtk::Label,
    copy: HoverCopy,
    pos: Rc<StdCell<Option<(usize, usize)>>>,
    long_text: Rc<StdCell<bool>>,
    is_null: StdCell<bool>,
    numeric: StdCell<bool>,
}

impl Cell {
    pub fn new(values: Values, on_copied: Rc<dyn Fn()>) -> Self {
        let root = ui::hbox(0);
        root.add_css_class("cell");
        let label = cell_label();
        root.append(&label);
        let pos: Rc<StdCell<Option<(usize, usize)>>> = Rc::default();
        let long_text = Rc::new(StdCell::new(false));
        let copy_pos = pos.clone();
        let copy_values = values.clone();
        let copy = HoverCopy::attach(
            &root,
            || true,
            move || {
                let (row, column) = copy_pos.get()?;
                let mut copied = None;
                copy_values(row, column, &mut |value| {
                    copied = Some(display_value(value));
                });
                copied
            },
            on_copied,
        );
        label.set_has_tooltip(true);
        let tip_pos = pos.clone();
        let tip_long = long_text.clone();
        label.connect_query_tooltip(move |_, _, _, _, tooltip| {
            if !tip_long.get() {
                return false;
            }
            let Some((row, column)) = tip_pos.get() else {
                return false;
            };
            let mut shown = false;
            values(row, column, &mut |value| {
                tooltip.set_text(Some(&display_prefix(value, 2000)));
                shown = true;
            });
            shown
        });
        Self {
            root,
            label,
            copy,
            pos,
            long_text,
            is_null: StdCell::new(false),
            numeric: StdCell::new(false),
        }
    }

    pub fn show(&self, value: &Value, numeric: bool) {
        let raw = display_prefix(value, 200);
        let text = if raw.contains('\n') {
            std::borrow::Cow::Owned(raw.replace('\n', " "))
        } else {
            raw
        };
        if self.label.text() != text.as_ref() {
            self.label.set_text(&text);
        }
        if self.numeric.replace(numeric) != numeric {
            self.label.set_xalign(if numeric { 1.0 } else { 0.0 });
        }
        let null = value.is_null();
        if self.is_null.replace(null) != null {
            if null {
                self.label.add_css_class("null");
            } else {
                self.label.remove_css_class("null");
            }
        }
        // Long values show in full on hover, computed lazily in query-tooltip.
        self.long_text.set(text.chars().nth(24).is_some());
    }
}

/// A cell's value label.
pub fn cell_label() -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_single_line_mode(true);
    label.set_margin_start(10);
    label.add_css_class("cell-text");
    label
}

#[derive(Default)]
struct HoverCopyInner {
    button: Option<gtk::Button>,
    delay: Option<glib::SourceId>,
}

/// A cell's copy button, built only while the pointer rests over the cell: a
/// button in every cell costs a few widgets, an icon render and accessible
/// objects each, for a control only one cell shows at a time. Debouncing enter
/// by 80 ms avoids creating and tearing down buttons while wheel-scrolling
/// rows past the pointer.
#[derive(Clone, Default)]
pub struct HoverCopy(Rc<RefCell<HoverCopyInner>>);

impl HoverCopy {
    /// Shows the button on `root` on hover when `allowed()`; it copies `text()`
    /// and invokes `on_copied`.
    pub fn attach(
        root: &gtk::Box,
        allowed: impl Fn() -> bool + 'static,
        text: impl Fn() -> Option<String> + 'static,
        on_copied: Rc<dyn Fn()>,
    ) -> Self {
        let copy = Self::default();
        let allowed = Rc::new(allowed);
        let text = Rc::new(text);
        let motion = gtk::EventControllerMotion::new();
        let (slot, weak) = (copy.clone(), root.downgrade());
        motion.connect_enter(move |motion, _, _| {
            let mut inner = slot.0.borrow_mut();
            if inner.button.is_some() || inner.delay.is_some() {
                return;
            }
            let (slot2, weak2, motion2, allowed2, text2, on_copied2) = (
                slot.clone(),
                weak.clone(),
                motion.clone(),
                allowed.clone(),
                text.clone(),
                on_copied.clone(),
            );
            let source =
                glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
                    slot2.0.borrow_mut().delay = None;
                    if let Some(root) = weak2.upgrade()
                        && motion2.contains_pointer()
                        && allowed2()
                    {
                        slot2.show(&root, text2, on_copied2);
                    }
                });
            inner.delay = Some(source);
        });
        let (slot, weak) = (copy.clone(), root.downgrade());
        motion.connect_leave(move |motion| {
            if let Some(source) = slot.0.borrow_mut().delay.take() {
                source.remove();
            }
            if slot.0.borrow().button.is_none() {
                return;
            }
            // Not now: GTK is still delivering this crossing and next walks
            // up from the widget the pointer left. When that is the button,
            // removing it here leaves that walk without a parent to reach,
            // and GTK crashes.
            let (slot, weak, motion) = (slot.clone(), weak.clone(), motion.clone());
            glib::idle_add_local_once(move || {
                if let Some(root) = weak.upgrade()
                    && !motion.contains_pointer()
                    && !slot.is_flashing()
                {
                    slot.hide(&root);
                }
            });
        });
        root.add_controller(motion);
        copy
    }

    fn is_flashing(&self) -> bool {
        self.0
            .borrow()
            .button
            .as_ref()
            .is_some_and(|button| button.has_css_class("copied"))
    }

    fn show(
        &self,
        root: &gtk::Box,
        text: Rc<impl Fn() -> Option<String> + 'static>,
        on_copied: Rc<dyn Fn()>,
    ) {
        if self.0.borrow().button.is_some() {
            return;
        }
        let button = ui::button("toolbar-button", Some(Icon::Copy), "", "Copy value");
        button.add_css_class("cell-copy");
        button.set_focus_on_click(false);
        let slot = self.clone();
        let weak_root = root.downgrade();
        button.connect_clicked(move |button| {
            if let Some(text) = text() {
                button.clipboard().set_text(&text);
                on_copied();
                let slot = slot.clone();
                let weak_root = weak_root.clone();
                ui::flash_copied(button, false, 14, move |button| {
                    button.set_child(Some(&ui::icon_label(Some(Icon::Copy), "", 14)));
                    button.set_tooltip_text(Some("Copy value"));
                    if let Some(root) = weak_root.upgrade()
                        && !root.state_flags().contains(gtk::StateFlags::PRELIGHT)
                    {
                        slot.hide(&root);
                    }
                });
            }
        });
        root.add_css_class("copying");
        root.append(&button);
        self.0.borrow_mut().button = Some(button);
    }

    pub fn hide(&self, root: &gtk::Box) {
        let mut inner = self.0.borrow_mut();
        if let Some(source) = inner.delay.take() {
            source.remove();
        }
        if let Some(button) = inner.button.take() {
            drop(inner);
            root.remove(&button);
            root.remove_css_class("copying");
        }
    }
}

/// A grid on a background tab. GTK keeps about 200 rows of cell widgets
/// alive per list, visible or not, at roughly 20 KB a cell: 20 MB for an
/// eight-column result, more for a wide one. A parked grid keeps its model
/// and scroll offset and drops the widgets until its tab shows again.
#[derive(Default)]
pub struct Parked(RefCell<Option<(gtk::SelectionModel, f64, f64)>>);

impl Parked {
    pub fn park(&self, view: &gtk::ColumnView) {
        if self.0.borrow().is_some() {
            return;
        }
        let Some(model) = view.model() else { return };
        let rows = model.n_items();
        let (offset, row_height) = view.vadjustment().map_or((0.0, 0.0), |a| {
            let rh = if rows > 0 {
                a.upper() / f64::from(rows)
            } else {
                0.0
            };
            (a.value(), rh)
        });
        view.set_model(None::<&gtk::SelectionModel>);
        *self.0.borrow_mut() = Some((model, offset, row_height));
        crate::memory::trim_soon();
    }

    pub fn unpark(&self, view: &gtk::ColumnView) {
        let Some((model, offset, stored_row_height)) = self.0.borrow_mut().take() else {
            return;
        };
        let rows = model.n_items();
        view.set_model(Some(&model));
        let Some(adjustment) = view.vadjustment().filter(|_| offset > 0.0 && rows > 0) else {
            return;
        };
        // The list scrolls by anchor row until it has been laid out again,
        // so the first frame shows the row that was at the bottom edge and
        // the exact offset follows once the adjustment knows its range.
        let row_height = if stored_row_height > 0.0 {
            stored_row_height
        } else {
            adjustment.upper() / f64::from(rows)
        };
        if row_height > 0.0 {
            let bottom = ((offset + adjustment.page_size()) / row_height) as u32;
            view.scroll_to(
                bottom.saturating_sub(1).min(rows - 1),
                None,
                gtk::ListScrollFlags::NONE,
                None,
            );
        }
        glib::idle_add_local_once(move || adjustment.set_value(offset));
    }

    pub fn take_model(&self) -> Option<gtk::SelectionModel> {
        self.0.borrow_mut().take().map(|(model, _, _)| model)
    }
}

/// The row index a list item holds.
pub fn row_of(item: &gtk::ListItem) -> Option<usize> {
    item.item()
        .and_downcast::<BoxedAnyObject>()
        .map(|object| *object.borrow::<usize>())
}

/// Resizes a store of `0..count` row indexes incrementally so existing
/// `BoxedAnyObject`s are reused instead of recreating up to 10,000 GObjects.
pub fn fill(store: &gtk::gio::ListStore, count: usize) {
    let old = store.n_items() as usize;
    if count == old {
        return;
    }
    if count > old {
        let added: Vec<BoxedAnyObject> = (old..count).map(BoxedAnyObject::new).collect();
        store.splice(old as u32, 0, &added);
    } else {
        store.splice(count as u32, (old - count) as u32, &[] as &[BoxedAnyObject]);
    }
}

/// The desktop's `defaultColumnWidth`, rule for rule.
pub fn default_column_width(data_type: &str) -> i32 {
    let lower = data_type.to_ascii_lowercase();
    if lower.contains("json") || lower.contains("array") {
        320
    } else if lower.contains("timestamp") {
        230
    } else if lower.contains("text") || lower.contains("character") || lower.contains("uuid") {
        220
    } else if lower.starts_with("bool") {
        110
    } else if numeric_column(data_type) {
        130
    } else {
        160
    }
}

pub struct ResultGrid {
    pub root: gtk::ScrolledWindow,
    view: gtk::ColumnView,
    store: gtk::gio::ListStore,
    /// Borrows the value at (row, column) of the shown result in place so the
    /// grid keeps no copy of its rows.
    value: Values,
    on_copied: Rc<dyn Fn()>,
    version: StdCell<Option<u64>>,
    /// Name and type of each column the view was built for.
    shape: RefCell<Vec<(String, String)>>,
    numeric: RefCell<Vec<bool>>,
    cells: Cells<Cell>,
    parked: Parked,
}

impl ResultGrid {
    pub fn new(
        value: impl Fn(usize, usize, &mut dyn FnMut(&Value)) -> bool + 'static,
        on_copied: impl Fn() + 'static,
    ) -> Self {
        let store = gtk::gio::ListStore::new::<BoxedAnyObject>();
        let selection = gtk::NoSelection::new(Some(store.clone()));
        let view = gtk::ColumnView::new(Some(selection));
        view.add_css_class("grid");
        view.set_show_row_separators(true);
        view.set_show_column_separators(true);
        view.set_reorderable(false);
        let root = gtk::ScrolledWindow::new();
        root.set_child(Some(&view));
        root.set_vexpand(true);
        root.set_hexpand(true);
        Self {
            root,
            view,
            store,
            value: Rc::new(value),
            on_copied: Rc::new(on_copied),
            version: StdCell::new(None),
            shape: RefCell::default(),
            numeric: RefCell::default(),
            cells: Rc::default(),
            parked: Parked::default(),
        }
    }

    /// Drops the row widgets while the grid's tab is in the background.
    pub fn park(&self) {
        self.parked.park(&self.view);
    }

    pub fn unpark(&self) {
        self.parked.unpark(&self.view);
    }

    /// Releases all rows and columns when the query tab switches away from the
    /// read-only grid (e.g. to an embedded table view or empty result).
    pub fn clear(&self) {
        if self.version.get().is_none()
            && self.store.n_items() == 0
            && self.shape.borrow().is_empty()
        {
            return;
        }
        // Take the parked model directly without unparking (which would
        // re-instantiate row widgets for the old rows right before clearing).
        let model = self.parked.take_model().or_else(|| self.view.model());
        self.view.set_model(None::<&gtk::SelectionModel>);
        self.version.set(None);
        self.shape.borrow_mut().clear();
        self.numeric.borrow_mut().clear();
        self.store.remove_all();
        while let Some(column) = self
            .view
            .columns()
            .item(0)
            .and_downcast::<gtk::ColumnViewColumn>()
        {
            self.view.remove_column(&column);
        }
        if let Some(model) = model {
            self.view.set_model(Some(&model));
        }
        crate::memory::trim_soon();
    }

    /// Shows a new result; the same result version again changes nothing.
    pub fn show(&self, version: u64, columns: &[QueryColumn], rows: &[Vec<Value>]) {
        if self.version.get() == Some(version) {
            return;
        }
        self.version.set(Some(version));
        // The same columns again (a re-run, usually) keep the view's
        // columns, and with them the widths the user dragged.
        let same_shape = {
            let current = self.shape.borrow();
            !columns.is_empty()
                && current.len() == columns.len()
                && current
                    .iter()
                    .zip(columns)
                    .all(|((name, ty), col)| name == &col.name && ty == &col.data_type)
        };
        if same_shape {
            fill(&self.store, rows.len());
            let numeric = self.numeric.borrow();
            for cell in self.cells.borrow().values() {
                if let Some((row, col)) = cell.pos.get()
                    && row < rows.len()
                    && let Some(&is_numeric) = numeric.get(col)
                {
                    let val = rows[row].get(col).unwrap_or(&Value::Null);
                    cell.show(val, is_numeric);
                }
            }
            return;
        }
        let shape = columns
            .iter()
            .map(|c| (c.name.clone(), c.data_type.clone()))
            .collect::<Vec<_>>();
        let numeric: Vec<bool> = columns
            .iter()
            .map(|c| numeric_column(&c.data_type))
            .collect();
        *self.shape.borrow_mut() = shape;
        *self.numeric.borrow_mut() = numeric.clone();
        // Detach the model while replacing columns so GTK doesn't tear down
        // and rebuild row cells once per remove_column / append_column.
        let model = self.view.model();
        self.view.set_model(None::<&gtk::SelectionModel>);
        while let Some(column) = self
            .view
            .columns()
            .item(0)
            .and_downcast::<gtk::ColumnViewColumn>()
        {
            self.view.remove_column(&column);
        }
        let share = columns.len() < 6;
        for (index, column) in columns.iter().enumerate() {
            let is_numeric = numeric[index];
            let factory = gtk::SignalListItemFactory::new();
            let cells = self.cells.clone();
            let values = self.value.clone();
            let on_copied = self.on_copied.clone();
            factory.connect_setup(move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
                let cell = Cell::new(values.clone(), on_copied.clone());
                item.set_child(Some(&cell.root));
                cells
                    .borrow_mut()
                    .insert(cell.root.clone().upcast(), Rc::new(cell));
            });
            let cells = self.cells.clone();
            factory.connect_teardown(move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
                if let Some(root) = item.child() {
                    cells.borrow_mut().remove(&root);
                }
            });
            let value = self.value.clone();
            let cells = self.cells.clone();
            factory.connect_bind(move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
                let (Some(row), Some(root)) = (row_of(item), item.child()) else {
                    return;
                };
                if let Some(cell) = cells.borrow().get(&root).cloned() {
                    cell.pos.set(Some((row, index)));
                    show_value(cell, value.clone(), row, index, is_numeric);
                }
            });
            let cells = self.cells.clone();
            factory.connect_unbind(move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
                if let Some(cell) = item
                    .child()
                    .and_then(|root| cells.borrow().get(&root).cloned())
                {
                    cell.pos.set(None);
                    cell.copy.hide(&cell.root);
                }
            });
            let view_column = gtk::ColumnViewColumn::new(Some(&column.name), Some(factory));
            view_column.set_resizable(true);
            view_column.set_fixed_width(170);
            view_column.set_expand(share);
            self.view.append_column(&view_column);
        }
        align_numeric_headers(&self.view, columns);
        fill(&self.store, rows.len());
        if let Some(model) = model {
            self.view.set_model(Some(&model));
        }
    }
}

/// Right-aligns numeric columns' titles over their right-aligned values.
fn align_numeric_headers(view: &gtk::ColumnView, columns: &[QueryColumn]) {
    let Some(header) = view.first_child() else {
        return;
    };
    let mut title = header.first_child();
    for column in columns {
        let Some(widget) = title else {
            return;
        };
        title = widget.next_sibling();
        if numeric_column(&column.data_type)
            && let Some(label) = crate::table::find_label(&widget)
        {
            label.set_hexpand(true);
            label.set_xalign(1.0);
        }
    }
}

/// Fills `cell` with (row, column), retrying once the result is free.
fn show_value(cell: Rc<Cell>, value: Values, row: usize, column: usize, numeric: bool) {
    if cell.pos.get() != Some((row, column)) {
        return;
    }
    let ok = value(row, column, &mut |v| cell.show(v, numeric));
    if !ok {
        glib::idle_add_local_once(move || show_value(cell, value, row, column, numeric));
    }
}

/// Cells by their root widget, so a bind finds the cell it fills; entries
/// go when GTK tears the widget down.
pub type Cells<T> = Rc<RefCell<std::collections::HashMap<gtk::Widget, Rc<T>>>>;
