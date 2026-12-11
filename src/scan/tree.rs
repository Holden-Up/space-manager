//! The in-memory size tree: one flat Vec of nodes, names in one shared String.

/// Index of a node in a [`Tree`].
pub type NodeId = u32;
/// The root node is always the first one.
pub const ROOT: NodeId = 0;
const NONE: NodeId = u32::MAX;

/// What a node stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeKind {
    Dir,
    File,
    /// A symlink or junction. Counted as 0 bytes and never entered.
    Link,
    /// All files under the small-file threshold in one folder, merged.
    SmallFiles,
    /// A folder the scan was not allowed to read.
    Denied,
}

#[derive(Debug, Clone)]
struct Node {
    parent: NodeId,
    first_child: NodeId,
    next_sibling: NodeId,
    name_start: u32,
    name_len: u32,
    size: u64,
    files: u32,
    kind: NodeKind,
    removed: bool,
}

/// A compact size tree. Build it with [`Tree::add`], then call
/// [`Tree::finalize`] once to roll sizes up into folders.
#[derive(Debug, Clone)]
pub struct Tree {
    nodes: Vec<Node>,
    names: String,
}

impl Tree {
    /// A tree whose root is the folder at `root_path`.
    pub fn new(root_path: &str) -> Tree {
        let mut t = Tree { nodes: Vec::new(), names: String::new() };
        t.push(NONE, root_path, NodeKind::Dir, 0, 0);
        t
    }

    fn push(&mut self, parent: NodeId, name: &str, kind: NodeKind, size: u64, files: u32) -> NodeId {
        let id = self.nodes.len() as NodeId;
        let name_start = self.names.len() as u32;
        self.names.push_str(name);
        let next_sibling = if parent == NONE {
            NONE
        } else {
            let p = &mut self.nodes[parent as usize];
            std::mem::replace(&mut p.first_child, id)
        };
        self.nodes.push(Node {
            parent,
            first_child: NONE,
            next_sibling,
            name_start,
            name_len: name.len() as u32,
            size,
            files,
            kind,
            removed: false,
        });
        id
    }

    /// Adds a child under `parent` and returns its id.
    pub fn add(&mut self, parent: NodeId, name: &str, kind: NodeKind, size: u64, files: u32) -> NodeId {
        self.push(parent, name, kind, size, files)
    }

    /// Adds every node's size and file count into its parent folders.
    /// Call once, after the last `add`.
    pub fn finalize(&mut self) {
        // Children always have higher ids than their parents.
        for id in (1..self.nodes.len()).rev() {
            let (parent, size, files) = {
                let n = &self.nodes[id];
                (n.parent, n.size, n.files)
            };
            let p = &mut self.nodes[parent as usize];
            p.size += size;
            p.files += files;
        }
    }

    pub fn name(&self, id: NodeId) -> &str {
        let n = &self.nodes[id as usize];
        &self.names[n.name_start as usize..(n.name_start + n.name_len) as usize]
    }

    pub fn kind(&self, id: NodeId) -> NodeKind {
        self.nodes[id as usize].kind
    }

    pub fn size(&self, id: NodeId) -> u64 {
        self.nodes[id as usize].size
    }

    pub fn files(&self, id: NodeId) -> u32 {
        self.nodes[id as usize].files
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        match self.nodes[id as usize].parent {
            NONE => None,
            p => Some(p),
        }
    }

    /// Children of `id`, largest first.
    pub fn children(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut c = self.nodes[id as usize].first_child;
        while c != NONE {
            out.push(c);
            c = self.nodes[c as usize].next_sibling;
        }
        out.sort_by(|a, b| self.size(*b).cmp(&self.size(*a)).then(a.cmp(b)));
        out
    }

    /// Full path of `id`. Parts are joined with `\`, or with `/` when the
    /// root is a Unix path (development runs on Linux).
    pub fn path(&self, id: NodeId) -> String {
        let sep = if self.name(ROOT).starts_with('/') { '/' } else { '\\' };
        let mut parts = Vec::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            parts.push(self.name(c));
            cur = self.parent(c);
        }
        let mut out = String::new();
        for part in parts.iter().rev() {
            if !out.is_empty() && !out.ends_with(sep) {
                out.push(sep);
            }
            out.push_str(part);
        }
        out
    }

    /// Takes a deleted item out of the tree: its size leaves every parent
    /// folder, and it and everything inside it are marked removed.
    pub fn remove(&mut self, id: NodeId) {
        if id == ROOT || self.nodes[id as usize].removed {
            return;
        }
        let (size, files) = (self.size(id), self.files(id));
        let mut cur = self.parent(id);
        while let Some(p) = cur {
            let n = &mut self.nodes[p as usize];
            n.size -= size;
            n.files -= files;
            cur = self.parent(p);
        }
        let parent = self.nodes[id as usize].parent;
        let next = self.nodes[id as usize].next_sibling;
        if self.nodes[parent as usize].first_child == id {
            self.nodes[parent as usize].first_child = next;
        } else {
            let mut c = self.nodes[parent as usize].first_child;
            while c != NONE {
                if self.nodes[c as usize].next_sibling == id {
                    self.nodes[c as usize].next_sibling = next;
                    break;
                }
                c = self.nodes[c as usize].next_sibling;
            }
        }
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            self.nodes[n as usize].removed = true;
            let mut c = self.nodes[n as usize].first_child;
            while c != NONE {
                stack.push(c);
                c = self.nodes[c as usize].next_sibling;
            }
        }
    }

    pub fn is_removed(&self, id: NodeId) -> bool {
        self.nodes[id as usize].removed
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolls_up_and_sorts() {
        let mut t = Tree::new("C:\\Users\\Sam");
        let dl = t.add(ROOT, "Downloads", NodeKind::Dir, 0, 0);
        t.add(dl, "a.iso", NodeKind::File, 700, 1);
        t.add(dl, "12 small files", NodeKind::SmallFiles, 50, 12);
        let docs = t.add(ROOT, "Documents", NodeKind::Dir, 0, 0);
        t.add(docs, "x.docx", NodeKind::File, 2000, 1);
        t.finalize();
        assert_eq!(t.size(ROOT), 2750);
        assert_eq!(t.files(ROOT), 14);
        assert_eq!(t.children(ROOT), vec![docs, dl]);
        assert_eq!(t.path(dl), "C:\\Users\\Sam\\Downloads");
        assert_eq!(t.parent(dl), Some(ROOT));
        assert_eq!(t.parent(ROOT), None);
        assert_eq!(t.len(), 6);
    }

    #[test]
    fn unix_roots_join_with_slash() {
        let mut t = Tree::new("/tmp/x");
        let d = t.add(ROOT, "sub", NodeKind::Dir, 0, 0);
        let f = t.add(d, "f", NodeKind::File, 1, 1);
        t.finalize();
        assert_eq!(t.path(f), "/tmp/x/sub/f");
    }

    #[test]
    fn remove_subtracts_and_hides() {
        let mut t = Tree::new("C:\\Users\\Sam");
        let dl = t.add(ROOT, "Downloads", NodeKind::Dir, 0, 0);
        let iso = t.add(dl, "a.iso", NodeKind::File, 700, 1);
        let keep = t.add(dl, "b.zip", NodeKind::File, 100, 1);
        t.finalize();
        t.remove(iso);
        assert_eq!(t.size(ROOT), 100);
        assert_eq!(t.size(dl), 100);
        assert_eq!(t.files(ROOT), 1);
        assert_eq!(t.children(dl), vec![keep]);
        assert!(t.is_removed(iso));
        t.remove(dl);
        assert_eq!(t.size(ROOT), 0);
        assert!(t.children(ROOT).is_empty());
        assert!(t.is_removed(keep), "contents of a removed folder are removed too");
    }

    #[test]
    fn keeps_unicode_names() {
        let mut t = Tree::new("C:\\");
        let id = t.add(ROOT, "Résumé 日本.txt", NodeKind::File, 1, 1);
        t.finalize();
        assert_eq!(t.name(id), "Résumé 日本.txt");
        assert_eq!(t.path(id), "C:\\Résumé 日本.txt");
    }
}
