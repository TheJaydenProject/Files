//! Recent folders and the palette's last commands (DESIGN 8.3 `[recent]`, `[palette]`).

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use files_core::IpcError;
use files_settings::{
    PaletteState, RecentFolder, RecentState, datetime_from_unix_ms, save_palette, unix_ms_of,
};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::commands::settings::to_ipc_error;

/// Recents kept (DESIGN 8.3).
const RECENT_LIMIT: usize = 200;
/// Palette commands kept (DESIGN 8.3).
const PALETTE_LIMIT: usize = 50;
/// A visit counts half as much after this long.
const HALF_LIFE_DAYS: f64 = 14.0;
const MS_PER_DAY: f64 = 86_400_000.0;

/// How a recent folder ranks: `visits x 0.5^(days since the last / 14)` (Global
/// Constraints), as the window's rankRecents does.
fn score(visits: u32, last_ms: i64, now_ms: i64) -> f64 {
    let days = (now_ms - last_ms).max(0) as f64 / MS_PER_DAY;
    f64::from(visits) * 0.5f64.powf(days / HALF_LIFE_DAYS)
}

/// Counts a visit to `folder` (folders match ignoring case) at `now_ms`; past 200 the
/// lowest-ranked other folder goes.
fn visit(list: &mut Vec<RecentFolder>, folder: &str, now_ms: i64) {
    let last = datetime_from_unix_ms(now_ms);
    match list
        .iter_mut()
        .find(|r| r.folder.eq_ignore_ascii_case(folder))
    {
        Some(known) => {
            known.visits = known.visits.saturating_add(1);
            known.last = last;
        }
        None => list.push(RecentFolder {
            folder: folder.to_owned(),
            visits: 1,
            last,
        }),
    }
    if list.len() <= RECENT_LIMIT {
        return;
    }
    let lowest = list
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.folder.eq_ignore_ascii_case(folder))
        .map(|(i, r)| (i, score(r.visits, unix_ms_of(&r.last).unwrap_or(0), now_ms)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    if let Some(i) = lowest {
        list.remove(i);
    }
}

/// The newest 50 of the palette's commands.
fn palette_kept(mut commands: Vec<String>) -> Vec<String> {
    commands.truncate(PALETTE_LIMIT);
    commands
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecentVisitRequest {
    /// The place a pane went to, as Rust wrote it.
    pub folder: String,
}

/// One recent folder; the window ranks them.
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecentFolderDto {
    pub folder: String,
    pub visits: u32,
    /// Milliseconds since 1970; typed as a number, as Row's dates are.
    #[specta(type = u32)]
    pub last_ms: i64,
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PaletteCommandsRequest {
    /// Newest first.
    pub commands: Vec<String>,
}

/// A pane showed `folder`: one more visit, saved at most twice a second.
#[tauri::command(async)]
pub fn recents_visit(
    state: tauri::State<'_, AppState>,
    request: RecentVisitRequest,
) -> Result<(), IpcError> {
    let folders = {
        let mut recents = lock(&state.recents);
        visit(&mut recents, &request.folder, now_ms());
        recents.clone()
    };
    state.recents_saver.save(RecentState { folders });
    Ok(())
}

#[tauri::command(async)]
pub fn recents_list(state: tauri::State<'_, AppState>) -> Result<Vec<RecentFolderDto>, IpcError> {
    Ok(lock(&state.recents)
        .iter()
        .map(|r| RecentFolderDto {
            folder: r.folder.clone(),
            visits: r.visits,
            last_ms: unix_ms_of(&r.last).unwrap_or(0),
        })
        .collect())
}

/// The palette's last commands, newest first, as state.toml kept them.
#[tauri::command(async)]
pub fn palette_commands_get(state: tauri::State<'_, AppState>) -> Result<Vec<String>, IpcError> {
    Ok(lock(&state.palette).clone())
}

#[tauri::command(async)]
pub fn palette_commands_save(
    state: tauri::State<'_, AppState>,
    request: PaletteCommandsRequest,
) -> Result<(), IpcError> {
    let commands = palette_kept(request.commands);
    lock(&state.palette).clone_from(&commands);
    save_palette(state.settings.dir(), &PaletteState { commands }).map_err(to_ipc_error)
}

#[cfg(test)]
mod tests {
    use files_settings::unix_ms_of;

    use super::*;

    const DAY: i64 = 86_400_000;

    #[test]
    fn a_visit_counts_once_more_and_moves_the_time_on() {
        let mut list = Vec::new();
        visit(&mut list, r"C:\src", 1_000_000);
        visit(&mut list, r"c:\SRC", 2_000_000);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].visits, 2);
        assert_eq!(unix_ms_of(&list[0].last), Some(2_000_000));
    }

    #[test]
    fn the_list_keeps_200_dropping_the_lowest_ranked() {
        let mut list = Vec::new();
        for i in 0..200 {
            visit(&mut list, &format!(r"C:\f{i}"), 100 * DAY + i);
        }
        visit(&mut list, r"C:\f0", 100 * DAY);
        visit(&mut list, r"C:\new", 100 * DAY);
        assert_eq!(list.len(), 200);
        assert!(
            list.iter().any(|r| r.folder == r"C:\new"),
            "never the one just visited"
        );
        assert!(
            list.iter().any(|r| r.folder == r"C:\f0"),
            "two visits rank higher"
        );
    }

    #[test]
    fn visits_fade_by_half_every_two_weeks() {
        // The plan's case: 10 visits 28 days ago score 2.5, below 3 visits today.
        assert!((score(10, 0, 28 * DAY) - 2.5).abs() < 1e-9);
        assert!(score(10, 0, 28 * DAY) < score(3, 28 * DAY, 28 * DAY));
    }

    #[test]
    fn the_palette_keeps_its_last_50() {
        let many: Vec<String> = (0..60).map(|i| format!("cmd.{i}")).collect();
        assert_eq!(palette_kept(many).len(), 50);
    }
}
