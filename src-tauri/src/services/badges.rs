//! Change-driven badge publication and bounded notification polling.

use crate::{
    app_settings::performance::PerformanceMode, notification_security, service_badges,
    show_system_notification, AppState,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, EventTarget, Manager, Webview};

// Coalesce callbacks arriving together without delaying notification delivery.
const BATCH_DELAY: Duration = Duration::from_millis(50);

#[derive(Default)]
pub(super) struct BadgeView {
    document: Mutex<BadgeDocument>,
    has_recipe: bool,
    evaluating: AtomicBool,
}

#[derive(Default)]
struct BadgeDocument {
    generation: u64,
    host: Option<String>,
    acknowledged: Option<BadgeAcknowledgement>,
}

struct BadgeAcknowledgement {
    epoch: u64,
    indirect: bool,
    key: String,
}

impl BadgeDocument {
    fn poll_script(
        &self,
        epoch: u64,
        indirect: bool,
        foreground: bool,
        delivery: bool,
        interval_ms: u128,
    ) -> String {
        let key = self
            .acknowledged
            .as_ref()
            .filter(|ack| ack.epoch == epoch && ack.indirect == indirect)
            .map_or_else(|| "null".to_owned(), |ack| format!("{:?}", ack.key));
        format!("window.__pakePollBadges?.({key},{foreground},{delivery},{interval_ms}) ?? null")
    }
}

impl BadgeView {
    pub(super) fn new(has_recipe: bool) -> Self {
        Self {
            has_recipe,
            ..Self::default()
        }
    }

    pub(super) fn navigate(&self, url: &tauri::Url) {
        let mut document = self.document.lock().unwrap();
        *document = BadgeDocument {
            generation: document.generation.wrapping_add(1),
            host: url.host_str().map(str::to_owned),
            acknowledged: None,
        };
    }

    #[cfg(windows)]
    pub(super) fn is_evaluating(&self) -> bool {
        self.evaluating.load(Ordering::Relaxed)
    }

    fn reserve(self: &Arc<Self>) -> Option<Evaluation> {
        self.evaluating
            .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
            .ok()?;
        Some(Evaluation(Arc::clone(self)))
    }
}

// The runtime owns this until it calls or drops the callback. Even a rejected
// evaluation releases the slot; a stalled renderer never accumulates requests.
struct Evaluation(Arc<BadgeView>);

impl Evaluation {
    fn view(&self) -> &Arc<BadgeView> {
        &self.0
    }
}

impl Drop for Evaluation {
    fn drop(&mut self) {
        self.0.evaluating.store(false, Ordering::Relaxed);
    }
}

#[derive(Serialize)]
struct ShellUpdate {
    reset: bool,
    counts: HashMap<String, i64>,
}

#[derive(Clone)]
struct PollTarget {
    badge: Arc<BadgeView>,
    webview: Webview,
}

#[derive(Default)]
struct BadgeState {
    views: HashMap<String, PollTarget>,
    unread: HashMap<String, i64>,
    pending: HashMap<String, i64>,
    shell_ready: bool,
    shell_reset: bool,
    #[cfg(not(windows))]
    dock_dirty: bool,
    #[cfg(not(windows))]
    dock_total: i64,
    publish_at: Option<Instant>,
    interval: Option<Duration>,
    epoch: u64,
}

impl BadgeState {
    fn set_count(&mut self, id: &str, count: i64) -> bool {
        if self.unread.get(id).copied().unwrap_or(0) == count {
            return false;
        }
        if count == 0 {
            self.unread.remove(id);
        } else {
            self.unread.insert(id.to_owned(), count);
        }
        self.pending.insert(id.to_owned(), count);
        #[cfg(not(windows))]
        {
            self.dock_dirty = true;
        }
        true
    }

    fn shell_pending(&self) -> bool {
        self.shell_ready && (self.shell_reset || !self.pending.is_empty())
    }

    fn shell_update(&mut self) -> ShellUpdate {
        let reset = std::mem::take(&mut self.shell_reset);
        let delta = std::mem::take(&mut self.pending);
        ShellUpdate {
            reset,
            counts: if reset { self.unread.clone() } else { delta },
        }
    }

    fn current(&self, id: &str, view: &Arc<BadgeView>, epoch: u64) -> bool {
        self.epoch == epoch
            && self
                .views
                .get(id)
                .is_some_and(|v| Arc::ptr_eq(&v.badge, view))
    }

    fn set_interval(&mut self, interval: Option<Duration>) -> bool {
        if self.interval == interval {
            return false;
        }
        self.interval = interval;
        self.epoch = self.epoch.wrapping_add(1);
        if interval.is_none() {
            for (id, _) in self.unread.drain() {
                self.pending.insert(id, 0);
            }
            #[cfg(not(windows))]
            {
                self.dock_dirty = true;
            }
        }
        true
    }
}

#[derive(Default)]
pub(crate) struct Badges {
    state: Mutex<BadgeState>,
    wakeup: Condvar,
}

impl Badges {
    fn schedule(&self, state: &mut BadgeState) {
        if state.publish_at.is_none() {
            state.publish_at = Some(Instant::now() + BATCH_DELAY);
            self.wakeup.notify_one();
        }
    }

    pub(super) fn register(&self, id: &str, badge: Arc<BadgeView>, webview: Webview) {
        self.state
            .lock()
            .unwrap()
            .views
            .insert(id.to_owned(), PollTarget { badge, webview });
    }

    pub(super) fn remove(&self, ids: impl IntoIterator<Item = impl AsRef<str>>) {
        let mut state = self.state.lock().unwrap();
        for id in ids {
            let id = id.as_ref();
            state.views.remove(id);
            if state.set_count(id, 0) {
                self.schedule(&mut state);
            }
        }
    }

    pub(crate) fn update_interval(&self, interval: Option<Duration>) {
        let mut state = self.state.lock().unwrap();
        if state.set_interval(interval) {
            if interval.is_none() {
                self.schedule(&mut state);
            }
            self.wakeup.notify_one();
        }
    }

    #[cfg(not(windows))]
    pub(super) fn dock_flags_changed(&self, id: &str) {
        let mut state = self.state.lock().unwrap();
        if state.unread.contains_key(id) {
            state.dock_dirty = true;
            self.schedule(&mut state);
        }
    }

    fn next_work(&self, last_poll: Instant) -> Work {
        let mut state = self.state.lock().unwrap();
        loop {
            let now = Instant::now();
            if state.publish_at.is_some_and(|at| at <= now) {
                state.publish_at = None;
                return Work::Publish;
            }
            let poll_at = state.interval.map(|interval| last_poll + interval);
            if poll_at.is_some_and(|at| at <= now) {
                return Work::Poll(state.epoch);
            }
            state = match state.publish_at.into_iter().chain(poll_at).min() {
                Some(at) => self.wakeup.wait_timeout(state, at - now).unwrap().0,
                None => self.wakeup.wait(state).unwrap(),
            };
        }
    }
}

enum Work {
    Poll(u64),
    Publish,
}

#[tauri::command]
pub(crate) fn request_unread_snapshot(state: tauri::State<'_, AppState>, reset: bool) {
    let mut badges = state.badges.state.lock().unwrap();
    badges.shell_reset |= reset || !badges.shell_ready;
    badges.shell_ready = true;
    if badges.shell_pending() {
        state.badges.schedule(&mut badges);
    }
}

// Run on the UI thread so reveals and poll batches cannot publish out of order.
pub(crate) fn publish_badges(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Some(window) = app.get_window("main") else {
        return;
    };

    #[cfg(not(windows))]
    {
        let mut badges = state.badges.state.lock().unwrap();
        if std::mem::take(&mut badges.dock_dirty) {
            let flags = state.flags.lock().unwrap();
            let total: i64 = badges
                .unread
                .iter()
                .filter_map(|(id, &count)| {
                    let flag = flags.get(id).copied().unwrap_or_default();
                    (flag.badge && !flag.muted).then_some(count)
                })
                .sum();
            drop(flags);
            if badges.dock_total != total {
                badges.dock_total = total;
                drop(badges);
                if let Err(error) = window.set_badge_count((total > 0).then_some(total)) {
                    eprintln!("Unable to update the dock badge: {error}");
                }
            }
        }
    }

    if !state.badges.state.lock().unwrap().shell_pending()
        || !window.is_visible().unwrap_or(false)
        || window.is_minimized().unwrap_or(false)
    {
        return;
    }
    let update = state.badges.state.lock().unwrap().shell_update();
    if let Err(error) = app.emit_to(EventTarget::webview("main"), "unread", &update) {
        state.badges.state.lock().unwrap().shell_reset = true;
        eprintln!("Unable to publish unread counts: {error}");
    }
}

pub(crate) fn start_badge_poller(app: AppHandle) {
    let state = app.state::<AppState>();
    state.badges.update_interval(PerformanceMode::poll_interval(
        &state.settings.lock().unwrap(),
    ));
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let mut last_poll = Instant::now();
        loop {
            let app2 = app.clone();
            let result = match state.badges.next_work(last_poll) {
                Work::Poll(epoch) => {
                    last_poll = Instant::now();
                    app.run_on_main_thread(move || poll_views(&app2, epoch))
                }
                Work::Publish => app.run_on_main_thread(move || publish_badges(&app2)),
            };
            if let Err(error) = result {
                eprintln!("Unable to dispatch badge work: {error}");
                break;
            }
        }
    });
}

pub(crate) fn stop_recipe_observers(app: &AppHandle) {
    let owner = app.clone();
    if let Err(error) = app.run_on_main_thread(move || {
        let state = owner.state::<AppState>();
        let views: Vec<_> = {
            let badges = state.badges.state.lock().unwrap();
            if badges.interval.is_some() {
                return;
            }
            badges
                .views
                .values()
                .filter(|view| view.badge.has_recipe)
                .map(|view| view.webview.clone())
                .collect()
        };
        for webview in views {
            #[cfg(windows)]
            if super::suspension::windows::blocks_background_script(webview.label()) {
                continue;
            }
            if let Err(error) = webview.eval("window.__pakeStopRecipeObservers?.()") {
                eprintln!("Unable to stop a recipe observer: {error}");
            }
        }
    }) {
        eprintln!("Unable to dispatch recipe observer shutdown: {error}");
    }
}

fn poll_views(app: &AppHandle, epoch: u64) {
    let state = app.state::<AppState>();
    let (views, interval) = {
        let badges = state.badges.state.lock().unwrap();
        if badges.epoch != epoch {
            return;
        }
        let Some(interval) = badges.interval else {
            return;
        };
        (badges.views.clone(), interval)
    };
    let exposed = app.get_window("main").is_some_and(|window| {
        window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(true)
    });
    let selected = state.active.lock().unwrap().clone();
    for (
        id,
        PollTarget {
            badge: view,
            webview,
        },
    ) in views
    {
        #[cfg(windows)]
        if super::suspension::windows::skip_badge_poll(webview.label()) {
            continue;
        }
        let Some(evaluation) = view.reserve() else {
            continue;
        };
        let flags = state
            .flags
            .lock()
            .unwrap()
            .get(&id)
            .copied()
            .unwrap_or_default();
        let foreground = exposed && selected.as_deref() == Some(id.as_str());
        let (document, script) = {
            let current = view.document.lock().unwrap();
            (
                current.generation,
                current.poll_script(
                    epoch,
                    flags.indirect_badge,
                    foreground,
                    flags.badge || (flags.notif && !flags.muted),
                    interval.as_millis(),
                ),
            )
        };
        let app = app.clone();
        if let Err(error) = webview.eval_with_callback(script, move |res| {
            apply_poll(&app, &id, evaluation.view(), epoch, document, &res);
            #[cfg(windows)]
            super::suspension::windows::badge_poll_finished(&id, evaluation.view());
        }) {
            eprintln!("Unable to evaluate a service's badge state: {error}");
        }
    }
}

fn apply_poll(
    app: &AppHandle,
    id: &str,
    view: &Arc<BadgeView>,
    epoch: u64,
    document: u64,
    res: &str,
) {
    if res.len() > 64 * 1024 || res == "null" {
        return;
    }
    let Ok(snapshot) = serde_json::from_str::<Value>(res) else {
        return;
    };
    if !snapshot.is_object() {
        return;
    }
    let state = app.state::<AppState>();
    let mut badges = state.badges.state.lock().unwrap();
    if !badges.current(id, view, epoch) {
        return;
    }
    let mut source = view.document.lock().unwrap();
    if source.generation != document {
        return;
    }
    let flags = state
        .flags
        .lock()
        .unwrap()
        .get(id)
        .copied()
        .unwrap_or_default();
    if snapshot.get("u").is_some() {
        let unread = service_badges::unread(&snapshot, flags.indirect_badge);
        if badges.set_count(id, unread) {
            state.badges.schedule(&mut badges);
        }
        source.acknowledged = Some(BadgeAcknowledgement {
            epoch,
            indirect: flags.indirect_badge,
            key: service_badges::snapshot_key(&snapshot),
        });
    }
    let arr = snapshot
        .get("n")
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty());
    let Some(arr) = arr.filter(|_| flags.notif && !flags.muted) else {
        return;
    };
    let source_host = source.host.clone();
    drop(source);
    drop(badges);
    let private = state
        .settings
        .lock()
        .unwrap()
        .get("privateNotifications")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let source_host = source_host.as_deref().unwrap_or("Service");
    let source = format!(
        "Tauridium \u{2022} {}",
        notification_security::text(source_host, 120)
    );
    for notif in arr.iter().take(8) {
        let title = notification_security::text(
            notif.get("title").and_then(Value::as_str).unwrap_or(""),
            160,
        );
        let body = notification_security::text(
            notif.get("body").and_then(Value::as_str).unwrap_or(""),
            1024,
        );
        if title.is_empty() && body.is_empty() {
            continue;
        }
        if !state
            .notification_budget
            .lock()
            .unwrap()
            .allow(id, Instant::now())
        {
            break;
        }
        let _ = if private {
            show_system_notification(app, "New message", None)
        } else {
            let content = if title.is_empty() {
                body
            } else if body.is_empty() {
                title
            } else {
                format!("{title}\n{body}")
            };
            show_system_notification(app, &source, Some(&content))
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_only_changes_and_coalesces_counts_from_multiple_services() {
        let mut state = BadgeState::default();
        assert!(!state.set_count("quiet", 0));
        assert!(state.set_count("mail", 2));
        assert!(!state.set_count("mail", 2));
        assert!(state.set_count("chat", 4));
        assert!(state.set_count("mail", 3));
        assert!(!state.shell_pending());
        state.shell_ready = true;
        assert!(state.shell_pending());
        let update = state.shell_update();
        assert!(!update.reset);
        assert_eq!(
            update.counts,
            HashMap::from([("mail".into(), 3), ("chat".into(), 4)])
        );
        assert!(!state.set_count("mail", 3));
        assert!(!state.set_count("chat", 4));
        assert!(!state.shell_pending());
        assert!(state.set_count("mail", 0));
        assert_eq!(
            state.shell_update().counts,
            HashMap::from([("mail".into(), 0)])
        );
        assert!(state.set_count("chat", 0));
        assert_eq!(
            state.shell_update().counts,
            HashMap::from([("chat".into(), 0)])
        );
        assert!(state.unread.is_empty());
    }

    #[test]
    fn disabling_polling_invalidates_callbacks_and_clears_the_last_published_count() {
        let mut state = BadgeState {
            shell_ready: true,
            ..BadgeState::default()
        };
        assert!(state.set_interval(Some(Duration::from_secs(2))));
        assert!(state.set_count("mail", 5));
        assert_eq!(state.shell_update().counts["mail"], 5);
        let old_epoch = state.epoch;
        assert!(state.set_interval(None));
        assert_ne!(state.epoch, old_epoch);
        assert!(!state.set_interval(None));
        assert!(state.unread.is_empty());
        assert_eq!(
            state.shell_update().counts,
            HashMap::from([("mail".into(), 0)])
        );
        assert!(!state.shell_pending());
    }

    #[test]
    fn remount_snapshot_includes_only_current_nonzero_counts() {
        let mut state = BadgeState {
            shell_ready: true,
            shell_reset: true,
            ..BadgeState::default()
        };
        state.set_count("old", 5);
        state.set_count("old", 0);
        state.set_count("current", 7);
        let update = state.shell_update();
        assert!(update.reset);
        assert_eq!(update.counts, HashMap::from([("current".into(), 7)]));
        assert!(!state.shell_pending());
    }

    #[test]
    fn acknowledgement_is_scoped_to_preference_and_epoch() {
        let view = BadgeView::default();
        let mut document = view.document.lock().unwrap();
        document.acknowledged = Some(BadgeAcknowledgement {
            epoch: 10,
            indirect: false,
            key: "7,3,4,".into(),
        });
        assert!(document
            .poll_script(10, false, true, true, 2000)
            .contains("\"7,3,4,\""));
        assert!(document
            .poll_script(10, true, true, true, 2000)
            .contains("(null,"));
        assert!(document
            .poll_script(11, false, true, true, 2000)
            .contains("(null,"));
        drop(document);
        view.navigate(&"https://fixture.test".parse().unwrap());
        assert!(view.document.lock().unwrap().acknowledged.is_none());
    }

    #[test]
    fn navigation_keeps_one_evaluation_in_flight_and_refreshes_its_source() {
        let view = Arc::new(BadgeView::default());
        view.navigate(&"https://original.test/home".parse().unwrap());
        let old = view.document.lock().unwrap();
        let (old_generation, old_host) = (old.generation, old.host.clone());
        drop(old);
        let evaluation = view.reserve().unwrap();
        assert!(view.reserve().is_none());
        view.navigate(&"https://redirect.test/home".parse().unwrap());
        let new = view.document.lock().unwrap();
        assert_ne!(old_generation, new.generation);
        assert_eq!(old_host.as_deref(), Some("original.test"));
        assert_eq!(new.host.as_deref(), Some("redirect.test"));
        assert!(view.reserve().is_none());
        drop(evaluation);
        assert!(view.reserve().is_some());
    }
}
