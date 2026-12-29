//! The Recycle Bin as a place (B-17, DESIGN 7.7 `bin://Recycle Bin`): its items, with
//! where each was and when it was deleted, and Restore, which puts them back.

use std::io;
use std::sync::atomic::AtomicBool;

use files_core::{Address, ErrorCode, IpcError};
use files_shell::BinEntry;
use files_vfs::{EntryId, Found, ListingEvent, PlaceCaps};
use files_win::{FILE_ATTRIBUTE_DIRECTORY, RawEntry};
use serde::{Deserialize, Serialize};

use crate::commands::listing::{Panes, TabKey};
use crate::commands::ops::Items;

/// How many items go to the listing at a time.
const BATCH: usize = 256;
/// FILETIME ticks (100 ns since 1601) in a millisecond, and from 1601 to 1970.
const TICKS_PER_MS: i64 = 10_000;
const MS_1601_TO_1970: i64 = 11_644_473_600_000;

/// The bin, read through files-shell, which files-vfs may not use.
pub struct BinPlace;

impl files_vfs::Place for BinPlace {
    fn list(&self, _at: &Address, _cancel: &AtomicBool, on_event: &mut dyn FnMut(ListingEvent)) {
        match files_shell::bin_items() {
            Ok(items) => {
                let mut items = items.into_iter().map(found_of).peekable();
                while items.peek().is_some() {
                    on_event(ListingEvent::Found(items.by_ref().take(BATCH).collect()));
                }
                on_event(ListingEvent::Done);
            }
            Err(e) => on_event(ListingEvent::Failed(
                IpcError::new(ErrorCode::Internal, "The Recycle Bin couldn't be read.")
                    .with_detail(e.to_string()),
            )),
        }
    }

    fn caps(&self, _at: &Address) -> PlaceCaps {
        // Restore is how things leave it here; nothing is made or deleted in it.
        PlaceCaps {
            writable: false,
            recycle_bin: false,
            watch: false,
        }
    }
}

/// An item as the listing keeps it: named as it was, found in the folder it was deleted
/// from (the Original location column), its Created date the date it was deleted (so
/// the listing sorts and groups by it as by any date), and its own file in the bin kept
/// beside it for Restore. Hidden and system items show, as Explorer's bin shows them.
fn found_of(item: BinEntry) -> Found {
    let ticks = |ms: i64| (ms + MS_1601_TO_1970) * TICKS_PER_MS;
    Found {
        entry: RawEntry {
            name: item.name.encode_utf16().collect(),
            attributes: if item.is_dir {
                FILE_ATTRIBUTE_DIRECTORY
            } else {
                0
            },
            size: item.size,
            created: ticks(item.deleted_ms),
            modified: ticks(item.modified_ms),
            accessed: 0,
            file_id: 0,
            reparse_tag: 0,
        },
        folder: item.original_location,
        detail: Some(item.id),
    }
}

/// What Restore did: how many items went back, and why each that stayed did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct BinRestored {
    pub restored: u32,
    pub problems: Vec<String>,
}

/// Puts back what is chosen in the bin's tab `key` (or the cursor's item), each where it
/// was; one that can't go back stays in the bin, and says why.
pub fn restore_chosen(
    panes: &Panes,
    key: &TabKey,
    generation: u64,
    cursor: Option<EntryId>,
) -> Result<BinRestored, IpcError> {
    let items = panes.bin_chosen(key, generation, cursor)?;
    if items.is_empty() {
        return Err(IpcError::new(ErrorCode::Invalid, "Nothing was picked."));
    }
    let mut restored = 0;
    let mut problems = Vec::new();
    for (name, id) in items {
        match files_shell::restore_from_bin(&id) {
            Ok(_) => restored += 1,
            Err(e) => problems.push(why_it_stayed(&name, &e)),
        }
    }
    Ok(BinRestored { restored, problems })
}

/// One sentence on why an item stayed in the bin.
fn why_it_stayed(name: &str, e: &io::Error) -> String {
    match e.kind() {
        // Restore's own words: "C:\x\report.txt is there now."
        io::ErrorKind::AlreadyExists => format!("“{name}” stays in the Recycle Bin: {e}"),
        io::ErrorKind::NotFound => format!("“{name}” is no longer in the Recycle Bin."),
        _ => format!(
            "“{name}” stays in the Recycle Bin: {}",
            IpcError::from(io::Error::new(e.kind(), e.to_string())).message
        ),
    }
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct BinRestoreRequest {
    pub items: Items,
}

/// "Restore" in the Recycle Bin: what is chosen goes back where it was.
#[tauri::command(async)]
pub fn bin_restore(
    window: tauri::Window,
    state: tauri::State<'_, crate::AppState>,
    request: BinRestoreRequest,
) -> Result<BinRestored, IpcError> {
    let Items::Chosen {
        tab,
        generation,
        cursor,
    } = request.items
    else {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Restore puts back what is chosen in the Recycle Bin.",
        ));
    };
    restore_chosen(&state.panes, &TabKey::of(&window, tab), generation, cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_item_that_stays_says_why() {
        let there = io::Error::new(io::ErrorKind::AlreadyExists, r"C:\x\a.txt is there now.");
        assert_eq!(
            why_it_stayed("a.txt", &there),
            r"“a.txt” stays in the Recycle Bin: C:\x\a.txt is there now."
        );
        let gone = io::Error::from(io::ErrorKind::NotFound);
        assert_eq!(
            why_it_stayed("a.txt", &gone),
            "“a.txt” is no longer in the Recycle Bin."
        );
        let refused = io::Error::from(io::ErrorKind::PermissionDenied);
        assert_eq!(
            why_it_stayed("a.txt", &refused),
            "“a.txt” stays in the Recycle Bin: Windows refused access."
        );
    }
}
