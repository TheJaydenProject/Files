//! Property tests for batch rename (the Slice 6 gate, DESIGN §15): whatever the names and
//! rules, a plan never sends two items to one name or onto a name that stays; on disk, a
//! batch, finished, stopped at any step or undone, keeps every file under its old name or
//! its new one, and leaves no temporary name.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use files_core::{ErrorCode, IpcError, name_problem};
use proptest::prelude::*;

use crate::batch_rename::{
    RenameItem, RenameOutcome, Rule, plan_renames, rename_all, undo_renames,
};

/// Stems that meet and part under the rules below: separators, case, digits, a device name.
const STEMS: &[&str] = &[
    "a", "b", "A", "a_b", "b_a", "a - b", "x-y", "1", "2", "10", "a b c", "con",
];
const EXTENSIONS: &[&str] = &["txt", "TXT", "md", ""];

fn rule(find: Option<&str>, pattern: &str) -> Rule {
    Rule {
        find: find.map(str::to_owned),
        pattern: pattern.to_owned(),
    }
}

/// Rule lists that send many names to one, swap parts, number and letter.
fn rule_sets() -> [Vec<Rule>; 6] {
    [
        vec![Rule::default()],
        vec![rule(None, "{n}.{ext}")],
        vec![rule(None, "{a}.{ext}")],
        vec![rule(Some(r"^(.+?)[ _-]+(.+)$"), "{2} - {1}.{ext}")],
        vec![rule(None, "b.{ext}")],
        vec![Rule::default(), rule(None, "{name}.{ext}")],
    ]
}

/// Items in two folders, each name once per folder as Windows allows (case ignored).
fn items_of(picks: &[(usize, usize, usize)]) -> Vec<RenameItem> {
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for &(stem, extension, folder) in picks {
        let name = match EXTENSIONS[extension] {
            "" => STEMS[stem].to_owned(),
            extension => format!("{}.{extension}", STEMS[stem]),
        };
        let folder = format!(r"C:\f{folder}");
        if seen.insert((folder.clone(), name.to_lowercase())) {
            items.push(RenameItem {
                folder,
                name,
                is_dir: false,
                modified_ms: 0,
            });
        }
    }
    items
}

fn file_name(i: usize) -> String {
    format!("f{i}.txt")
}

/// Each file's content keyed by its name, and any temporary name left behind.
fn folder_state(dir: &Path) -> (HashMap<String, String>, Vec<String>) {
    let mut files = HashMap::new();
    let mut temporary = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        if name.starts_with("~files-rename-") {
            temporary.push(name);
        } else {
            let content = fs::read_to_string(dir.join(&name)).unwrap();
            files.insert(name, content);
        }
    }
    (files, temporary)
}

proptest! {
    #[test]
    fn a_plan_never_sends_two_items_to_one_name(
        picks in proptest::collection::vec((0..STEMS.len(), 0..EXTENSIONS.len(), 0..2usize), 0..14),
        which in 0..6usize,
    ) {
        let items = items_of(&picks);
        let plan = plan_renames(&items, &rule_sets()[which], &|_| 0).unwrap();
        prop_assert_eq!(plan.outcomes.len(), items.len());
        let key = |folder: &str, name: &str| (folder.to_lowercase(), name.to_lowercase());
        let staying: HashSet<(String, String)> = items
            .iter()
            .zip(&plan.outcomes)
            .filter(|(_, o)| !matches!(o, RenameOutcome::Renamed { .. }))
            .map(|(item, _)| key(&item.folder, &item.name))
            .collect();
        let mut claimed = HashSet::new();
        for (item, outcome) in items.iter().zip(&plan.outcomes) {
            if let RenameOutcome::Renamed { name } = outcome {
                prop_assert!(name_problem(name).is_none(), "{} isn't a name Windows takes", name);
                let wanted = key(&item.folder, name);
                prop_assert!(!staying.contains(&wanted), "{} is taken by an item that stays", name);
                prop_assert!(claimed.insert(wanted), "two items would be named {}", name);
            }
        }
        let count = |is: fn(&RenameOutcome) -> bool| plan.outcomes.iter().filter(|o| is(o)).count();
        prop_assert_eq!(plan.unchanged as usize, count(|o| matches!(o, RenameOutcome::Unchanged)));
        prop_assert_eq!(plan.skipped as usize, count(|o| matches!(o, RenameOutcome::Skipped { .. })));
    }
}

proptest! {
    // Each case writes files, so fewer of them.
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn a_batch_on_disk_keeps_every_file_stopped_or_undone(
        (count, targets, stop_at) in (1..7usize).prop_flat_map(|n| (
            Just(n),
            // Each item's new name from f0..f(n+2): some names of other items, some new.
            Just((0..n + 3).collect::<Vec<usize>>()).prop_shuffle(),
            // The checkpoint to stop at; 2n and past never stop.
            0..2 * n + 2,
        )),
    ) {
        let d = tempfile::tempdir().unwrap();
        for i in 0..count {
            fs::write(d.path().join(file_name(i)), format!("content {i}")).unwrap();
        }
        let renames: Vec<(PathBuf, String)> = (0..count)
            .map(|i| (d.path().join(file_name(i)), file_name(targets[i])))
            .collect();
        let mut seen = 0;
        let outcome = rename_all(&renames, &mut |_, _, _| {
            seen += 1;
            if seen == stop_at + 1 {
                Err(IpcError::new(ErrorCode::Cancelled, "Cancelled."))
            } else {
                Ok(())
            }
        });
        let stopped = outcome.ended.is_err();
        let (files, temporary) = folder_state(d.path());
        prop_assert!(temporary.is_empty(), "temporary names left: {:?}", temporary);
        prop_assert_eq!(files.len(), count);
        let renamed: HashSet<PathBuf> = outcome.done.iter().map(|m| m.from.clone()).collect();
        for (i, &target) in targets.iter().enumerate().take(count) {
            // Every file is under its new name if it was renamed, else its old one.
            let at = if renamed.contains(&d.path().join(file_name(i))) {
                file_name(target)
            } else {
                file_name(i)
            };
            prop_assert_eq!(files.get(&at), Some(&format!("content {i}")), "file {} is not at {}", i, at);
        }
        if !stopped {
            // Every new name is free once all the items move: none is skipped.
            prop_assert_eq!(outcome.done.len(), count);
        }
        // Undoing what was done puts every file back under its old name.
        undo_renames(&outcome.done).unwrap();
        let (files, temporary) = folder_state(d.path());
        prop_assert!(temporary.is_empty());
        for i in 0..count {
            prop_assert_eq!(files.get(&file_name(i)), Some(&format!("content {i}")));
        }
    }

    #[test]
    fn a_batch_with_a_folder_and_whats_inside_strands_nothing(
        (count, order, stop_at) in (1..5usize).prop_flat_map(|n| (
            Just(n),
            // The folder (0), its files (1..=n) and a file beside it (n + 1), in any order.
            Just((0..n + 2).collect::<Vec<usize>>()).prop_shuffle(),
            // The checkpoint to stop at; past the last never stops.
            0..2 * (n + 2) + 2,
        )),
    ) {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().join("d0");
        fs::create_dir(&folder).unwrap();
        for i in 1..=count {
            fs::write(folder.join(file_name(i)), format!("content {i}")).unwrap();
        }
        let beside = d.path().join("t.txt");
        fs::write(&beside, "beside").unwrap();
        let renames: Vec<(PathBuf, String)> = order
            .iter()
            .map(|&at| match at {
                0 => (folder.clone(), "d1".to_owned()),
                at if at <= count => (folder.join(file_name(at)), format!("x{at}.txt")),
                _ => (beside.clone(), "u.txt".to_owned()),
            })
            .collect();
        let mut seen = 0;
        let outcome = rename_all(&renames, &mut |_, _, _| {
            seen += 1;
            if seen == stop_at + 1 {
                Err(IpcError::new(ErrorCode::Cancelled, "Cancelled."))
            } else {
                Ok(())
            }
        });
        // Every file once, none under a temporary name, the folder's files where they
        // were inside it, whatever it is called now.
        let tree = tree_state(d.path());
        prop_assert!(
            tree.keys().all(|name| !name.contains("~files-rename-")),
            "temporary names left: {:?}", tree.keys().collect::<Vec<_>>()
        );
        prop_assert_eq!(tree.len(), count + 1);
        let now = if folder.exists() { "d0" } else { "d1" };
        for i in 1..=count {
            prop_assert_eq!(
                tree.get(&format!(r"{now}\{}", file_name(i))),
                Some(&format!("content {i}"))
            );
        }
        prop_assert!(outcome.stranded.is_empty());
        // Undoing what was done puts the tree back as it was.
        undo_renames(&outcome.done).unwrap();
        let tree = tree_state(d.path());
        prop_assert_eq!(tree.get("t.txt"), Some(&"beside".to_owned()));
        for i in 1..=count {
            prop_assert_eq!(tree.get(&format!(r"d0\{}", file_name(i))), Some(&format!("content {i}")));
        }
    }
}

/// Every file under `dir`, keyed by its path below it ("d0\f1.txt"), with its content.
fn tree_state(dir: &Path) -> HashMap<String, String> {
    let mut files = HashMap::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let below = path
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                files.insert(below, fs::read_to_string(&path).unwrap());
            }
        }
    }
    files
}
