//! Bounded download history scoped to the signed-in Tauridium profile.

mod store;

use crate::download_reveal::{self, Failure, Outcome};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs::File,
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
    earlier_session: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    items: Vec<Item>,
    keep_between_sessions: bool,
    retention_available: bool,
    storage_problem: bool,
}

struct Entry {
    item: Item,
    path: Option<PathBuf>,
}

#[derive(Default)]
struct History {
    next_id: u64,
    session_epoch: u64,
    entries: VecDeque<Entry>,
    active: bool,
    file: Option<PathBuf>,
    lease: Option<File>,
    keep: bool,
    unreadable: bool,
    write_failed: bool,
    dirty: bool,
    flush_queued: bool,
}

impl History {
    fn record(&mut self, path: Option<&Path>, fallback: &str) {
        let filename = crate::download_notifications::completion_filename(path, fallback);
        let path = path
            .filter(|path| path.is_absolute() && path.file_name().is_some())
            .map(Path::to_path_buf);
        self.push(filename, path, false);
    }

    fn push(&mut self, filename: String, path: Option<PathBuf>, earlier_session: bool) {
        let entry = self.entry(filename, path, earlier_session);
        self.entries.push_front(entry);
        self.entries.truncate(LIMIT);
    }

    fn entry(&mut self, filename: String, path: Option<PathBuf>, earlier_session: bool) -> Entry {
        self.next_id += 1;
        Entry {
            item: Item {
                id: self.next_id,
                filename,
                can_show_in_folder: path.is_some(),
                earlier_session,
            },
            path,
        }
    }

    fn append_earlier(&mut self, entries: Vec<store::SavedDownload>) {
        for entry in entries.into_iter().take(LIMIT - self.entries.len()) {
            let (filename, path) = entry.into_fields();
            let entry = self.entry(filename, path, true);
            self.entries.push_back(entry);
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            items: self
                .entries
                .iter()
                .filter(|_| self.active)
                .map(|entry| entry.item.clone())
                .collect(),
            keep_between_sessions: self.active && self.keep,
            retention_available: self.active && self.file.is_some(),
            storage_problem: self.active && (self.unreadable || self.write_failed),
        }
    }

    fn require_session(&self, epoch: u64) -> Result<(), Failure> {
        if self.active && self.session_epoch == epoch {
            Ok(())
        } else {
            Err(Failure::Stale)
        }
    }

    fn saved_entries(&self) -> Vec<store::SavedDownload> {
        self.entries
            .iter()
            .map(|entry| store::SavedDownload::new(&entry.item.filename, entry.path.as_deref()))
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
pub(crate) struct RecentDownloads {
    history: Mutex<History>,
    // Serialize disk changes and profile transitions. The native download
    // callback takes only the history lock, which never spans filesystem I/O.
    storage: Mutex<()>,
}

impl RecentDownloads {
    fn switch_profile(&self, active: bool, file: Option<PathBuf>) {
        let _storage = self.storage.lock().unwrap();
        {
            let mut history = self.history.lock().unwrap();
            if active && history.active && file.is_some() && history.file == file {
                return;
            }
            history.active = false;
            history.session_epoch = history.session_epoch.wrapping_add(1);
        }
        self.flush_locked();
        let lease = file
            .as_deref()
            .map(|path| match std::fs::symlink_metadata(path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Ok(_) => store::lease(path).map(Some),
                Err(error) => Err(error),
            })
            .transpose()
            .map(Option::flatten);
        let saved = match (&lease, file.as_deref()) {
            (Ok(Some(_)), Some(path)) => store::load(path),
            _ => Ok(None),
        };
        let mut history = self.history.lock().unwrap();
        history.active = active;
        history.file = file;
        history.entries.clear();
        history.keep = !matches!(&saved, Ok(None));
        history.unreadable = saved.is_err();
        history.write_failed = lease.is_err();
        history.lease = lease.ok().flatten().filter(|_| history.keep);
        history.dirty = false;
        if let Ok(Some(entries)) = saved {
            history.append_earlier(entries);
        }
    }

    fn record(&self, epoch: u64, path: Option<&Path>, fallback: &str) -> Result<bool, Failure> {
        let mut history = self.history.lock().unwrap();
        history.require_session(epoch)?;
        history.record(path, fallback);
        if !history.keep || history.unreadable {
            return Ok(false);
        }
        history.dirty = true;
        if history.flush_queued {
            return Ok(false);
        }
        history.flush_queued = true;
        Ok(true)
    }

    fn flush(&self) -> bool {
        let _storage = self.storage.lock().unwrap();
        self.flush_locked()
    }

    // Only called while holding storage. Records arriving during a write set
    // dirty again so the single worker can persist the newest bounded snapshot.
    fn flush_locked(&self) -> bool {
        let previous_failure = self.history.lock().unwrap().write_failed;
        loop {
            let (path, entries) = {
                let mut history = self.history.lock().unwrap();
                let Some(path) = history.file.clone().filter(|_| {
                    history.keep && history.lease.is_some() && history.dirty && !history.unreadable
                }) else {
                    history.flush_queued = false;
                    return history.write_failed != previous_failure;
                };
                history.dirty = false;
                (path, history.saved_entries())
            };
            let failed = store::save(&path, entries).is_err();
            let mut history = self.history.lock().unwrap();
            history.write_failed = failed;
            if failed {
                history.dirty = true;
                history.flush_queued = false;
                return !previous_failure;
            }
        }
    }

    fn set_retention(&self, epoch: u64, keep: bool) -> Result<Snapshot, Failure> {
        let _storage = self.storage.lock().unwrap();
        let (file, mut entries, cutoff) = {
            let history = self.history.lock().unwrap();
            history.require_session(epoch)?;
            let file = history.file.clone().ok_or(Failure::Unavailable)?;
            if history.keep == keep {
                return Ok(history.snapshot());
            }
            (
                file,
                if keep {
                    history.saved_entries()
                } else {
                    Vec::new()
                },
                history.next_id,
            )
        };
        let (lease, earlier) = if keep {
            let lease = store::lease(&file).map_err(|_| Failure::Unavailable)?;
            // Another instance may have enabled retention since this session
            // started. Keep its saved entries behind this session's downloads.
            let earlier = store::load(&file)
                .map_err(|_| Failure::Unavailable)?
                .unwrap_or_default();
            entries.extend(earlier.iter().take(LIMIT - entries.len()).cloned());
            store::save(&file, entries).map_err(|_| Failure::Unavailable)?;
            (Some(lease), earlier)
        } else {
            store::remove(&file).map_err(|_| Failure::Unavailable)?;
            (None, Vec::new())
        };
        {
            let mut history = self.history.lock().unwrap();
            history.keep = keep;
            history.unreadable = false;
            history.write_failed = false;
            history.dirty = keep && history.next_id != cutoff;
            history.lease = lease;
            if keep {
                history.append_earlier(earlier);
            } else {
                history.entries.retain(|entry| !entry.item.earlier_session);
            }
        }
        self.flush_locked();
        Ok(self.history.lock().unwrap().snapshot())
    }

    fn clear(&self, epoch: u64) -> Result<(), Failure> {
        let _storage = self.storage.lock().unwrap();
        let (file, cutoff) = {
            let history = self.history.lock().unwrap();
            history.require_session(epoch)?;
            (
                history.file.clone().filter(|_| history.keep),
                history.next_id,
            )
        };
        if let Some(file) = file {
            store::save(&file, Vec::new()).map_err(|_| Failure::Unavailable)?;
        }
        {
            let mut history = self.history.lock().unwrap();
            history.entries.retain(|entry| entry.item.id > cutoff);
            history.unreadable = false;
            history.write_failed = false;
            history.dirty = history.keep && !history.entries.is_empty();
        }
        self.flush_locked();
        Ok(())
    }
}

fn profile_filename(server: &str, account: &Value) -> Option<String> {
    let id = account.get("id")?;
    let id = id
        .as_str()
        .map(str::to_owned)
        .or_else(|| id.as_number().map(ToString::to_string))?;
    if id.trim().is_empty() || id.len() > 512 || id.contains('\0') {
        return None;
    }
    let digest = Sha256::digest(format!("{server}\0{id}").as_bytes());
    let digest = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Some(format!("recent-downloads-{digest}.json"))
}

pub(crate) fn begin_session(app: &AppHandle, account: Option<(&str, &Value)>) {
    let filename = match account {
        Some((server, account)) => profile_filename(server, account),
        None => Some("recent-downloads-local.json".to_owned()),
    };
    let file = filename.and_then(|name| app.path().app_data_dir().ok().map(|root| root.join(name)));
    app.state::<RecentDownloads>().switch_profile(true, file);
    changed(app);
}

pub(crate) fn end_session(app: &AppHandle) {
    app.state::<RecentDownloads>().switch_profile(false, None);
    changed(app);
}

pub(crate) fn flush_on_exit(app: &AppHandle) {
    app.state::<RecentDownloads>().flush();
}

pub(crate) fn session_epoch(app: &AppHandle) -> u64 {
    app.state::<RecentDownloads>()
        .history
        .lock()
        .unwrap()
        .session_epoch
}

pub(crate) fn record(app: &AppHandle, epoch: u64, path: Option<&Path>, fallback: &str) -> bool {
    let Ok(should_flush) = app.state::<RecentDownloads>().record(epoch, path, fallback) else {
        return false;
    };
    if should_flush {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if app.state::<RecentDownloads>().flush() {
                changed(&app);
            }
        });
    }
    true
}

pub(crate) fn changed(app: &AppHandle) {
    // Notify only the app shell. Its panel fetches a fresh snapshot while open.
    let _ = app.emit_to(EventTarget::webview("main"), "recent-downloads-changed", ());
}

fn require_shell(webview: &Webview) -> Result<(), Failure> {
    if webview.label() == "main" {
        Ok(())
    } else {
        Err(Failure::Unavailable)
    }
}

#[tauri::command]
pub(crate) fn get_recent_downloads(app: AppHandle, webview: Webview) -> Result<Snapshot, Failure> {
    require_shell(&webview)?;
    Ok(app
        .state::<RecentDownloads>()
        .history
        .lock()
        .unwrap()
        .snapshot())
}

#[tauri::command]
pub(crate) async fn set_recent_download_retention(
    app: AppHandle,
    webview: Webview,
    keep_between_sessions: bool,
) -> Result<Snapshot, Failure> {
    require_shell(&webview)?;
    let epoch = session_epoch(&app);
    tauri::async_runtime::spawn_blocking(move || {
        let snapshot = app
            .state::<RecentDownloads>()
            .set_retention(epoch, keep_between_sessions)?;
        changed(&app);
        Ok(snapshot)
    })
    .await
    .map_err(|_| Failure::Unavailable)?
}

#[tauri::command]
pub(crate) async fn clear_recent_downloads(
    app: AppHandle,
    webview: Webview,
) -> Result<(), Failure> {
    require_shell(&webview)?;
    let epoch = session_epoch(&app);
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<RecentDownloads>().clear(epoch)?;
        changed(&app);
        Ok(())
    })
    .await
    .map_err(|_| Failure::Unavailable)?
}

#[tauri::command]
pub(crate) async fn reveal_recent_download(
    app: AppHandle,
    webview: Webview,
    id: u64,
) -> Result<Outcome, Failure> {
    require_shell(&webview)?;
    let epoch = session_epoch(&app);
    tauri::async_runtime::spawn_blocking(move || {
        let path = {
            let state = app.state::<RecentDownloads>();
            let history = state.history.lock().unwrap();
            history.require_session(epoch)?;
            history.destination(id)?
        };
        download_reveal::show(&path)
    })
    .await
    .map_err(|_| Failure::Unavailable)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_bounded_newest_first_and_evicted_ids_cannot_be_revealed() {
        let root = tempfile::tempdir().unwrap();
        let mut history = History {
            active: true,
            ..History::default()
        };
        for index in 0..=LIMIT {
            history.record(Some(&root.path().join(format!("file-{index}.txt"))), "");
        }

        let items = history.snapshot().items;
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
        let mut history = History {
            active: true,
            ..History::default()
        };
        history.record(Some(&path), "");
        history.record(None, "unknown.txt");
        history.record(Some(Path::new("relative.txt")), "");
        let items = history.snapshot().items;
        assert!(!items[0].can_show_in_folder);
        assert!(!items[1].can_show_in_folder);
        assert_eq!(history.destination(items[1].id), Err(Failure::Unavailable));
        assert_eq!(
            serde_json::to_value(&items[2]).unwrap(),
            serde_json::json!({"id": 1, "filename": "report.txt", "canShowInFolder": true, "earlierSession": false})
        );
        assert_eq!(history.destination(items[2].id), Ok(path));
    }

    #[test]
    fn clearing_history_revokes_ids_without_reusing_them() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("report.txt");
        let mut history = History {
            active: true,
            ..History::default()
        };
        history.record(Some(&path), "");
        let previous = history.snapshot().items[0].id;
        history.entries.clear();
        history.record(Some(&path), "");
        assert_ne!(history.snapshot().items[0].id, previous);
        assert_eq!(history.destination(previous), Err(Failure::Stale));
    }

    fn epoch(history: &RecentDownloads) -> u64 {
        history.history.lock().unwrap().session_epoch
    }

    fn snapshot(history: &RecentDownloads) -> Snapshot {
        history.history.lock().unwrap().snapshot()
    }

    #[test]
    fn retention_is_opt_in_and_restores_a_bounded_separate_group_with_folder_actions() {
        let root = tempfile::tempdir().unwrap();
        let store = root.path().join("history.json");
        let done = root.path().join("completed.txt");
        let first = RecentDownloads::default();
        first.switch_profile(true, Some(store.clone()));
        let initial_epoch = epoch(&first);
        assert!(snapshot(&first).retention_available);
        assert!(!snapshot(&first).keep_between_sessions);
        assert_eq!(first.record(initial_epoch, Some(&done), ""), Ok(false));
        first.flush();
        assert!(!store.exists());

        first.set_retention(initial_epoch, true).unwrap();
        assert!(store.is_file());
        drop(first);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&store).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let second = RecentDownloads::default();
        second.switch_profile(true, Some(store.clone()));
        let restored = snapshot(&second);
        assert!(restored.keep_between_sessions);
        assert_eq!(restored.items.len(), 1);
        assert!(restored.items[0].earlier_session);
        assert!(!serde_json::to_string(&restored)
            .unwrap()
            .contains(&root.path().to_string_lossy().to_string()));
        assert_eq!(
            second
                .history
                .lock()
                .unwrap()
                .destination(restored.items[0].id),
            Ok(done)
        );

        let epoch = epoch(&second);
        for index in 0..LIMIT {
            assert_eq!(
                second.record(epoch, None, &format!("file-{index}.txt")),
                Ok(index == 0)
            );
        }
        assert!(snapshot(&second)
            .items
            .iter()
            .all(|item| !item.earlier_session));
        second.flush();
        drop(second);
        let reopened = RecentDownloads::default();
        reopened.switch_profile(true, Some(store));
        let all = snapshot(&reopened).items;
        assert_eq!(all.len(), LIMIT);
        assert!(all.iter().all(|item| item.earlier_session));
        assert_eq!(all[0].filename, format!("file-{}.txt", LIMIT - 1));
    }

    #[test]
    fn turning_retention_off_erases_earlier_items_but_preserves_this_session_and_downloaded_files()
    {
        let root = tempfile::tempdir().unwrap();
        let store = root.path().join("history.json");
        let done = root.path().join("completed.txt");
        std::fs::write(&done, "unchanged").unwrap();
        let history = RecentDownloads::default();
        history.switch_profile(true, Some(store.clone()));
        history.record(epoch(&history), Some(&done), "").unwrap();
        history.set_retention(epoch(&history), true).unwrap();
        history.switch_profile(false, None);
        history.switch_profile(true, Some(store.clone()));
        let earlier = snapshot(&history).items[0].id;
        let epoch = epoch(&history);
        history.record(epoch, None, "current.txt").unwrap();

        let remaining = history.set_retention(epoch, false).unwrap();
        assert_eq!(remaining.items.len(), 1);
        assert_eq!(remaining.items[0].filename, "current.txt");
        assert!(!remaining.items[0].earlier_session);
        assert!(!remaining.keep_between_sessions);
        assert_eq!(
            history.history.lock().unwrap().destination(earlier),
            Err(Failure::Stale)
        );
        assert!(!store.exists());
        assert_eq!(std::fs::read_to_string(done).unwrap(), "unchanged");
    }

    #[test]
    fn profile_switches_reject_stale_writes_and_clear_keeps_the_current_profiles_choice() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a.json");
        let b = root.path().join("b.json");
        let history = RecentDownloads::default();
        history.switch_profile(true, Some(a.clone()));
        let former = epoch(&history);
        history.record(former, None, "private-a.txt").unwrap();
        history.set_retention(former, true).unwrap();
        history.switch_profile(true, Some(a.clone()));
        assert_eq!(epoch(&history), former);
        assert!(!snapshot(&history).items[0].earlier_session);
        history.switch_profile(true, Some(b.clone()));
        assert!(snapshot(&history).items.is_empty());
        assert!(!snapshot(&history).keep_between_sessions);
        assert!(matches!(
            history.set_retention(former, true),
            Err(Failure::Stale)
        ));
        assert_eq!(history.clear(former), Err(Failure::Stale));
        assert_eq!(
            history.record(former, None, "late-a.txt"),
            Err(Failure::Stale)
        );
        assert!(!b.exists());
        history.switch_profile(true, Some(a.clone()));
        assert_eq!(snapshot(&history).items[0].filename, "private-a.txt");
        history.clear(epoch(&history)).unwrap();
        drop(history);
        let reopened = RecentDownloads::default();
        reopened.switch_profile(true, Some(a));
        assert!(snapshot(&reopened).keep_between_sessions);
        assert!(snapshot(&reopened).items.is_empty());
    }

    #[test]
    fn unopened_or_corrupt_history_is_not_silently_overwritten() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("history.json");
        let history = RecentDownloads::default();
        assert_eq!(
            history.record(epoch(&history), None, "signed-out.txt"),
            Err(Failure::Stale)
        );
        let scratch = b"unrecognized format";
        std::fs::write(&path, scratch).unwrap();
        history.switch_profile(true, Some(path.clone()));
        assert!(snapshot(&history).storage_problem);
        assert!(snapshot(&history).keep_between_sessions);
        assert_eq!(
            history.record(epoch(&history), None, "current.txt"),
            Ok(false)
        );
        history.flush();
        assert_eq!(std::fs::read(&path).unwrap(), scratch);
        history.clear(epoch(&history)).unwrap();
        assert!(!snapshot(&history).storage_problem);
        assert!(store::load(&path).unwrap().unwrap().is_empty());
    }

    #[test]
    fn concurrent_instances_cannot_overwrite_another_instances_choice() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("history.json");
        let first = RecentDownloads::default();
        first.switch_profile(true, Some(file.clone()));
        first.record(epoch(&first), None, "first.txt").unwrap();
        first.set_retention(epoch(&first), true).unwrap();

        let second = RecentDownloads::default();
        second.switch_profile(true, Some(file.clone()));
        assert!(snapshot(&second).items.is_empty());
        assert!(matches!(
            second.set_retention(epoch(&second), true),
            Err(Failure::Unavailable)
        ));
        second.record(epoch(&second), None, "second.txt").unwrap();
        first.set_retention(epoch(&first), false).unwrap();
        assert!(!file.exists());

        let result = second.set_retention(epoch(&second), true).unwrap();
        assert_eq!(result.items.len(), 1);
        assert_eq!(result.items[0].filename, "second.txt");
    }

    #[test]
    fn server_history_is_scoped_by_both_server_and_authenticated_account() {
        let alice = serde_json::json!({"id": "alice", "email": "alice@example.test"});
        let bob = serde_json::json!({"id": "bob"});
        let file = profile_filename("https://a.example.test", &alice).unwrap();
        assert_ne!(
            file,
            profile_filename("https://b.example.test", &alice).unwrap()
        );
        assert_ne!(
            file,
            profile_filename("https://a.example.test", &bob).unwrap()
        );
        assert!(!file.contains("alice"));
        assert!(profile_filename("https://a.example.test", &serde_json::json!({})).is_none());
    }

    #[test]
    fn history_commands_are_available_only_to_the_app_shell() {
        for command in [
            "get_recent_downloads",
            "set_recent_download_retention",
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
