//! What the window shows, computed without any drawing code.

use std::time::Duration;

use crate::apps::AppIndex;
use crate::classify::{Category, Tier};
use crate::paths::norm;
use crate::format::format_size;
use crate::scan::tree::{NodeId, Tree};

/// A finished scan, ready to show.
#[derive(Debug, Clone)]
pub struct Scanned {
    pub tree: Tree,
    pub cats: Vec<Category>,
    pub summary: Vec<(Category, u64)>,
    /// (total, free) of the drive, only when a whole drive was scanned.
    pub drive: Option<(u64, u64)>,
    pub elapsed: Duration,
}

/// Segments of the drive bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Protected,
    Apps,
    YourFiles,
    Review,
    Safe,
    Other,
    Free,
}

impl Group {
    pub fn of(c: Category) -> Group {
        match (c, c.tier()) {
            (Category::System, _) => Group::Protected,
            (Category::InstalledApp, _) => Group::Apps,
            (Category::YourFiles, _) => Group::YourFiles,
            (_, Tier::Safe) => Group::Safe,
            (_, Tier::Review) => Group::Review,
            _ => Group::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Group::Protected => "Protected",
            Group::Apps => "Apps",
            Group::YourFiles => "Your files",
            Group::Review => "To review",
            Group::Safe => "Safe to clean",
            Group::Other => "Other",
            Group::Free => "Free",
        }
    }
}

const BAR_ORDER: [Group; 7] =
    [Group::Protected, Group::Apps, Group::YourFiles, Group::Review, Group::Safe, Group::Other, Group::Free];

/// The drive bar, in a fixed order. With drive info, used space the scan
/// couldn't see is counted as Other, and free space comes last.
pub fn bar_segments(summary: &[(Category, u64)], drive: Option<(u64, u64)>) -> Vec<(Group, u64)> {
    let mut sizes = [0u64; 7];
    for &(c, b) in summary {
        let g = Group::of(c);
        sizes[BAR_ORDER.iter().position(|x| *x == g).unwrap_or(5)] += b;
    }
    if let Some((total, free)) = drive {
        let scanned: u64 = summary.iter().map(|(_, b)| b).sum();
        sizes[5] += total.saturating_sub(free).saturating_sub(scanned);
        sizes[6] = free;
    }
    BAR_ORDER.iter().copied().zip(sizes).filter(|(_, b)| *b > 0).collect()
}

/// Bytes worth freeing: safe to clean or worth a look. Unrecognised
/// folders can be deleted too, but aren't suggested.
pub fn reclaimable(summary: &[(Category, u64)]) -> u64 {
    summary.iter().filter(|(c, _)| matches!(c.tier(), Tier::Safe | Tier::Review)).map(|(_, b)| b).sum()
}

const MAX_FILTERED_ROWS: usize = 500;

/// Rows for the table. Without a filter: the folder's contents, largest
/// first. With one: the top of each area in that category, anywhere.
pub fn rows(tree: &Tree, cats: &[Category], dir: NodeId, filter: Option<Category>) -> Vec<NodeId> {
    let Some(f) = filter else { return tree.children(dir) };
    let mut out: Vec<NodeId> = (1..tree.len() as NodeId)
        .filter(|&id| !tree.is_removed(id) && cats[id as usize] == f && tree.parent(id).is_none_or(|p| cats[p as usize] != f))
        .collect();
    out.sort_by_key(|&id| std::cmp::Reverse(tree.size(id)));
    out.truncate(MAX_FILTERED_ROWS);
    out
}

/// Scanned size of each installed app's folder, in the same order as
/// `apps.apps`; `None` when the scan didn't cover it.
pub fn app_sizes(tree: &Tree, cats: &[Category], apps: &AppIndex) -> Vec<Option<u64>> {
    let mut sizes: Vec<Option<u64>> = vec![None; apps.apps.len()];
    for id in 1..tree.len() as NodeId {
        let is_top = cats[id as usize] == Category::InstalledApp
            && !tree.is_removed(id)
            && tree.parent(id).is_none_or(|p| cats[p as usize] != Category::InstalledApp);
        if !is_top {
            continue;
        }
        let path = norm(&tree.path(id));
        if let Some(app) = apps.app_for(&path)
            && let Some(i) = apps.apps.iter().position(|a| std::ptr::eq(a, app))
        {
            *sizes[i].get_or_insert(0) += tree.size(id);
        }
    }
    sizes
}

/// The big line and the line under it.
pub fn headline(drive: Option<(u64, u64)>, root: &str, reclaimable: u64) -> (String, String) {
    let worth = if reclaimable == 0 {
        "Nothing here is safe to clean or marked for review.".to_string()
    } else {
        format!("{} of it is safe to clean or worth a look.", format_size(reclaimable))
    };
    match drive {
        Some((total, free)) => {
            let name = root.trim_end_matches(['\\', '/']);
            (
                format!("{} free on {name}", format_size(free)),
                format!("{} used of {}. {worth}", format_size(total.saturating_sub(free)), format_size(total)),
            )
        }
        None => (root.to_string(), worth),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::Category as C;
    use crate::format::format_size;
    use crate::scan::tree::{NodeKind, ROOT, Tree};

    fn summary() -> Vec<(C, u64)> {
        vec![(C::InstalledApp, 200), (C::System, 100), (C::YourFiles, 50), (C::Downloads, 20), (C::Installers, 10), (C::TempFiles, 20), (C::Other, 10)]
    }

    #[test]
    fn bar_with_drive_info() {
        let segs = bar_segments(&summary(), Some((1000, 300)));
        // Scanned 410 of 700 used: the unseen 290 counts as Other.
        assert_eq!(
            segs,
            vec![(Group::Protected, 100), (Group::Apps, 200), (Group::YourFiles, 50), (Group::Review, 30), (Group::Safe, 20), (Group::Other, 300), (Group::Free, 300)]
        );
    }

    #[test]
    fn bar_without_drive_info_drops_empty() {
        let segs = bar_segments(&[(C::TempFiles, 5), (C::Other, 7)], None);
        assert_eq!(segs, vec![(Group::Safe, 5), (Group::Other, 7)]);
    }

    #[test]
    fn reclaimable_counts_deletable_tiers() {
        assert_eq!(reclaimable(&summary()), 50 + 20 + 10 + 20);
    }

    fn tree() -> (Tree, Vec<C>, [u32; 4]) {
        let mut t = Tree::new("C:\\Users\\Sam");
        let a = t.add(ROOT, "Downloads", NodeKind::Dir, 0, 0);
        let a1 = t.add(a, "x.iso", NodeKind::File, 900, 1);
        let b = t.add(ROOT, "Temp", NodeKind::Dir, 0, 0);
        let b1 = t.add(b, "inner", NodeKind::Dir, 0, 0);
        t.add(b1, "y.tmp", NodeKind::File, 50, 1);
        t.finalize();
        let mut cats = vec![C::YourFiles; t.len()];
        cats[a as usize] = C::Downloads;
        cats[a1 as usize] = C::Downloads;
        for id in [b, b1, b1 + 1] {
            cats[id as usize] = C::TempFiles;
        }
        (t, cats, [a, a1, b, b1])
    }

    #[test]
    fn rows_unfiltered_and_filtered() {
        let (t, cats, [a, _a1, b, _b1]) = tree();
        assert_eq!(rows(&t, &cats, ROOT, None), vec![a, b]);
        // Only the top of each matching area.
        assert_eq!(rows(&t, &cats, ROOT, Some(C::TempFiles)), vec![b]);
        assert_eq!(rows(&t, &cats, ROOT, Some(C::Downloads)), vec![a]);
        assert!(rows(&t, &cats, ROOT, Some(C::ShaderCache)).is_empty());
    }

    #[test]
    fn app_sizes_from_scan() {
        use crate::apps::{AppIndex, InstalledApp};
        let mut t = Tree::new("C:\\Program Files");
        let a = t.add(ROOT, "Foo", NodeKind::Dir, 0, 0);
        t.add(a, "foo.exe", NodeKind::File, 300, 1);
        t.finalize();
        let mut cats = vec![C::System; t.len()];
        cats[a as usize] = C::InstalledApp;
        cats[a as usize + 1] = C::InstalledApp;
        let app = |name: &str, loc: Option<&str>| InstalledApp {
            name: name.into(),
            publisher: String::new(),
            uninstall_cmd: None,
            install_location: loc.map(Into::into),
            estimated_size: 5,
        };
        let idx = AppIndex { apps: vec![app("Foo", Some("c:\\program files\\foo")), app("Bar", None)] };
        assert_eq!(app_sizes(&t, &cats, &idx), vec![Some(300), None]);
    }

    #[test]
    fn summary_skips_removed() {
        let (mut t, cats, [a, ..]) = tree();
        t.remove(a);
        assert_eq!(crate::classify::summarize(&t, &cats), vec![(C::TempFiles, 50)]);
        assert_eq!(rows(&t, &cats, ROOT, Some(C::Downloads)), Vec::<u32>::new());
    }

    #[test]
    fn headline_for_a_drive() {
        let gib = 1024u64.pow(3);
        let total = 476 * gib;
        let free = (38.2 * gib as f64) as u64;
        let (title, sub) = headline(Some((total, free)), "C:\\", 61 * gib);
        assert_eq!(title, "38.2 GB free on C:");
        assert_eq!(sub, format!("{} used of 476 GB. 61.0 GB of it is safe to clean or worth a look.", format_size(total - free)));
    }

    #[test]
    fn headline_for_a_folder() {
        let (title, sub) = headline(None, "C:\\Users\\Sam\\Downloads", 0);
        assert_eq!(title, "C:\\Users\\Sam\\Downloads");
        assert_eq!(sub, "Nothing here is safe to clean or marked for review.");
    }
}
