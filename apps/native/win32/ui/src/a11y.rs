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
    /// `(node_index, sibling_index)` within `children_of[node.parent]`.
    by_id: std::collections::HashMap<u64, (usize, usize)>,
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
            let siblings = children_of.entry(node.parent).or_default();
            let sibling_index = siblings.len();
            siblings.push(index);
            by_id.insert(node.id, (index, sibling_index));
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
            .and_then(|&(index, _)| self.nodes.get(index))
    }

    pub fn next_sibling(&self, id: u64) -> Option<&Node> {
        let &(index, sibling_index) = self.by_id.get(&id)?;
        let parent = self.nodes.get(index)?.parent;
        let siblings = self.children_of.get(&parent)?;
        let &next_index = siblings.get(sibling_index + 1)?;
        self.nodes.get(next_index)
    }

    pub fn prev_sibling(&self, id: u64) -> Option<&Node> {
        let &(index, sibling_index) = self.by_id.get(&id)?;
        let prev_sibling = sibling_index.checked_sub(1)?;
        let parent = self.nodes.get(index)?.parent;
        let siblings = self.children_of.get(&parent)?;
        let &prev_index = siblings.get(prev_sibling)?;
        self.nodes.get(prev_index)
    }

    pub fn children(&self, id: Option<u64>) -> impl DoubleEndedIterator<Item = &Node> {
        let indices = self.children_of.get(&id).map(Vec::as_slice).unwrap_or(&[]);
        indices.iter().filter_map(|&index| self.nodes.get(index))
    }

    /// The deepest node containing `p`, preferring later (topmost) nodes.
    pub fn hit(&self, p: crate::geom::Pos2) -> Option<&Node> {
        let mut parent = None;
        let mut best = None;
        loop {
            let next = self.children(parent).rfind(|n| n.rect.contains(p));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sibling_navigation_is_exact_for_roots_and_children() {
        let r = Rect::NOTHING;
        let a = Node::new(1, Role::Group, "a", r);
        let b = Node::new(2, Role::Group, "b", r);
        let mut c1 = Node::new(3, Role::Button, "c1", r);
        c1.parent = Some(1);
        let mut c2 = Node::new(4, Role::Button, "c2", r);
        c2.parent = Some(1);
        let mut c3 = Node::new(5, Role::Button, "c3", r);
        c3.parent = Some(1);
        let tree = Tree::new(vec![a, b, c1, c2, c3], None);

        assert_eq!(tree.prev_sibling(1), None);
        assert_eq!(tree.next_sibling(1).map(|n| n.id), Some(2));
        assert_eq!(tree.prev_sibling(2).map(|n| n.id), Some(1));
        assert_eq!(tree.next_sibling(2), None);

        assert_eq!(tree.prev_sibling(3), None);
        assert_eq!(tree.next_sibling(3).map(|n| n.id), Some(4));
        assert_eq!(tree.prev_sibling(4).map(|n| n.id), Some(3));
        assert_eq!(tree.next_sibling(4).map(|n| n.id), Some(5));
        assert_eq!(tree.prev_sibling(5).map(|n| n.id), Some(4));
        assert_eq!(tree.next_sibling(5), None);
    }
}
