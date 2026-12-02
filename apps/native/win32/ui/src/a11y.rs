//! The accessibility tree a frame records: every interactive control and
//! the containers around them, with names, values and states. The Win32
//! backend serves it through UI Automation.

use crate::geom::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Window,
    Group,
    Pane,
    Dialog,
    Button,
    /// A button that opens a menu or list.
    MenuButton,
    CheckBox,
    ComboBox,
    Edit,
    Text,
    Link,
    List,
    ListItem,
    Menu,
    MenuItem,
    Tab,
    TabItem,
    Tree,
    TreeItem,
    Table,
    Row,
    Cell,
    Header,
    ToolTip,
    ProgressBar,
    Separator,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: u64,
    pub parent: Option<u64>,
    pub role: Role,
    pub name: String,
    /// A text field's text, a combo box's selection, a cell's value.
    pub value: Option<String>,
    pub rect: Rect,
    pub enabled: bool,
    pub focusable: bool,
    pub selected: Option<bool>,
    pub toggled: Option<bool>,
    pub expanded: Option<bool>,
    pub read_only: bool,
    pub password: bool,
    /// The keyboard shortcut a screen reader announces.
    pub shortcut: Option<String>,
}

impl Node {
    pub fn new(id: u64, role: Role, name: impl Into<String>, rect: Rect) -> Self {
        Node {
            id,
            parent: None,
            role,
            name: name.into(),
            value: None,
            rect,
            enabled: true,
            focusable: false,
            selected: None,
            toggled: None,
            expanded: None,
            read_only: false,
            password: false,
            shortcut: None,
        }
    }

    /// Controls that act when invoked (UIA's Invoke pattern).
    pub fn invokable(&self) -> bool {
        matches!(
            self.role,
            Role::Button
                | Role::MenuButton
                | Role::Link
                | Role::MenuItem
                | Role::ListItem
                | Role::TabItem
                | Role::TreeItem
                | Role::Row
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub focus: Option<u64>,
    by_id: std::collections::HashMap<u64, usize>,
    children_of: std::collections::HashMap<Option<u64>, Vec<usize>>,
}

impl PartialEq for Tree {
    fn eq(&self, other: &Self) -> bool {
        self.focus == other.focus && self.nodes == other.nodes
    }
}

impl Tree {
    pub fn new(nodes: Vec<Node>, focus: Option<u64>) -> Self {
        let mut by_id = std::collections::HashMap::with_capacity(nodes.len());
        let mut children_of: std::collections::HashMap<Option<u64>, Vec<usize>> =
            std::collections::HashMap::new();
        for (index, node) in nodes.iter().enumerate() {
            by_id.insert(node.id, index);
            children_of.entry(node.parent).or_default().push(index);
        }
        Self {
            nodes,
            focus,
            by_id,
            children_of,
        }
    }

    pub fn get(&self, id: u64) -> Option<&Node> {
        self.by_id
            .get(&id)
            .and_then(|&index| self.nodes.get(index))
            .or_else(|| self.nodes.iter().find(|n| n.id == id))
    }

    pub fn children(&self, id: Option<u64>) -> impl Iterator<Item = &Node> {
        let indices = self.children_of.get(&id).map(Vec::as_slice).unwrap_or(&[]);
        indices.iter().filter_map(|&index| self.nodes.get(index))
    }

    /// The deepest node containing `p`, preferring later (topmost) nodes.
    pub fn hit(&self, p: crate::geom::Pos2) -> Option<&Node> {
        let mut parent = None;
        let mut best = None;
        loop {
            let next = self.children(parent).filter(|n| n.rect.contains(p)).last();
            match next {
                Some(n) => {
                    best = Some(n);
                    parent = Some(n.id);
                }
                None => return best,
            }
        }
    }
}
