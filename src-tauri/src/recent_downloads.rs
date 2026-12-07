//! Bounded, session-only downloads. Saved paths never cross the shell IPC boundary.
use crate::download_reveal::{self, Failure, Outcome};
use serde::Serialize;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Emitter, EventTarget, Manager, Webview};

const LIMIT: usize = 30;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Item {
    id: u64,
    filename: String,
    can_show_in_folder: bool,
}

struct Entry {
    item: Item,
    path: Option<PathBuf>,
}

#[derive(Default)]
struct History {
    next_id: u64,
    entries: VecDeque<Entry>,
}

impl History {
    fn record(&mut self, path: Option<&Path>, fallback: &str) {
        self.next_id += 1;
        let filename = crate::download_notifications::completion_filename(path, fallback);
        let path = path
            .filter(|path| path.is_absolute() && path.file_name().is_some())
            .map(Path::to_path_buf);
        self.entries.push_front(Entry {
            item: Item {
                id: self.next_id,
                filename,
                can_show_in_folder: path.is_some(),
            },
            path,
        });
        self.entries.truncate(LIMIT);
    }

    fn items(&self) -> Vec<Item> {
        self.entries
            .iter()
            .map(|entry| entry.item.clone())
            .collect()
    }

    fn destination(&self, id: u64) -> Result<PathBuf, Failure> {
        self.entries
            .iter()
            .find(|entry| entry.item.id == id)
            .ok_or(Failure::Stale)?
            .path
            .clone()
            .ok_or(Failure::Unavailable)
    }
}

#[derive(Default)]
pub(crate) struct RecentDownloads(Mutex<History>);

pub(crate) fn record(app: &AppHandle, path: Option<&Path>, fallback: &str) {
    app.state::<RecentDownloads>()
        .0
        .lock()
        .unwrap()
        .record(path, fallback);
}

pub(crate) fn changed(app: &AppHandle) {
    // Notify only the app shell. Its panel fetches a fresh snapshot while open.
    let _ = app.emit_to(EventTarget::webview("main"), "recent-downloads-changed", ());
}

pub(crate) fn clear(app: &AppHandle) {
    app.state::<RecentDownloads>()
        .0
        .lock()
        .unwrap()
        .entries
        .clear();
    changed(app);
}

fn require_shell(webview: &Webview) -> Result<(), Failure> {
    if webview.label() == "main" {
        Ok(())
    } else {
        Err(Failure::Unavailable)
    }
}

#[tauri::command]
pub(crate) fn get_recent_downloads(app: AppHandle, webview: Webview) -> Result<Vec<Item>, Failure> {
    require_shell(&webview)?;
    Ok(app.state::<RecentDownloads>().0.lock().unwrap().items())
}

#[tauri::command]
pub(crate) fn clear_recent_downloads(app: AppHandle, webview: Webview) -> Result<(), Failure> {
    require_shell(&webview)?;
    clear(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn reveal_recent_download(
    app: AppHandle,
    webview: Webview,
    id: u64,
) -> Result<Outcome, Failure> {
    require_shell(&webview)?;
    let path = app
        .state::<RecentDownloads>()
        .0
        .lock()
        .unwrap()
        .destination(id)?;
    tauri::async_runtime::spawn_blocking(move || download_reveal::show(&path))
        .await
        .map_err(|_| Failure::Unavailable)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_bounded_newest_first_and_evicted_ids_cannot_be_revealed() {
        let root = tempfile::tempdir().unwrap();
        let mut history = History::default();
        for index in 0..=LIMIT {
            history.record(Some(&root.path().join(format!("file-{index}.txt"))), "");
        }

        let items = history.items();
        assert_eq!(items.len(), LIMIT);
        assert_eq!(items[0].filename, format!("file-{LIMIT}.txt"));
        assert_eq!(items.last().unwrap().filename, "file-1.txt");
        assert_eq!(history.destination(1), Err(Failure::Stale));
        assert_eq!(
            history.destination(items[0].id),
            Ok(root.path().join(&items[0].filename))
        );
    }

    #[test]
    fn snapshots_contain_filenames_only_and_unknown_destinations_cannot_be_revealed() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("report.txt");
        let mut history = History::default();
        history.record(Some(&path), "");
        history.record(None, "unknown.txt");
        history.record(Some(Path::new("relative.txt")), "");
        let items = history.items();
        assert!(!items[0].can_show_in_folder);
        assert!(!items[1].can_show_in_folder);
        assert_eq!(history.destination(items[1].id), Err(Failure::Unavailable));
        assert_eq!(
            serde_json::to_value(&items[2]).unwrap(),
            serde_json::json!({"id": 1, "filename": "report.txt", "canShowInFolder": true})
        );
        assert_eq!(history.destination(items[2].id), Ok(path));
    }

    #[test]
    fn clearing_history_revokes_ids_without_reusing_them() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("report.txt");
        let mut history = History::default();
        history.record(Some(&path), "");
        let previous = history.items()[0].id;
        history.entries.clear();
        history.record(Some(&path), "");
        assert_ne!(history.items()[0].id, previous);
        assert_eq!(history.destination(previous), Err(Failure::Stale));
    }

    #[test]
    fn history_commands_are_available_only_to_the_app_shell() {
        for command in [
            "get_recent_downloads",
            "clear_recent_downloads",
            "reveal_recent_download",
        ] {
            assert!(crate::ipc_security::command_allowed("main", command));
            for label in [
                "svc-download",
                "download-toast",
                "service-menu",
                "window-titlebar",
                "",
            ] {
                assert!(!crate::ipc_security::command_allowed(label, command));
            }
        }
    }
}
