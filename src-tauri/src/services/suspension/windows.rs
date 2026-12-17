//! UI-thread ownership of the opted-in WebView2 controllers and deadlines.

use super::super::badges::BadgeView;
use super::Preference;
use crate::{app_settings::performance::PerformanceMode, AppState};
use diagnostics::Reason;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    rc::Rc,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, EventTarget, Manager, Url, Webview};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler,
    DownloadStartingEventHandler, ExecuteScriptCompletedHandler, FrameCreatedEventHandler,
    GetNonDefaultPermissionSettingsCompletedHandler, IsDocumentPlayingAudioChangedEventHandler,
    Microsoft::Web::WebView2::Win32::*, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, ProcessFailedEventHandler, ScreenCaptureStartingEventHandler,
    TrySuspendCompletedHandler,
};
use windows::{
    core::{w, Interface, BOOL, PWSTR},
    Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{KillTimer, SetTimer},
    },
};

pub(super) mod diagnostics;

// A sticky flag for user input, including composed events from closed shadow
// trees. Keep DOM values and interaction details in the renderer.
pub(in crate::services) const DOCUMENT_GUARD: &str = r#"
(() => {
  let edited = false;
  let interacted = false;
  for (const event of ['beforeinput', 'input', 'paste', 'drop']) {
    window.addEventListener(event, e => { if (e.isTrusted) edited = true; }, true);
  }
  for (const event of ['keydown', 'pointerdown']) {
    window.addEventListener(event, e => { if (e.isTrusted) interacted = true; }, true);
  }
  Object.defineProperty(window, '__tauridiumDocumentActivity', {
    value: () => edited ? 2 : interacted ? 1 : 0,
  });
})();
"#;

const START_TIMEOUT: Duration = Duration::from_secs(1);
const SUSPEND_TIMEOUT: Duration = Duration::from_secs(5);
const MIN_RESIDENCY: Duration = Duration::from_secs(300);
const REBALANCE_DELAY: Duration = Duration::from_millis(20);
static LIVE_MONITORS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static DRIVER: RefCell<Driver> = RefCell::new(Driver::default());
}

#[derive(Default)]
struct Driver {
    views: HashMap<String, Rc<Monitor>>,
    deadlines: BTreeSet<(Instant, String)>,
    timer: Option<(usize, Instant)>,
    rebalance_at: Option<Instant>,
}

struct Monitor {
    label: String,
    policy: Box<dyn Fn() -> Option<Plan>>,
    app: Option<AppHandle>,
    controller: ICoreWebView2Controller,
    core: ICoreWebView2,
    sleep: ICoreWebView2_3,
    audio: ICoreWebView2_8,
    origin: String,
    entry_url: Url,
    badge: Arc<BadgeView>,
    activity: RefCell<Activity>,
    initial_navigation: RefCell<Option<Url>>,
    observations_starting: Cell<u8>,
    subscriptions: RefCell<Vec<(ICoreWebView2DevToolsProtocolEventReceiver, i64)>>,
    deadline: Cell<Option<Instant>>,
    plan: Cell<Option<Plan>>,
    proof: Cell<DocumentProof>,
    status: Cell<&'static str>,
    blocked_by: Cell<Option<Reason>>,
    background_decision: Cell<Option<Reason>>,
    last_background: Cell<Option<Reason>>,
    hidden: Cell<bool>,
    phase: Cell<Phase>,
    retired: Cell<bool>,
    waiting_for_badge: Cell<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Running,
    Attempt { cancelled: bool },
    Suspended,
}

#[derive(Clone, Copy)]
struct Plan {
    suspend_after: Duration,
    unload_after: Option<Duration>,
    budget: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DocumentProof {
    Unchecked,
    Pending,
    SuspendOnly,
    Reopen,
    Rejected,
}

struct Activity {
    observed: bool,
    uncertain: bool,
    loading: Option<u64>,
    document: u64,
    scriptless: bool,
    entry_get: bool,
    document_ready: bool,
    started: bool,
    requests: HashSet<String>,
    last_active: Instant,
}

impl Activity {
    fn new() -> Self {
        Self {
            observed: false,
            uncertain: false,
            loading: None,
            document: 0,
            scriptless: false,
            entry_get: false,
            document_ready: false,
            started: false,
            requests: HashSet::new(),
            last_active: Instant::now(),
        }
    }

    fn can_sleep(&self) -> bool {
        self.observed
            && !self.uncertain
            && self.document_ready
            && self.loading.is_none()
            && self.requests.is_empty()
    }
}

fn controller_hidden(controller: &ICoreWebView2Controller) -> windows::core::Result<bool> {
    let mut visible = BOOL::default();
    unsafe { controller.IsVisible(&mut visible) }?;
    Ok(!visible.as_bool())
}

fn is_suspended(view: &ICoreWebView2_3) -> windows::core::Result<bool> {
    let mut suspended = BOOL::default();
    unsafe { view.IsSuspended(&mut suspended) }?;
    Ok(suspended.as_bool())
}

fn eligible_preference(state: &AppState, id: &str) -> Result<(Preference, Plan), Reason> {
    let settings = state.settings.lock().unwrap();
    if !PerformanceMode::adaptive_webview_lifecycle(&settings) {
        return Err(Reason::AdaptiveLifecycleOff);
    }
    if super::super::storage::sandbox_for_service(&settings, id).is_some() {
        return Err(Reason::SharedSession);
    }
    let flags = state
        .flags
        .lock()
        .unwrap()
        .get(id)
        .copied()
        .unwrap_or_default();
    if let Some(reason) = diagnostics::background_requirement(flags) {
        return Err(reason);
    }
    let preference = Preference::for_service(&settings, id).ok_or(Reason::PausingOff)?;
    let unload_after = settings
        .get("hibernationTimer")
        .and_then(serde_json::Value::as_u64)
        .filter(|seconds| *seconds > 0 && flags.hibernation)
        .map(|seconds| Duration::from_secs(seconds).max(MIN_RESIDENCY));
    let plan = Plan {
        suspend_after: Duration::from_secs(u64::from(preference.idle_seconds)),
        unload_after,
        budget: settings
            .get("webviewResidencyBudget")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
            .min(128) as usize,
    };
    Ok((preference, plan))
}

pub(in crate::services) fn hide_inactive(state: &AppState, id: &str) -> bool {
    state.badges.lifecycle_managed(id) && eligible_preference(state, id).is_ok()
}

pub(in crate::services) fn preference_for(
    state: &AppState,
    id: &str,
    recipe: &str,
    url: &Url,
) -> Option<Preference> {
    let (preference, _) = eligible_preference(state, id).ok()?;
    (preference.recipe_id == recipe && preference.origin == url.origin().ascii_serialization())
        .then_some(preference)
}

pub(in crate::services) fn install(
    view: &Webview,
    id: &str,
    preference: Preference,
    url: Url,
    badge: Arc<BadgeView>,
    creation: super::super::creation::Creation,
) -> tauri::Result<()> {
    let id = id.to_owned();
    let view = view.clone();
    let native = view.clone();
    view.with_webview(move |platform| {
        if !creation.is_current() {
            return;
        }
        let app = native.app_handle().clone();
        let origin = preference.origin.clone();
        let policy = move || current_plan(&app.state::<AppState>(), &id, &preference);
        if attach(
            platform.controller(),
            native.label().to_owned(),
            origin,
            url.clone(),
            Arc::clone(&badge),
            Box::new(policy),
            Some(native.app_handle().clone()),
        )
        .is_err()
        {
            badge.set_lifecycle_managed(false);
            if let Err(error) = native.navigate(url) {
                eprintln!("Unable to start service navigation: {error}");
            }
        }
    })
}

fn attach(
    controller: ICoreWebView2Controller,
    label: String,
    origin: String,
    url: Url,
    badge: Arc<BadgeView>,
    policy: Box<dyn Fn() -> Option<Plan>>,
    app: Option<AppHandle>,
) -> windows::core::Result<Rc<Monitor>> {
    let core = unsafe { controller.CoreWebView2() }?;
    let monitor = Rc::new(Monitor {
        label,
        origin,
        entry_url: url.clone(),
        policy,
        app,
        sleep: core.cast()?,
        audio: core.cast()?,
        controller,
        core,
        badge,
        activity: RefCell::new(Activity::new()),
        initial_navigation: RefCell::new(Some(url)),
        observations_starting: Cell::new(5),
        subscriptions: RefCell::new(Vec::new()),
        deadline: Cell::new(None),
        plan: Cell::new(None),
        proof: Cell::new(DocumentProof::Unchecked),
        status: Cell::new("waiting"),
        blocked_by: Cell::new(None),
        background_decision: Cell::new(None),
        last_background: Cell::new(None),
        hidden: Cell::new(false),
        phase: Cell::new(Phase::Running),
        retired: Cell::new(false),
        waiting_for_badge: Cell::new(false),
    });
    remove(&monitor.label);
    DRIVER.with_borrow_mut(|driver| {
        driver
            .views
            .insert(monitor.label.clone(), Rc::clone(&monitor))
    });
    LIVE_MONITORS.fetch_add(1, Ordering::Relaxed);
    monitor.update_policy();
    monitor.schedule(Instant::now() + START_TIMEOUT);
    let deadline_set = DRIVER.with_borrow(|driver| driver.timer.is_some());
    if !deadline_set || monitor.observe().is_err() {
        monitor.start_navigation(false);
    }
    Ok(monitor)
}

fn current_plan(state: &AppState, id: &str, scope: &Preference) -> Option<Plan> {
    let (current, plan) = eligible_preference(state, id).ok()?;
    (current.origin == scope.origin && current.recipe_id == scope.recipe_id).then_some(plan)
}

pub(in crate::services) fn emit_status(app: &AppHandle, id: &str, status: &str) {
    let _ = app.emit_to(
        EventTarget::webview("main"),
        "service-lifecycle",
        serde_json::json!({ "id": id, "status": status }),
    );
}

pub(crate) fn refresh(app: &AppHandle) {
    if LIVE_MONITORS.load(Ordering::Relaxed) == 0 {
        return;
    }
    // Host visibility and child presentation can be updated by the native
    // window procedure after Tauri has delivered its event.
    let _ = app.run_on_main_thread(|| {
        let views = DRIVER.with_borrow(|driver| driver.views.values().cloned().collect::<Vec<_>>());
        let when = Instant::now() + REBALANCE_DELAY;
        residency_changed();
        for view in views {
            if view.initial_navigation.borrow().is_none()
                && !matches!(view.phase.get(), Phase::Attempt { .. })
            {
                view.schedule(when);
            }
        }
    });
}

pub(in crate::services) fn activate(view: &Webview) {
    if LIVE_MONITORS.load(Ordering::Relaxed) == 0 {
        return;
    }
    let label = view.label().to_owned();
    let _ = view.app_handle().run_on_main_thread(move || {
        let view = DRIVER.with_borrow(|driver| driver.views.get(&label).cloned());
        if let Some(view) = view {
            view.finish_background_period();
            view.wake();
            view.activity.borrow_mut().last_active = Instant::now();
        }
    });
}

pub(in crate::services) fn detach(app: &AppHandle, label: String) {
    if LIVE_MONITORS.load(Ordering::Relaxed) > 0 {
        let _ = app.run_on_main_thread(move || remove(&label));
    }
}

fn remove(label: &str) {
    let removed = DRIVER.with_borrow_mut(|driver| {
        let view = driver.views.remove(label)?;
        view.retired.set(true);
        LIVE_MONITORS.fetch_sub(1, Ordering::Relaxed);
        if let Some(at) = view.deadline.take() {
            driver.deadlines.remove(&(at, label.to_owned()));
        }
        driver.arm();
        Some(view)
    });
    // Release the COM interfaces outside the driver borrow.
    if removed.is_some() {
        drop(removed);
        residency_changed();
    }
}

pub(in crate::services) fn blocks_background_script(label: &str) -> bool {
    if LIVE_MONITORS.load(Ordering::Relaxed) == 0 {
        return false;
    }
    DRIVER.with_borrow(|driver| {
        driver
            .views
            .get(label)
            .is_some_and(|view| view.phase.get() != Phase::Running)
    })
}

pub(in crate::services) fn skip_badge_poll(label: &str) -> bool {
    if LIVE_MONITORS.load(Ordering::Relaxed) == 0 {
        return false;
    }
    let view = DRIVER.with_borrow(|driver| driver.views.get(label).cloned());
    view.is_some_and(|view| match view.phase.get() {
        Phase::Attempt { .. } => true,
        Phase::Suspended => match is_suspended(&view.sleep) {
            Ok(false) => {
                view.set_phase(Phase::Running);
                view.note_activity();
                false
            }
            Ok(true) => true,
            Err(_) => {
                view.block(Reason::SafetyUnknown);
                false
            }
        },
        Phase::Running => false,
    })
}

pub(in crate::services) fn badge_poll_finished(id: &str, badge: &Arc<BadgeView>) {
    if LIVE_MONITORS.load(Ordering::Relaxed) == 0 {
        return;
    }
    let view = DRIVER.with_borrow(|driver| driver.views.get(&format!("svc-{id}")).cloned());
    if let Some(view) = view {
        if Arc::ptr_eq(&view.badge, badge) && view.waiting_for_badge.replace(false) {
            view.schedule(Instant::now());
        }
    }
}

impl Driver {
    fn arm(&mut self) {
        let first = self
            .deadlines
            .first()
            .map(|entry| entry.0)
            .into_iter()
            .chain(self.rebalance_at)
            .min();
        if self.timer.map(|(_, at)| at) == first {
            return;
        }
        if let Some((id, _)) = self.timer.take() {
            let _ = unsafe { KillTimer(None, id) };
        }
        if let Some(at) = first {
            let delay = at
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(10, u32::MAX as u128);
            let id = unsafe { SetTimer(None, 0, delay as u32, Some(on_timer)) };
            if id != 0 {
                self.timer = Some((id, at));
            }
        }
    }
}

unsafe extern "system" fn on_timer(_: HWND, _: u32, id: usize, _: u32) {
    let (ready, rebalance) = DRIVER.with_borrow_mut(|driver| {
        if !driver.timer.is_some_and(|(current, _)| current == id) {
            return (Vec::new(), false);
        }
        let _ = unsafe { KillTimer(None, id) };
        driver.timer = None;
        let mut ready = Vec::new();
        let now = Instant::now();
        while driver.deadlines.first().is_some_and(|(at, _)| *at <= now) {
            let Some((_, label)) = driver.deadlines.pop_first() else {
                break;
            };
            if let Some(view) = driver.views.get(&label) {
                view.deadline.set(None);
                ready.push(Rc::clone(view));
            }
        }
        let rebalance = driver.rebalance_at.is_some_and(|at| at <= now);
        if rebalance {
            driver.rebalance_at = None;
        }
        driver.arm();
        (ready, rebalance)
    });
    for view in ready {
        view.tick();
    }
    if rebalance {
        rebalance_residency();
    }
}

fn residency_changed() {
    DRIVER.with_borrow_mut(|driver| {
        if driver.views.is_empty() {
            driver.rebalance_at = None;
        } else {
            driver
                .rebalance_at
                .get_or_insert_with(|| Instant::now() + REBALANCE_DELAY);
        }
        driver.arm();
    });
}

fn unload_candidates() -> Vec<(Instant, Rc<Monitor>, Duration, usize)> {
    let views = DRIVER.with_borrow(|driver| driver.views.values().cloned().collect::<Vec<_>>());
    let mut candidates: Vec<_> = views
        .into_iter()
        .filter_map(|view| {
            view.update_policy();
            let (last_active, normal, budget) = view.unload_policy()?;
            Some((last_active, view, normal, budget))
        })
        .collect();
    candidates.sort_unstable_by(|a, b| (&a.0, &a.1.label).cmp(&(&b.0, &b.1.label)));
    candidates
}

fn rebalance_residency() {
    let candidates = unload_candidates();
    let count = candidates.len();
    for (index, (since, view, normal, budget)) in candidates.into_iter().enumerate() {
        let over_budget = budget > 0 && index < count.saturating_sub(budget);
        view.schedule(since + if over_budget { MIN_RESIDENCY } else { normal });
    }
}

impl Monitor {
    fn set_phase(&self, phase: Phase) {
        let previous = self.phase.replace(phase);
        if (previous == Phase::Running) != (phase == Phase::Running) {
            if let Some(app) = &self.app {
                app.state::<AppState>().badges.pause(
                    &self.label,
                    &self.badge,
                    phase != Phase::Running,
                );
            }
            if phase == Phase::Running {
                self.set_status(if self.activity.borrow().uncertain {
                    "protected"
                } else {
                    "running"
                });
            }
        }
        if phase == Phase::Suspended {
            self.remember_background();
            self.set_status("suspended");
        }
        if (previous == Phase::Suspended) != (phase == Phase::Suspended) {
            residency_changed();
        }
    }

    fn set_status(&self, status: &'static str) {
        if self.status.replace(status) != status {
            if let (Some(app), Some(id)) = (&self.app, self.label.strip_prefix("svc-")) {
                emit_status(app, id, status);
            }
        }
    }

    fn unload_policy(&self) -> Option<(Instant, Duration, usize)> {
        if self.phase.get() != Phase::Suspended || self.proof.get() != DocumentProof::Reopen {
            return None;
        }
        let plan = self.plan.get()?;
        let delay = plan.unload_after?;
        let app = self.app.as_ref()?;
        let id = self.label.strip_prefix("svc-")?;
        let state = app.state::<AppState>();
        if state.active.lock().unwrap().as_deref() == Some(id)
            || state.desired_active.lock().unwrap().as_deref() == Some(id)
        {
            return None;
        }
        Some((self.activity.borrow().last_active, delay, plan.budget))
    }

    fn unload_if_due(&self) {
        let Some((since, normal, budget)) = self.unload_policy() else {
            return;
        };
        let now = Instant::now();
        if since + normal > now {
            let early = budget > 0 && since + MIN_RESIDENCY <= now && {
                let candidates = unload_candidates();
                candidates
                    .iter()
                    .take(candidates.len().saturating_sub(budget))
                    .any(|(_, view, _, _)| std::ptr::eq(view.as_ref(), self))
            };
            if !early {
                self.schedule(since + normal);
                return;
            }
        }
        // Recheck the live controller and current policy before destructive
        // close. Invalid or uncertain observations keep the document resident.
        if !self.safe_now() || !self.can_reopen() {
            self.proof.set(DocumentProof::Rejected);
            return;
        }
        let (Some(app), Some(id)) = (&self.app, self.label.strip_prefix("svc-")) else {
            return;
        };
        if super::super::lifecycle::hibernate_monitored_view(app, id) {
            self.set_status("hibernated");
            remove(&self.label);
        } else {
            self.proof.set(DocumentProof::Rejected);
        }
    }

    fn schedule(&self, at: Instant) {
        DRIVER.with_borrow_mut(|driver| {
            if !driver
                .views
                .get(&self.label)
                .is_some_and(|entry| std::ptr::eq(entry.as_ref(), self))
            {
                return;
            }
            if let Some(old) = self.deadline.replace(Some(at)) {
                driver.deadlines.remove(&(old, self.label.clone()));
            }
            driver.deadlines.insert((at, self.label.clone()));
            driver.arm();
        });
    }

    fn update_policy(&self) {
        self.plan.set((self.policy)());
    }

    fn tick(self: &Rc<Self>) {
        if self.retired.get() {
            return;
        }
        if self.initial_navigation.borrow().is_some() {
            self.start_navigation(false);
            return;
        }
        if matches!(self.phase.get(), Phase::Attempt { .. }) {
            self.block(Reason::SuspendUnavailable);
            self.set_phase(Phase::Running);
            return;
        }
        self.update_policy();
        let hidden = controller_hidden(&self.controller).unwrap_or(false);
        if self.hidden.replace(hidden) != hidden {
            self.activity.borrow_mut().last_active = Instant::now();
            if !hidden {
                self.finish_background_period();
                self.proof.set(DocumentProof::Unchecked);
            }
        }
        if self.plan.get().is_none() {
            self.block(Reason::ReloadRequired);
            return;
        }
        self.remember_background();
        let Some(idle) = self
            .plan
            .get()
            .map(|plan| plan.suspend_after)
            .filter(|_| hidden && self.activity.borrow().can_sleep())
        else {
            self.wake();
            return;
        };
        if self.phase.get() == Phase::Suspended {
            if is_suspended(&self.sleep).unwrap_or(false) {
                self.unload_if_due();
                return;
            }
            self.set_phase(Phase::Running);
            self.activity.borrow_mut().last_active = Instant::now();
        }
        let deadline = self.activity.borrow().last_active + idle;
        if deadline > Instant::now() {
            self.schedule(deadline);
            return;
        }
        if self.badge.is_evaluating() {
            self.waiting_for_badge.set(true);
            self.remember_background();
            return;
        }
        if let Some(reason) = self.unsafe_reason() {
            self.block(reason);
            return;
        }
        match self.proof.get() {
            DocumentProof::Unchecked => {
                self.check_document();
                return;
            }
            DocumentProof::Pending | DocumentProof::Rejected => {
                self.block(Reason::SafetyUnknown);
                return;
            }
            DocumentProof::SuspendOnly | DocumentProof::Reopen => {}
        }
        self.set_phase(Phase::Attempt { cancelled: false });
        self.schedule(Instant::now() + SUSPEND_TIMEOUT);
        let weak = Rc::downgrade(self);
        let handler = TrySuspendCompletedHandler::create(Box::new(move |status, accepted| {
            if let Some(view) = weak.upgrade() {
                view.update_policy();
                let failed = status.is_err() || !accepted;
                if view.retired.get() {
                    return Ok(());
                }
                let document_idle = view.activity.borrow().can_sleep();
                let accepted = !failed
                    && view.phase.get() == (Phase::Attempt { cancelled: false })
                    && view.plan.get().is_some()
                    && document_idle
                    && view.safe_now()
                    && is_suspended(&view.sleep).unwrap_or(false);
                if accepted {
                    view.set_phase(Phase::Suspended);
                } else {
                    view.wake();
                    view.set_phase(Phase::Running);
                    if failed {
                        view.block(Reason::SuspendUnavailable);
                    }
                }
                view.cancel_deadline();
                if view.phase.get() == Phase::Running {
                    view.note_activity();
                }
            }
            Ok(())
        }));
        if unsafe { self.sleep.TrySuspend(&handler) }.is_err() {
            self.block(Reason::SuspendUnavailable);
            self.set_phase(Phase::Running);
            self.cancel_deadline();
        }
    }

    fn cancel_deadline(&self) {
        DRIVER.with_borrow_mut(|driver| {
            if let Some(at) = self.deadline.take() {
                driver.deadlines.remove(&(at, self.label.clone()));
            }
            driver.arm();
        });
    }

    fn check_document(self: &Rc<Self>) {
        // Check for editing and media surfaces immediately before suspension.
        // Leave field values untouched. Unloading additionally requires the
        // independent evidence from the native document-response observer.
        let probe = windows::core::HSTRING::from(
            r#"
            (() => {
              const activity = window.__tauridiumDocumentActivity?.();
              if (![0, 1].includes(activity) || document.readyState !== 'complete' || document.designMode !== 'off' ||
                  document.querySelector('form,input,textarea,select,[contenteditable],iframe,frame,embed,object,audio,video,canvas,portal,fencedframe')) return 0;
              return activity || document.querySelector('button') ? 1 : 2;
            })()
        "#,
        );
        self.proof.set(DocumentProof::Pending);
        self.schedule(Instant::now() + SUSPEND_TIMEOUT);
        let document = self.activity.borrow().document;
        let weak = Rc::downgrade(self);
        let handler = ExecuteScriptCompletedHandler::create(Box::new(move |result, value| {
            if let Some(view) = weak.upgrade() {
                if !view.retired.get()
                    && view.proof.get() == DocumentProof::Pending
                    && view.activity.borrow().document == document
                {
                    let proof = if result.is_err() {
                        DocumentProof::Rejected
                    } else {
                        match value.as_str() {
                            "2" if view.can_reopen() => DocumentProof::Reopen,
                            "1" | "2" => DocumentProof::SuspendOnly,
                            _ => DocumentProof::Rejected,
                        }
                    };
                    view.proof.set(proof);
                    view.schedule(Instant::now());
                }
            }
            Ok(())
        }));
        if unsafe { self.core.ExecuteScript(&probe, &handler) }.is_err() {
            self.block(Reason::SafetyUnknown);
            self.cancel_deadline();
        }
    }

    fn source(&self) -> Option<Url> {
        let mut source = PWSTR::null();
        unsafe { self.core.Source(&mut source) }.ok()?;
        Url::parse(&webview2_com::take_pwstr(source)).ok()
    }

    fn can_reopen(&self) -> bool {
        !self.badge.has_recipe()
            && self.entry_url.username().is_empty()
            && self.entry_url.password().is_none()
            && self.entry_url.query().is_none()
            && self.entry_url.fragment().is_none()
            && {
                let activity = self.activity.borrow();
                activity.scriptless && activity.can_sleep()
            }
            && self.source().as_ref() == Some(&self.entry_url)
    }

    fn safe_now(&self) -> bool {
        self.unsafe_reason().is_none()
    }

    fn unsafe_reason(&self) -> Option<Reason> {
        if !matches!(controller_hidden(&self.controller), Ok(true)) {
            return Some(Reason::SafetyUnknown);
        }
        let mut playing = BOOL::default();
        if unsafe { self.audio.IsDocumentPlayingAudio(&mut playing) }.is_err() {
            return Some(Reason::SafetyUnknown);
        }
        if playing.as_bool() {
            return Some(Reason::MediaActivity);
        }
        match self.source() {
            Some(url) if url.origin().ascii_serialization() == self.origin => None,
            Some(_) => Some(Reason::PageChanged),
            None => Some(Reason::SafetyUnknown),
        }
    }

    fn wake(&self) {
        let phase = self.phase.get();
        if matches!(phase, Phase::Attempt { .. }) {
            self.set_phase(Phase::Attempt { cancelled: true });
        }
        if phase != Phase::Running || is_suspended(&self.sleep).unwrap_or(true) {
            self.proof.set(DocumentProof::Unchecked);
            match unsafe { self.sleep.Resume() } {
                Ok(()) => {
                    if phase == Phase::Suspended
                        && is_suspended(&self.sleep).is_ok_and(|value| !value)
                    {
                        self.cancel_deadline();
                        self.set_phase(Phase::Running);
                    }
                }
                Err(error) => {
                    self.activity.borrow_mut().uncertain = true;
                    if self.blocked_by.get().is_none() {
                        self.blocked_by.set(Some(Reason::SuspendUnavailable));
                    }
                    if phase == Phase::Suspended {
                        self.set_phase(Phase::Running);
                    }
                    eprintln!("Unable to resume WebView2 explicitly: {error}");
                }
            }
        }
    }

    fn block(&self, reason: Reason) {
        self.activity.borrow_mut().uncertain = true;
        // The first veto is what stopped monitoring. Later events can no
        // longer establish that the earlier reason cleared.
        if self.blocked_by.get().is_none() {
            self.blocked_by.set(Some(reason));
        }
        self.remember_background();
        self.set_status("protected");
        self.wake();
        self.stop_observing();
        if self.badge.set_lifecycle_managed(false) {
            if let (Some(app), Some(id)) = (&self.app, self.label.strip_prefix("svc-")) {
                let state = app.state::<AppState>();
                if !super::super::lifecycle::hide_inactive_on_windows(&state)
                    && state.active.lock().unwrap().as_deref() != Some(id)
                    && state.desired_active.lock().unwrap().as_deref() != Some(id)
                {
                    if let Some(view) = app.get_webview(&self.label) {
                        super::super::lifecycle::park_service(&view, false, None);
                    }
                }
            }
        }
    }

    fn note_activity(&self) {
        self.activity.borrow_mut().last_active = Instant::now();
        if self.phase.get() != Phase::Running {
            self.wake();
        }
        if self.hidden.get() && self.deadline.get().is_none() && self.activity.borrow().can_sleep()
        {
            if let Some(plan) = self.plan.get() {
                self.schedule(Instant::now() + plan.suspend_after);
            }
        }
    }
}

impl Monitor {
    fn observe(self: &Rc<Self>) -> windows::core::Result<()> {
        let mut token = 0;
        let weak = Rc::downgrade(self);
        unsafe {
            self.core.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(view) = weak.upgrade() {
                        let mut source = PWSTR::null();
                        let mut navigation = 0;
                        let valid = args.is_some_and(|args| {
                            args.Uri(&mut source).is_ok()
                                && args.NavigationId(&mut navigation).is_ok()
                        });
                        let source = webview2_com::take_pwstr(source);
                        // The opt-in view is created with a blank bootstrap.
                        // Its late native events do not describe the service.
                        if source == "about:blank" && !view.activity.borrow().started {
                            return Ok(());
                        }
                        view.activity.borrow_mut().started = true;
                        if !valid {
                            view.block(Reason::SafetyUnknown);
                        } else {
                            match Url::parse(&source) {
                                Ok(url) if url.origin().ascii_serialization() == view.origin => {}
                                Ok(_) => view.block(Reason::PageChanged),
                                Err(_) => view.block(Reason::SafetyUnknown),
                            }
                        }
                        let mut activity = view.activity.borrow_mut();
                        activity.loading = valid.then_some(navigation);
                        activity.document_ready = false;
                        activity.document = activity.document.wrapping_add(1);
                        activity.scriptless = false;
                        activity.entry_get = false;
                        view.proof.set(DocumentProof::Unchecked);
                        drop(activity);
                        view.note_activity();
                    }
                    Ok(())
                })),
                &mut token,
            )
        }?;
        let weak = Rc::downgrade(self);
        unsafe {
            self.core.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                    if let Some(view) = weak.upgrade() {
                        let mut navigation = 0;
                        let mut success = BOOL::default();
                        let valid = args.is_some_and(|args| {
                            args.NavigationId(&mut navigation).is_ok()
                                && args.IsSuccess(&mut success).is_ok()
                        });
                        let mut activity = view.activity.borrow_mut();
                        if valid && activity.loading == Some(navigation) {
                            activity.loading = None;
                            activity.document_ready = success.as_bool();
                        }
                        drop(activity);
                        view.note_activity();
                    }
                    Ok(())
                })),
                &mut token,
            )
        }?;
        let native: ICoreWebView2_4 = self.core.cast()?;
        let capture: ICoreWebView2_27 = self.core.cast()?;

        // The current live view stays awake after evidence of potentially
        // continuous work. Some sites retain camera grants, frame activity
        // and notification channels beyond the originating document.
        macro_rules! veto {
            ($interface:expr, $method:ident, $handler:ident, $reason:expr) => {{
                let weak = Rc::downgrade(self);
                unsafe {
                    $interface.$method(
                        &$handler::create(Box::new(move |_, _| {
                            if let Some(view) = weak.upgrade() {
                                view.block($reason);
                            }
                            Ok(())
                        })),
                        &mut token,
                    )
                }?;
            }};
        }
        veto!(
            native,
            add_FrameCreated,
            FrameCreatedEventHandler,
            Reason::SafetyUnknown
        );
        veto!(
            native,
            add_DownloadStarting,
            DownloadStartingEventHandler,
            Reason::DownloadStarted
        );
        veto!(
            capture,
            add_ScreenCaptureStarting,
            ScreenCaptureStartingEventHandler,
            Reason::MediaActivity
        );
        veto!(
            self.core,
            add_NewWindowRequested,
            NewWindowRequestedEventHandler,
            Reason::SafetyUnknown
        );
        veto!(
            self.core,
            add_ProcessFailed,
            ProcessFailedEventHandler,
            Reason::SafetyUnknown
        );
        veto!(
            self.core,
            add_PermissionRequested,
            PermissionRequestedEventHandler,
            Reason::SafetyUnknown
        );

        let weak = Rc::downgrade(self);
        unsafe {
            self.audio.add_IsDocumentPlayingAudioChanged(
                &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |_, _| {
                    if let Some(view) = weak.upgrade() {
                        let mut playing = BOOL::default();
                        if view.audio.IsDocumentPlayingAudio(&mut playing).is_err() {
                            view.block(Reason::SafetyUnknown);
                        } else if playing.as_bool() {
                            view.block(Reason::MediaActivity);
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )
        }?;

        for event in [
            "Network.requestWillBeSent",
            "Network.loadingFinished",
            "Network.loadingFailed",
            "Network.webSocketCreated",
            "Network.webTransportCreated",
            "Target.attachedToTarget",
            "Media.playersCreated",
            "ServiceWorker.workerRegistrationUpdated",
            "ServiceWorker.workerVersionUpdated",
        ]
        .into_iter()
        .chain(
            self.plan
                .get()
                .filter(|plan| plan.unload_after.is_some() && !self.badge.has_recipe())
                .map(|_| "Network.responseReceived"),
        ) {
            let name = windows::core::HSTRING::from(event);
            let receiver = unsafe { self.core.GetDevToolsProtocolEventReceiver(&name) }?;
            let weak = Rc::downgrade(self);
            unsafe {
                receiver.add_DevToolsProtocolEventReceived(
                    &DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                        if let Some(view) = weak.upgrade() {
                            view.devtools_event(event, args);
                        }
                        Ok(())
                    })),
                    &mut token,
                )
            }?;
            self.subscriptions.borrow_mut().push((receiver, token));
        }
        for (method, payload) in [
            (w!("Network.enable"), w!("{\"maxPostDataSize\":0}")),
            (w!("Media.enable"), w!("{}")),
            (w!("ServiceWorker.enable"), w!("{}")),
            (
                w!("Target.setAutoAttach"),
                w!("{\"autoAttach\":true,\"waitForDebuggerOnStart\":false,\"flatten\":true}"),
            ),
        ] {
            let weak = Rc::downgrade(self);
            unsafe {
                self.core.CallDevToolsProtocolMethod(
                    method,
                    payload,
                    &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                        move |result, _| {
                            if let Some(view) = weak.upgrade() {
                                view.observation_ready(result.is_ok());
                            }
                            Ok(())
                        },
                    )),
                )
            }?;
        }
        let core_profile: ICoreWebView2_13 = self.core.cast()?;
        let profile: ICoreWebView2Profile4 = unsafe { core_profile.Profile() }?.cast()?;
        let weak = Rc::downgrade(self);
        let check = GetNonDefaultPermissionSettingsCompletedHandler::create(Box::new(
            move |result, values| {
                if let Some(view) = weak.upgrade() {
                    let safe = result.is_ok()
                        && values.is_some_and(|values| {
                            let mut count = 0;
                            (unsafe { values.Count(&mut count) }).is_ok()
                                && count <= 1024
                                && (0..count).all(|index| {
                                    let Ok(permission) = (unsafe { values.GetValueAtIndex(index) })
                                    else {
                                        return false;
                                    };
                                    let mut state = COREWEBVIEW2_PERMISSION_STATE_DEFAULT;
                                    (unsafe { permission.PermissionState(&mut state) }).is_ok()
                                        && state != COREWEBVIEW2_PERMISSION_STATE_ALLOW
                                })
                        });
                    view.observation_ready(safe);
                }
                Ok(())
            },
        ));
        unsafe { profile.GetNonDefaultPermissionSettings(&check) }?;
        Ok(())
    }

    fn observation_ready(&self, safe: bool) {
        if safe {
            let remaining = self.observations_starting.get().saturating_sub(1);
            self.observations_starting.set(remaining);
            if remaining == 0 {
                self.start_navigation(true);
            }
        } else {
            self.start_navigation(false);
        }
    }

    fn start_navigation(&self, observed: bool) {
        let url = self.initial_navigation.borrow_mut().take();
        if let Some(url) = url {
            self.cancel_deadline();
            self.update_policy();
            self.hidden
                .set(controller_hidden(&self.controller).unwrap_or(false));
            self.activity.borrow_mut().observed = observed;
            if observed {
                self.set_status("running");
            } else {
                self.block(Reason::SafetyUnknown);
            }
            let target = windows::core::HSTRING::from(url.as_str());
            if let Err(error) = unsafe { self.core.Navigate(&target) } {
                eprintln!("Unable to start a service with WebView2 activity observation: {error}");
                self.block(Reason::SafetyUnknown);
            }
        }
    }

    fn devtools_event(
        &self,
        event: &str,
        args: Option<ICoreWebView2DevToolsProtocolEventReceivedEventArgs>,
    ) {
        if self.activity.borrow().uncertain {
            return;
        }
        if let Some(reason) = match event {
            "Network.webSocketCreated" | "Network.webTransportCreated" => {
                Some(Reason::BackgroundNetwork)
            }
            "Media.playersCreated" => Some(Reason::MediaActivity),
            "Target.attachedToTarget" => Some(Reason::BackgroundWorker),
            _ => None,
        } {
            self.block(reason);
            return;
        }
        let mut payload = PWSTR::null();
        if !args.is_some_and(|args| unsafe { args.ParameterObjectAsJson(&mut payload) }.is_ok()) {
            self.block(Reason::SafetyUnknown);
            return;
        }
        let payload = webview2_com::take_pwstr(payload);
        if payload.len() > 256 * 1024 {
            self.block(Reason::SafetyUnknown);
            return;
        }
        let Ok(data) = serde_json::from_str::<serde_json::Value>(&payload) else {
            self.block(Reason::SafetyUnknown);
            return;
        };
        if let Some(key) = match event {
            "ServiceWorker.workerRegistrationUpdated" => Some("registrations"),
            "ServiceWorker.workerVersionUpdated" => Some("versions"),
            _ => None,
        } {
            match data.get(key).and_then(serde_json::Value::as_array) {
                Some(items) if items.is_empty() => {}
                Some(_) => self.block(Reason::BackgroundWorker),
                None => self.block(Reason::SafetyUnknown),
            }
            return;
        }
        if event == "Network.responseReceived" {
            if data.get("type").and_then(serde_json::Value::as_str) == Some("Document") {
                let mut activity = self.activity.borrow_mut();
                activity.scriptless = activity.entry_get
                    && activity.loading.is_some()
                    && data.get("response").is_some_and(|response| {
                        response.get("url").and_then(serde_json::Value::as_str)
                            == Some(self.entry_url.as_str())
                            && super::scriptless_response(response)
                    });
            }
            return;
        }
        let Some(request) = data
            .get("requestId")
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 128)
        else {
            self.block(Reason::SafetyUnknown);
            return;
        };
        let mut activity = self.activity.borrow_mut();
        if event == "Network.requestWillBeSent" {
            let method = data
                .pointer("/request/method")
                .and_then(serde_json::Value::as_str);
            if data.get("type").and_then(serde_json::Value::as_str) == Some("Document") {
                activity.entry_get = method == Some("GET")
                    && data
                        .pointer("/request/url")
                        .and_then(serde_json::Value::as_str)
                        == Some(self.entry_url.as_str());
            }
            if !matches!(method, Some("GET" | "HEAD"))
                || activity.requests.len() >= 1024
                || matches!(
                    data.get("type").and_then(serde_json::Value::as_str),
                    Some(
                        "XHR"
                            | "Fetch"
                            | "EventSource"
                            | "Ping"
                            | "WebSocket"
                            | "Media"
                            | "Preflight"
                    )
                )
            {
                let reason = if method.is_none() || activity.requests.len() >= 1024 {
                    Reason::SafetyUnknown
                } else {
                    Reason::BackgroundNetwork
                };
                drop(activity);
                self.block(reason);
                return;
            }
            activity.requests.insert(request.to_owned());
        } else {
            activity.requests.remove(request);
        }
        drop(activity);
        self.note_activity();
    }

    fn stop_observing(&self) {
        let subscriptions = std::mem::take(&mut *self.subscriptions.borrow_mut());
        if subscriptions.is_empty() {
            return;
        }
        for (receiver, token) in subscriptions {
            let _ = unsafe { receiver.remove_DevToolsProtocolEventReceived(token) };
        }
        for (method, payload) in [
            (w!("Network.disable"), w!("{}")),
            (w!("Media.disable"), w!("{}")),
            (w!("ServiceWorker.disable"), w!("{}")),
            (
                w!("Target.setAutoAttach"),
                w!("{\"autoAttach\":false,\"waitForDebuggerOnStart\":false,\"flatten\":true}"),
            ),
        ] {
            let _ = unsafe {
                self.core.CallDevToolsProtocolMethod(
                    method,
                    payload,
                    &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
                )
            };
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/support/webview2.rs"]
mod fixture;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ServiceFlags;
    use fixture::{assert_visibility, evaluate, pump_for, TestWindow};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::atomic::{AtomicBool, Ordering},
    };
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNOACTIVATE};
    use wry::{WebContext, WebViewBuilder, WebViewExtWindows};

    #[test]
    fn real_controller_suspends_passive_pages_and_protects_active_work() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let server = std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                let Ok((mut socket, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                std::thread::spawn(move || {
                    let _ = socket.set_nonblocking(false);
                    let _ = socket.set_read_timeout(Some(Duration::from_secs(10)));
                    let mut reader = BufReader::new(&socket);
                    let mut request = String::new();
                    if reader.read_line(&mut request).is_err() {
                        return;
                    }
                    let mut header = String::new();
                    for _ in 0..80 {
                        header.clear();
                        if !matches!(reader.read_line(&mut header), Ok(size) if size > 0)
                            || header == "\r\n"
                        {
                            break;
                        }
                    }
                    let body = if request.starts_with("GET /network ") {
                        "<script>window.marker=42; fetch('/data').catch(() => {}); window.workStarted=true;</script>"
                    } else if request.starts_with("GET /worker ") {
                        "<script>window.marker=42; const script=new Blob(['postMessage(1); setInterval(() => postMessage(1), 50)'],{type:'text/javascript'}); window.worker=new Worker(URL.createObjectURL(script)); window.worker.onmessage=()=>window.workStarted=true; window.worker.onerror=e=>window.workerError=e.message;</script>"
                    } else if request.starts_with("GET /quiet ") {
                        "<script>window.marker=42; window.count=0; setInterval(() => window.count++, 100);</script>"
                    } else if request.starts_with("GET /call ") {
                        "<script>window.marker=42; const signal = new WebSocket(location.origin.replace('http','ws') + '/signalling'); window.workStarted = true;</script>"
                    } else if request.starts_with("GET /stream ") {
                        "<script>window.marker=42; fetch('/stream-data').then(r=>r.body.getReader().read()); window.workStarted=true;</script>"
                    } else if request.starts_with("GET /auth ") {
                        "<script>window.marker=42; fetch('/token', {method:'POST', body:'fixture'}); window.workStarted=true;</script>"
                    } else if request.starts_with("GET /draft ") {
                        "<textarea id='draft'></textarea><script>window.marker=42;document.getElementById('draft').value='keep this draft';</script>"
                    } else if request.starts_with("GET /static ") {
                        "<!doctype html><main id='static-fixture'>Scriptless reference page</main>"
                    } else if request.starts_with("GET /stream-data ") {
                        let _ = write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nchunk");
                        std::thread::sleep(Duration::from_secs(3));
                        return;
                    } else {
                        "fixture"
                    };
                    let csp = if request.starts_with("GET /static ") {
                        "Content-Security-Policy: default-src 'self'; script-src 'none'; object-src 'none'\r\n"
                    } else {
                        ""
                    };
                    let _ = write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{csp}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });

        for (route, allowed, observed_work) in [
            ("quiet", true, false),
            ("static", true, false),
            ("draft", false, false),
            ("network", false, true),
            ("worker", false, true),
            ("call", false, true),
            ("stream", false, true),
            ("auth", false, true),
        ] {
            let storage = tempfile::tempdir().unwrap();
            let mut context = WebContext::new(Some(storage.path().to_owned()));
            let host = TestWindow::new();
            host.show(SW_SHOWNOACTIVATE);
            let view = WebViewBuilder::new_with_web_context(&mut context)
                .with_url("about:blank")
                .with_initialization_script(DOCUMENT_GUARD)
                .with_focused(false)
                .build(&host)
                .unwrap();
            let permitted = Rc::new(Cell::new(true));
            let policy = Rc::clone(&permitted);
            let monitor = attach(
                view.controller(),
                "svc-fixture".into(),
                origin.clone(),
                format!("{origin}/{route}").parse().unwrap(),
                Arc::new(BadgeView::default()),
                Box::new(move || {
                    policy.get().then_some(Plan {
                        suspend_after: Duration::from_millis(120),
                        unload_after: Some(Duration::from_secs(900)),
                        budget: 0,
                    })
                }),
                None,
            )
            .unwrap();
            let marker = if route == "static" {
                "document.getElementById('static-fixture') ? 42 : 0"
            } else {
                "window.marker"
            };
            let last_completion = Rc::new(Cell::new(None));
            let completion = Rc::clone(&last_completion);
            let mut completion_token = 0;
            unsafe {
                monitor.core.add_NavigationCompleted(
                    &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            let mut id = 0;
                            let mut status = COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN;
                            if args.NavigationId(&mut id).is_ok()
                                && args.WebErrorStatus(&mut status).is_ok()
                            {
                                completion.set(Some((id, status.0)));
                            }
                        }
                        Ok(())
                    })),
                    &mut completion_token,
                )
            }
            .unwrap();
            // The hosted runner starts a fresh browser profile per route.
            // Await native completion before probing. A script submitted in
            // the blank document can be discarded during the transition.
            let load_deadline = Instant::now() + Duration::from_secs(30);
            while !monitor.activity.borrow().document_ready && Instant::now() < load_deadline {
                pump_for(Duration::from_millis(20));
            }
            {
                let activity = monitor.activity.borrow();
                assert!(
                    activity.document_ready,
                    "{route} did not load: pending={} observed={} started={} outstanding={} loading={:?} last_completion={:?}",
                    monitor.initial_navigation.borrow().is_some(),
                    activity.observed,
                    activity.started,
                    monitor.observations_starting.get(),
                    activity.loading,
                    last_completion.get()
                );
            }
            unsafe {
                monitor
                    .core
                    .remove_NavigationCompleted(completion_token)
                    .unwrap()
            };
            assert_visibility(&view, true, route);
            assert_eq!(evaluate(&view, marker), 42, "fixture marker for {route}");
            if observed_work {
                let deadline = Instant::now() + Duration::from_secs(6);
                loop {
                    pump_for(Duration::from_millis(100));
                    let work_running = evaluate(&view, "Boolean(window.workStarted)") == true;
                    if work_running && monitor.activity.borrow().uncertain {
                        break;
                    }
                    assert!(Instant::now() < deadline,
                        "expected live {route} activity to veto suspension: work_running={work_running}, worker_error={}",
                        evaluate(&view, "window.workerError"));
                }
            }
            let activity = monitor.activity.borrow();
            assert!(
                activity.observed,
                "native observations did not initialize for {route}, {} outstanding",
                monitor.observations_starting.get()
            );
            assert_eq!(
                activity.uncertain, observed_work,
                "live observation for {route}"
            );
            drop(activity);

            host.show(SW_HIDE);
            assert_visibility(&view, false, "hidden fixture");
            monitor.schedule(Instant::now());
            pump_for(Duration::from_millis(1000));
            assert_eq!(is_suspended(&monitor.sleep).unwrap(), allowed, "{route}");
            if allowed {
                assert_eq!(
                    monitor.background_decision.get(),
                    Some(Reason::Suspended),
                    "{route}"
                );
            } else {
                assert!(monitor.blocked_by.get().is_some(), "{route}");
                assert_eq!(
                    monitor.background_decision.get(),
                    monitor.blocked_by.get(),
                    "{route}"
                );
            }
            if route == "static" {
                assert!(monitor.proof.get() == DocumentProof::Reopen);
            } else {
                assert!(monitor.proof.get() != DocumentProof::Reopen);
            }
            assert_eq!(
                skip_badge_poll("svc-fixture"),
                allowed,
                "badge evaluation guard for {route}"
            );
            let previous_decision = monitor.background_decision.get();
            monitor.finish_background_period();
            assert_eq!(monitor.last_background.get(), previous_decision);
            // Re-enabling a background requirement revokes eligibility even
            // while the host remains hidden.
            permitted.set(false);
            monitor.schedule(Instant::now());
            pump_for(Duration::from_millis(240));
            assert!(!is_suspended(&monitor.sleep).unwrap());
            host.show(SW_SHOWNOACTIVATE);
            assert_eq!(monitor.last_background.get(), previous_decision);
            assert_eq!(evaluate(&view, marker), 42);
            if route == "draft" {
                assert_eq!(
                    evaluate(&view, "document.getElementById('draft').value"),
                    "keep this draft"
                );
            }
            remove("svc-fixture");
        }
        stop.store(true, Ordering::Relaxed);
        server.join().unwrap();
    }

    #[test]
    fn background_requirements_take_precedence_over_suspension() {
        assert_eq!(
            diagnostics::background_requirement(ServiceFlags::default()),
            Some(Reason::Notifications)
        );
        let flags = ServiceFlags {
            notif: false,
            badge: false,
            hibernation: true,
            ..ServiceFlags::default()
        };
        assert_eq!(diagnostics::background_requirement(flags), None);
        assert_eq!(
            diagnostics::background_requirement(ServiceFlags {
                badge: true,
                ..flags
            }),
            Some(Reason::UnreadBadge)
        );
        assert_eq!(
            diagnostics::background_requirement(ServiceFlags {
                notif: true,
                ..flags
            }),
            Some(Reason::Notifications)
        );
        assert_eq!(
            diagnostics::background_requirement(ServiceFlags {
                background_required: true,
                ..flags
            }),
            Some(Reason::BackgroundFeatures)
        );
    }
}
