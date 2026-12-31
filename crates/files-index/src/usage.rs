//! The disk-usage view's data (DESIGN FR-8): a folder's tree as one walk read it, each
//! folder's bytes the sum of what it holds, and what the status line says of the caps.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use crate::sizes::{Caps, Seen, SizeResult, StopReason, Visitor, walk};

/// One entry of the tree; ids are indices into `UsageTree::nodes`, the root's 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageNode {
    pub name: String,
    pub bytes: u64,
    pub is_dir: bool,
    /// For a folder, the newest of what it holds.
    pub modified_ms: i64,
    pub parent: Option<u32>,
    pub children: Vec<u32>,
}

/// A folder's tree, and what the walk counted.
#[derive(Debug, Clone, Default)]
pub struct UsageTree {
    pub nodes: Vec<UsageNode>,
    pub result: SizeResult,
}

impl UsageTree {
    /// The child of `folder` named `name`, ignoring case.
    pub fn child(&self, folder: u32, name: &str) -> Option<u32> {
        let wanted = name.to_lowercase();
        self.nodes
            .get(folder as usize)?
            .children
            .iter()
            .copied()
            .find(|&c| self.nodes[c as usize].name.to_lowercase() == wanted)
    }
}

/// Builds the tree as the walk reads.
struct Builder(Vec<UsageNode>);

impl Builder {
    fn add(&mut self, folder: usize, name: &OsStr, seen: Seen, is_dir: bool) -> usize {
        let id = self.0.len();
        self.0.push(UsageNode {
            name: name.to_string_lossy().into_owned(),
            bytes: if is_dir { 0 } else { seen.bytes },
            is_dir,
            // A folder's is the newest of what it holds, summed up afterwards.
            modified_ms: if is_dir { 0 } else { seen.modified_ms },
            parent: u32::try_from(folder).ok(),
            children: Vec::new(),
        });
        if let Ok(child) = u32::try_from(id) {
            self.0[folder].children.push(child);
        }
        id
    }
}

impl Visitor for Builder {
    fn file(&mut self, folder: usize, name: &OsStr, seen: Seen) {
        self.add(folder, name, seen, false);
    }

    fn folder(&mut self, folder: usize, name: &OsStr, seen: Seen) -> usize {
        self.add(folder, name, seen, true)
    }
}

/// `root`'s tree within `caps`.
pub fn walk_tree(root: &Path, caps: Caps, cancel: &AtomicBool) -> UsageTree {
    let name = root.file_name().map_or_else(
        || root.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let mut builder = Builder(vec![UsageNode {
        name,
        bytes: 0,
        is_dir: true,
        modified_ms: 0,
        parent: None,
        children: Vec::new(),
    }]);
    let result = walk(root, caps, cancel, &mut builder);
    let mut nodes = builder.0;
    // Children always come after their folder: summing from the end reaches every
    // folder after all it holds.
    for id in (1..nodes.len()).rev() {
        let (bytes, modified) = (nodes[id].bytes, nodes[id].modified_ms);
        if let Some(parent) = nodes[id].parent {
            let folder = &mut nodes[parent as usize];
            folder.bytes += bytes;
            folder.modified_ms = folder.modified_ms.max(modified);
        }
    }
    UsageTree { nodes, result }
}

/// What the status line says when a walk didn't count everything (Part II's wording).
pub fn size_note(result: &SizeResult, caps: Caps) -> Option<String> {
    let stopped = result.stopped.map(|reason| match reason {
        StopReason::TooDeep => {
            "Some folders too deep to count. Deeper folders not read.".to_owned()
        }
        StopReason::TooMany => format!(
            "Stopped at {} entries. Shows what was counted.",
            thousands(caps.entries)
        ),
        StopReason::Stopped => "Counting stopped. Shows what was counted.".to_owned(),
    });
    let unreadable = (result.unreadable > 0).then(|| {
        let folders = if result.unreadable == 1 {
            "1 folder".to_owned()
        } else {
            format!("{} folders", result.unreadable)
        };
        match &result.first_error {
            Some(error) => format!("Couldn't read {folders}: {error}"),
            None => format!("Couldn't read {folders}."),
        }
    });
    let cloud_files = match result.cloud_files {
        0 => None,
        1 => Some("1 file is only in the cloud: counted at its full size, not downloaded.".into()),
        n => Some(format!(
            "{} files are only in the cloud: counted at their full size, not downloaded.",
            thousands(n)
        )),
    };
    let cloud_folders = match result.cloud_folders {
        0 => None,
        1 => Some("1 folder is only in the cloud, so what it holds wasn't counted.".into()),
        n => Some(format!(
            "{n} folders are only in the cloud, so what they hold wasn't counted."
        )),
    };
    let said: Vec<String> = [stopped, unreadable, cloud_files, cloud_folders]
        .into_iter()
        .flatten()
        .collect();
    (!said.is_empty()).then(|| said.join(" "))
}

/// 100000 as "100,000".
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folders_bytes_are_what_it_holds() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("pics").join("old")).unwrap();
        std::fs::write(dir.path().join("a.txt"), vec![0; 10]).unwrap();
        std::fs::write(dir.path().join("pics").join("b.jpg"), vec![0; 100]).unwrap();
        std::fs::write(
            dir.path().join("pics").join("old").join("c.jpg"),
            vec![0; 1000],
        )
        .unwrap();
        let tree = walk_tree(dir.path(), Caps::default(), &AtomicBool::new(false));
        let root = &tree.nodes[0];
        assert_eq!(root.bytes, 1110);
        let pics = tree.child(0, "PICS").expect("pics");
        assert_eq!(tree.nodes[pics as usize].bytes, 1100);
        let old = tree.child(pics, "old").expect("old");
        assert_eq!(tree.nodes[old as usize].bytes, 1000);
        assert_eq!(tree.nodes[old as usize].parent, Some(pics));
        assert!(
            tree.child(0, "a.txt")
                .is_some_and(|a| !tree.nodes[a as usize].is_dir)
        );
        assert_eq!(tree.result.files, 3);
    }

    #[test]
    fn caps_are_told_in_part_twos_words() {
        let caps = Caps::default();
        let deep = SizeResult {
            stopped: Some(StopReason::TooDeep),
            ..SizeResult::default()
        };
        assert_eq!(
            size_note(&deep, caps).as_deref(),
            Some("Some folders too deep to count. Deeper folders not read.")
        );
        let many = SizeResult {
            stopped: Some(StopReason::TooMany),
            ..SizeResult::default()
        };
        assert_eq!(
            size_note(&many, caps).as_deref(),
            Some("Stopped at 100,000 entries. Shows what was counted.")
        );
        let unreadable = SizeResult {
            unreadable: 2,
            first_error: Some(r"C:\x: Access is denied.".into()),
            ..SizeResult::default()
        };
        assert_eq!(
            size_note(&unreadable, caps).as_deref(),
            Some(r"Couldn't read 2 folders: C:\x: Access is denied.")
        );
        assert_eq!(size_note(&SizeResult::default(), caps), None);
    }

    #[test]
    fn what_is_only_in_the_cloud_is_told() {
        let caps = Caps::default();
        let one = SizeResult {
            cloud_files: 1,
            cloud_bytes: 50,
            ..SizeResult::default()
        };
        assert_eq!(
            size_note(&one, caps).as_deref(),
            Some("1 file is only in the cloud: counted at its full size, not downloaded.")
        );
        let many = SizeResult {
            cloud_files: 12,
            cloud_folders: 2,
            stopped: Some(StopReason::Stopped),
            ..SizeResult::default()
        };
        assert_eq!(
            size_note(&many, caps).as_deref(),
            Some(
                "Counting stopped. Shows what was counted. 12 files are only in the cloud: \
                 counted at their full size, not downloaded. 2 folders are only in the \
                 cloud, so what they hold wasn't counted."
            )
        );
    }
}
