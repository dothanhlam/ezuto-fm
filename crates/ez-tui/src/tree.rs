use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ez_core::FileSource;

// ── Tree node ─────────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct TreeNode {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub is_expanded: bool,
    pub is_last_child: bool,
    /// For each ancestor at depth 1..depth: true = draw │, false = draw space.
    pub prefix_lines: Vec<bool>,
}

impl TreeNode {
    /// Build the tree-connector prefix string: "│   ├── " etc.
    pub fn draw_prefix(&self) -> String {
        let mut s = String::new();
        for &has_line in &self.prefix_lines {
            s.push_str(if has_line { "│   " } else { "    " });
        }
        if self.depth > 0 {
            s.push_str(if self.is_last_child {
                "└── "
            } else {
                "├── "
            });
        }
        s
    }
}

// ── Tree state ────────────────────────────────────────────────────────────────

pub struct TreeState {
    pub root: PathBuf,
    pub expanded: HashSet<PathBuf>,
    pub nodes: Vec<TreeNode>,
    pub cursor: usize,
    pub scroll: usize,
}

impl TreeState {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            expanded: HashSet::new(),
            nodes: Vec::new(),
            cursor: 0,
            scroll: 0,
        }
    }

    /// Expand every ancestor of `target` so it becomes visible in the tree.
    pub fn expand_to(&mut self, target: &Path) {
        self.expanded.insert(self.root.clone());
        let mut current = target;
        loop {
            match current.parent() {
                Some(parent) if parent.starts_with(&self.root) => {
                    self.expanded.insert(parent.to_path_buf());
                    if parent == self.root {
                        break;
                    }
                    current = parent;
                }
                _ => break,
            }
        }
    }

    pub fn adjust_scroll(&mut self, viewport: usize) {
        if self.cursor < self.scroll {
            self.scroll = self.cursor;
        } else if viewport > 0 && self.cursor >= self.scroll + viewport {
            self.scroll = self.cursor.saturating_sub(viewport) + 1;
        }
    }
}

// ── Tree builder ──────────────────────────────────────────────────────────────

/// Build a flat list of visible `TreeNode`s from `root` and the expansion set.
pub fn build_tree_nodes(
    root: &Path,
    expanded: &HashSet<PathBuf>,
    source: &dyn FileSource,
) -> Vec<TreeNode> {
    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.to_string_lossy().into_owned());

    let is_expanded = expanded.contains(root);
    let mut nodes = vec![TreeNode {
        path: root.to_path_buf(),
        name: root_name,
        depth: 0,
        is_expanded,
        is_last_child: true,
        prefix_lines: vec![],
    }];

    if is_expanded {
        append_children(root, vec![], expanded, source, &mut nodes);
    }

    nodes
}

fn append_children(
    dir: &Path,
    child_prefix_lines: Vec<bool>,
    expanded: &HashSet<PathBuf>,
    source: &dyn FileSource,
    nodes: &mut Vec<TreeNode>,
) {
    let new_depth = child_prefix_lines.len() + 1;

    let mut children: Vec<PathBuf> = source
        .list_dir(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.is_dir && e.name != "..")
        .map(|e| e.path.clone())
        .collect();
    children.sort();

    let n = children.len();
    for (i, child) in children.into_iter().enumerate() {
        let is_last = i == n - 1;
        let name = child
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let is_expanded = expanded.contains(&child);

        nodes.push(TreeNode {
            path: child.clone(),
            name,
            depth: new_depth,
            is_expanded,
            is_last_child: is_last,
            prefix_lines: child_prefix_lines.clone(),
        });

        if is_expanded {
            let mut grand = child_prefix_lines.clone();
            grand.push(!is_last);
            append_children(&child, grand, expanded, source, nodes);
        }
    }
}
