//! The `--scan` command-line mode.

use crate::scan::tree::{ROOT, Tree};

/// The `n` largest entries directly under the scanned folder: (path, bytes).
pub fn top_n(tree: &Tree, n: usize) -> Vec<(String, u64)> {
    tree.children(ROOT)
        .into_iter()
        .take(n)
        .map(|c| (tree.path(c), tree.size(c)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::tree::{NodeKind, ROOT, Tree};

    #[test]
    fn top_n_lists_largest_children() {
        let mut t = Tree::new("C:\\Users\\Sam");
        let dl = t.add(ROOT, "Downloads", NodeKind::Dir, 0, 0);
        t.add(dl, "a.iso", NodeKind::File, 700, 1);
        let docs = t.add(ROOT, "Documents", NodeKind::Dir, 0, 0);
        t.add(docs, "x.docx", NodeKind::File, 2000, 1);
        t.finalize();
        assert_eq!(top_n(&t, 5), vec![("C:\\Users\\Sam\\Documents".to_string(), 2000), ("C:\\Users\\Sam\\Downloads".to_string(), 700)]);
        assert_eq!(top_n(&t, 1).len(), 1);
    }
}
