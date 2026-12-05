//! The tab strip (connection-colored, renamable, collapsible tabs) and the
//! welcome pane shown when no tab is open.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk::prelude::*;
use uuid::Uuid;

use crate::app::{App, set_color_class, set_text};
use crate::icons::{self, Icon};
use crate::state::{State, Tab, TabKind};
use crate::ui;

struct ExpandedTab {
    id: u64,
    overlay: gtk::Overlay,
    content: gtk::Box,
    glyph: gtk::DrawingArea,
    title: gtk::Label,
    pencil: Option<gtk::Button>,
    collapse: gtk::Button,
    close: gtk::Button,
    edge: gtk::Box,
    rename_entry: RefCell<Option<gtk::Entry>>,
    last_title: RefCell<String>,
}

struct CollapsedTab {
    root: gtk::Box,
    title: gtk::Label,
    close: gtk::Button,
    last_title: RefCell<String>,
}

enum TabItem {
    Expanded(ExpandedTab),
    Collapsed(CollapsedTab),
}

impl TabItem {
    fn widget(&self) -> &gtk::Widget {
        match self {
            Self::Expanded(tab) => tab.overlay.upcast_ref(),
            Self::Collapsed(tab) => tab.root.upcast_ref(),
        }
    }

    fn collapsed(&self) -> bool {
        matches!(self, Self::Collapsed(_))
    }

    fn update(&self, app: &App, state: &State, tab: &Tab) {
        match self {
            Self::Expanded(item) => item.update(app, state, tab),
            Self::Collapsed(item) => item.update(tab),
        }
    }
}

pub struct TabStrip {
    pub root: gtk::Box,
    tabs: gtk::Box,
    scroller: gtk::ScrolledWindow,
    items: RefCell<HashMap<u64, TabItem>>,
    order: RefCell<Vec<(u64, bool)>>,
    plus: RefCell<Option<gtk::Button>>,
    plus_profile: Rc<Cell<Option<Uuid>>>,
    last_active: Cell<Option<u64>>,
    signature: RefCell<String>,
}

impl TabStrip {
    pub fn new() -> Self {
        let root = ui::hbox(0);
        root.add_css_class("tabstrip");
        let tabs = ui::hbox(1);
        tabs.set_valign(gtk::Align::End);
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
        scroller.set_hexpand(true);
        scroller.set_propagate_natural_height(true);
        scroller.set_child(Some(&tabs));
        root.append(&scroller);
        Self {
            root,
            tabs,
            scroller,
            items: RefCell::new(HashMap::new()),
            order: RefCell::new(Vec::new()),
            plus: RefCell::new(None),
            plus_profile: Rc::new(Cell::new(None)),
            last_active: Cell::new(None),
            signature: RefCell::new("unset".into()),
        }
    }

    pub fn render(&self, app: &App, state: &State) {
        let active_profile = state
            .active_profile
            .filter(|p| state.workspaces.contains_key(p));
        let mut signature = format!(
            "{:?}|{:?}|{:?}|",
            state.active_tab, state.renaming, active_profile
        );
        for tab in &state.tabs {
            signature.push_str(&format!(
                "{}:{}:{}:{}:{};",
                tab.id,
                tab.title,
                tab.collapsed,
                state.profile_color(tab.profile_id),
                matches!(tab.kind, TabKind::Query)
            ));
        }
        if *self.signature.borrow() == signature {
            return;
        }
        *self.signature.borrow_mut() = signature;
        // Without tabs or a connection to open one on, the strip would be an
        // empty band above the welcome pane.
        self.root
            .set_visible(!state.tabs.is_empty() || active_profile.is_some());
        let plus = self
            .plus
            .borrow_mut()
            .get_or_insert_with(|| {
                let plus = ui::button("toolbar-button", Some(Icon::Plus), "", "New query");
                plus.set_valign(gtk::Align::Center);
                let handle = app.clone();
                let target = self.plus_profile.clone();
                plus.connect_clicked(move |_| {
                    if let Some(profile) = target.get() {
                        handle.update(|state| state.open_query(profile, true));
                    }
                });
                self.tabs.append(&plus);
                plus
            })
            .clone();
        self.plus_profile.set(active_profile);
        plus.set_visible(active_profile.is_some());

        let new_order: Vec<(u64, bool)> = state.tabs.iter().map(|t| (t.id, t.collapsed)).collect();
        let mut items = self.items.borrow_mut();
        if *self.order.borrow() != new_order {
            let wanted: HashMap<u64, bool> = new_order.iter().copied().collect();
            items.retain(|id, item| {
                let keep = wanted.get(id) == Some(&item.collapsed());
                if !keep {
                    self.tabs.remove(item.widget());
                }
                keep
            });
            let mut prev: Option<gtk::Widget> = None;
            for tab in &state.tabs {
                let is_new = !items.contains_key(&tab.id);
                let item = items.entry(tab.id).or_insert_with(|| {
                    if tab.collapsed {
                        TabItem::Collapsed(build_collapsed_tab(app, tab))
                    } else {
                        TabItem::Expanded(build_expanded_tab(app, state, tab))
                    }
                });
                let widget = item.widget();
                if is_new {
                    self.tabs.insert_child_after(widget, prev.as_ref());
                } else {
                    self.tabs.reorder_child_after(widget, prev.as_ref());
                }
                prev = Some(widget.clone());
            }
            self.tabs.reorder_child_after(&plus, prev.as_ref());
            *self.order.borrow_mut() = new_order;
        }
        let mut active_widget = None;
        for tab in &state.tabs {
            if let Some(item) = items.get(&tab.id) {
                item.update(app, state, tab);
                if state.active_tab == Some(tab.id) {
                    active_widget = Some(item.widget().clone());
                }
            }
        }
        drop(items);
        // Newly selected tabs scroll into view.
        let active_changed = self.last_active.replace(state.active_tab) != state.active_tab;
        if active_changed && let Some(widget) = active_widget {
            let scroller = self.scroller.clone();
            gtk::glib::idle_add_local_once(move || {
                if let Some(bounds) = widget.compute_bounds(&scroller) {
                    let adjustment = scroller.hadjustment();
                    if adjustment.upper() <= adjustment.page_size() {
                        return;
                    }
                    let (left, right) = (
                        f64::from(bounds.x()),
                        f64::from(bounds.x() + bounds.width()),
                    );
                    let value = adjustment.value();
                    if left < 0.0 {
                        adjustment.set_value(value + left);
                    } else if right > adjustment.page_size() {
                        adjustment.set_value(value + right - adjustment.page_size());
                    }
                }
            });
        }
    }
}

fn build_expanded_tab(app: &App, state: &State, tab: &Tab) -> ExpandedTab {
    let id = tab.id;
    let color = state.profile_color(tab.profile_id);
    let content = ui::hbox(6);
    content.add_css_class("tab");
    content.set_focusable(true);
    let glyph = icons::image(
        if tab.kind == TabKind::Query {
            Icon::Code
        } else {
            Icon::Table
        },
        13,
    );
    glyph.add_css_class("tab-icon");
    glyph.add_css_class(&ui::color_class(color));
    content.append(&glyph);
    let title = ui::ellipsized(&tab.title, &[]);
    title.set_max_width_chars(24);
    content.append(&title);
    let pencil = (tab.kind == TabKind::Query).then(|| {
        let pencil = ui::button(
            "tab-close",
            Some(Icon::Pencil),
            "",
            &format!("Rename {}", tab.title),
        );
        pencil.add_css_class("hover-only");
        let handle = app.clone();
        pencil.connect_clicked(move |_| {
            handle.update(|state| state.renaming = Some(id));
        });
        content.append(&pencil);
        pencil
    });
    let collapse = ui::button(
        "tab-close",
        Some(Icon::Collapse),
        "",
        &format!("Collapse {}", tab.title),
    );
    let handle = app.clone();
    collapse.connect_clicked(move |_| handle.update(|state| state.collapse_tab(id)));
    content.append(&collapse);
    let close = ui::button(
        "tab-close",
        Some(Icon::Close),
        "",
        &format!("Close {}", tab.title),
    );
    let handle = app.clone();
    close.connect_clicked(move |_| handle.update(|state| state.close_tab(id)));
    content.append(&close);
    // The whole tab selects; double-click renames a query; middle-click
    // closes.
    let click = gtk::GestureClick::new();
    click.set_button(0);
    let handle = app.clone();
    let query = tab.kind == TabKind::Query;
    click.connect_pressed(move |gesture, presses, x, y| {
        if on_button(gesture, x, y) {
            return;
        }
        match gesture.current_button() {
            2 => handle.update(|state| state.close_tab(id)),
            1 if presses == 2 && query => handle.update(|state| state.renaming = Some(id)),
            1 => handle.update(|state| state.select_tab(id)),
            _ => {}
        }
    });
    content.add_controller(click);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&content));
    let edge = ui::hbox(0);
    edge.add_css_class("tab-edge");
    edge.add_css_class(&ui::color_class(color));
    edge.set_size_request(-1, 2);
    edge.set_valign(gtk::Align::Start);
    edge.set_can_target(false);
    overlay.add_overlay(&edge);
    ExpandedTab {
        id,
        overlay,
        content,
        glyph,
        title,
        pencil,
        collapse,
        close,
        edge,
        rename_entry: RefCell::new(None),
        last_title: RefCell::new(String::new()),
    }
}

impl ExpandedTab {
    fn update(&self, app: &App, state: &State, tab: &Tab) {
        let active = state.active_tab == Some(self.id);
        let renaming = state.renaming == Some(self.id);
        let color = state.profile_color(tab.profile_id);
        if active {
            self.content.add_css_class("active");
            self.close.remove_css_class("hover-only");
        } else {
            self.content.remove_css_class("active");
            self.close.add_css_class("hover-only");
        }
        self.collapse.set_visible(active);
        self.edge.set_visible(active);
        set_color_class(&self.glyph, color);
        set_color_class(&self.edge, color);
        if *self.last_title.borrow() != tab.title {
            *self.last_title.borrow_mut() = tab.title.clone();
            set_text(&self.title, &tab.title);
            self.content.set_tooltip_text(Some(&tab.title));
            self.content
                .update_property(&[gtk::accessible::Property::Label(&tab.title)]);
            if let Some(pencil) = &self.pencil {
                let tip = format!("Rename {}", tab.title);
                pencil.set_tooltip_text(Some(&tip));
                pencil.update_property(&[gtk::accessible::Property::Label(&tip)]);
            }
            let collapse_tip = format!("Collapse {}", tab.title);
            self.collapse.set_tooltip_text(Some(&collapse_tip));
            self.collapse
                .update_property(&[gtk::accessible::Property::Label(&collapse_tip)]);
            let close_tip = format!("Close {}", tab.title);
            self.close.set_tooltip_text(Some(&close_tip));
            self.close
                .update_property(&[gtk::accessible::Property::Label(&close_tip)]);
        }
        if renaming {
            if self.rename_entry.borrow().is_none() {
                self.title.set_visible(false);
                if let Some(pencil) = &self.pencil {
                    pencil.set_visible(false);
                }
                let id = self.id;
                let entry = gtk::Entry::new();
                entry.add_css_class("tab-title-input");
                entry.set_text(&tab.title);
                entry.set_width_chars(14);
                entry.set_max_width_chars(14);
                let handle = app.clone();
                entry.connect_activate(move |entry| {
                    let title = entry.text().to_string();
                    handle.update(move |state| state.rename_tab(id, &title));
                });
                let keys = gtk::EventControllerKey::new();
                let handle = app.clone();
                keys.connect_key_pressed(move |_, key, _, _| {
                    if key == gtk::gdk::Key::Escape {
                        handle.update(|state| state.renaming = None);
                        return gtk::glib::Propagation::Stop;
                    }
                    gtk::glib::Propagation::Proceed
                });
                entry.add_controller(keys);
                let focus = gtk::EventControllerFocus::new();
                let handle = app.clone();
                let weak = entry.downgrade();
                focus.connect_leave(move |_| {
                    if let Some(entry) = weak.upgrade() {
                        let title = entry.text().to_string();
                        handle.update(move |state| {
                            if state.renaming == Some(id) {
                                state.rename_tab(id, &title);
                            }
                        });
                    }
                });
                entry.add_controller(focus);
                self.content.insert_child_after(&entry, Some(&self.glyph));
                *self.rename_entry.borrow_mut() = Some(entry.clone());
                let entry = entry.downgrade();
                gtk::glib::idle_add_local_once(move || {
                    if let Some(entry) = entry.upgrade() {
                        entry.grab_focus();
                        entry.select_region(0, -1);
                    }
                });
            }
        } else if let Some(entry) = self.rename_entry.borrow_mut().take() {
            self.content.remove(&entry);
            self.title.set_visible(true);
            if let Some(pencil) = &self.pencil {
                pencil.set_visible(true);
            }
        }
    }
}

fn build_collapsed_tab(app: &App, tab: &Tab) -> CollapsedTab {
    let id = tab.id;
    let content = ui::hbox(2);
    content.add_css_class("tab");
    content.add_css_class("collapsed");
    let column = ui::vbox(0);
    column.set_valign(gtk::Align::Center);
    column.append(&icons::image(Icon::Expand, 12));
    let title = ui::ellipsized(&tab.title, &["faint"]);
    title.set_max_width_chars(5);
    title.add_css_class("size-11");
    column.append(&title);
    column.set_hexpand(true);
    content.append(&column);
    // Keep the collapsed tab narrow; the column's hexpand would otherwise
    // stretch it across the whole strip.
    content.set_hexpand(false);
    let close = ui::button(
        "tab-close",
        Some(Icon::Close),
        "",
        &format!("Close {}", tab.title),
    );
    let handle = app.clone();
    close.connect_clicked(move |_| handle.update(|state| state.close_tab(id)));
    content.append(&close);
    let click = gtk::GestureClick::new();
    let handle = app.clone();
    click.connect_pressed(move |gesture, _, x, y| {
        if !on_button(gesture, x, y) {
            handle.update(|state| state.select_tab(id));
        }
    });
    content.add_controller(click);
    CollapsedTab {
        root: content,
        title,
        close,
        last_title: RefCell::new(String::new()),
    }
}

impl CollapsedTab {
    fn update(&self, tab: &Tab) {
        if *self.last_title.borrow() != tab.title {
            *self.last_title.borrow_mut() = tab.title.clone();
            set_text(&self.title, &tab.title);
            self.root
                .set_tooltip_text(Some(&format!("Expand {}", tab.title)));
            let close_tip = format!("Close {}", tab.title);
            self.close.set_tooltip_text(Some(&close_tip));
            self.close
                .update_property(&[gtk::accessible::Property::Label(&close_tip)]);
        }
    }
}

/// Whether a press on a tab landed on one of its buttons (close, collapse,
/// rename). The tab's own gesture sees the press first and would select the
/// tab, re-rendering the strip and removing the button before it could
/// receive its click. Hit-tests each button's own area: `Widget::pick`
/// misses these buttons inside the padded tab.
fn on_button(gesture: &gtk::GestureClick, x: f64, y: f64) -> bool {
    let Some(widget) = gesture.widget() else {
        return false;
    };
    let point = gtk::graphene::Point::new(x as f32, y as f32);
    let mut child = widget.first_child();
    while let Some(current) = child {
        if current.is::<gtk::Button>()
            && let Some(inner) = widget.compute_point(&current, &point)
            && current.contains(f64::from(inner.x()), f64::from(inner.y()))
        {
            return true;
        }
        child = current.next_sibling();
    }
    false
}

pub struct Welcome {
    pub root: gtk::Box,
    title: gtk::Label,
    message: gtk::Label,
}

impl Welcome {
    pub fn new() -> Self {
        let root = ui::vbox(0);
        root.add_css_class("canvas");
        root.set_valign(gtk::Align::Fill);
        let column = ui::vbox(0);
        column.set_halign(gtk::Align::Center);
        column.set_valign(gtk::Align::Start);
        column.set_margin_top(140);
        let icon = ui::vbox(0);
        icon.add_css_class("welcome-icon");
        icon.set_halign(gtk::Align::Center);
        let glyph = icons::image(crate::icons::Icon::Database, 28);
        glyph.set_vexpand(true);
        icon.append(&glyph);
        let title = ui::label("", &["bold", "size-20", "strong"]);
        title.set_xalign(0.5);
        title.set_margin_top(22);
        let message = ui::label("", &["muted"]);
        message.set_xalign(0.5);
        message.set_justify(gtk::Justification::Center);
        message.set_wrap(true);
        message.set_max_width_chars(72);
        message.set_margin_top(8);
        column.append(&icon);
        column.append(&title);
        column.append(&message);
        root.append(&column);
        Self {
            root,
            title,
            message,
        }
    }

    pub fn refresh(&self, state: &State) {
        let profile = state.active_profile.and_then(|id| state.profile(id));
        let connected = profile.is_some_and(|p| state.workspaces.contains_key(&p.id));
        set_text(
            &self.title,
            profile.map_or("No connection selected", |p| p.name.as_str()),
        );
        let message = match (profile, connected) {
            (Some(_), true) => {
                "Choose a table from the sidebar or open a new query with the plus button above."
            }
            (Some(_), false) => {
                "This connection is selected but not connected. Select it again to connect."
            }
            (None, _) if state.profiles.is_empty() => {
                "Create a connection from the sidebar to get started."
            }
            (None, _) => "Select a saved connection from the sidebar to browse its data.",
        };
        set_text(&self.message, message);
    }
}
