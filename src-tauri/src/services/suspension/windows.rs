//! UI-thread ownership of the opted-in WebView2 controllers and deadlines.

use super::super::badges::BadgeView;
use super::Preference;
use crate::{AppState, ServiceFlags};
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
use tauri::{AppHandle, Manager, Url, Webview};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler,
    DownloadStartingEventHandler, FrameCreatedEventHandler,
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

const START_TIMEOUT: Duration = Duration::from_secs(1);
const SUSPEND_TIMEOUT: Duration = Duration::from_secs(5);
static LIVE_MONITORS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static DRIVER: RefCell<Driver> = RefCell::new(Driver::default());
}

#[derive(Default)]
struct Driver {
    views: HashMap<String, Rc<Monitor>>,
    deadlines: BTreeSet<(Instant, String)>,
    timer: Option<(usize, Instant)>,
}

struct Monitor {
    label: String,
    policy: Box<dyn Fn() -> Option<Duration>>,
    app: Option<AppHandle>,
    controller: ICoreWebView2Controller,
    core: ICoreWebView2,
    sleep: ICoreWebView2_3,
    audio: ICoreWebView2_8,
    origin: String,
    badge: Arc<BadgeView>,
    activity: RefCell<Activity>,
    initial_navigation: RefCell<Option<Url>>,
    observations_starting: Cell<u8>,
    subscriptions: RefCell<Vec<(ICoreWebView2DevToolsProtocolEventReceiver, i64)>>,
    deadline: Cell<Option<Instant>>,
    idle: Cell<Option<Duration>>,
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

struct Activity {
    observed: bool,
    uncertain: bool,
    loading: Option<u64>,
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

fn continuous(flags: ServiceFlags, hibernation: bool) -> bool {
    flags.notif || flags.badge || (hibernation && flags.hibernation)
}

pub(in crate::services) fn preference_for(
    state: &AppState,
    id: &str,
    recipe: &str,
    url: &Url,
) -> Option<Preference> {
    let settings = state.settings.lock().unwrap();
    let preference = Preference::for_service(&settings, id)?;
    if super::super::storage::sandbox_for_service(&settings, id).is_some() {
        return None;
    }
    let hibernation = settings
        .get("hibernationTimer")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0)
        > 0;
    drop(settings);
    let flags = state
        .flags
        .lock()
        .unwrap()
        .get(id)
        .copied()
        .unwrap_or_default();
    if continuous(flags, hibernation) {
        return None;
    }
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
        let policy = move || current_idle(&app.state::<AppState>(), &id, &preference);
        if attach(
            platform.controller(),
            native.label().to_owned(),
            origin,
            url.clone(),
            badge,
            Box::new(policy),
            Some(native.app_handle().clone()),
        )
        .is_err()
        {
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
    policy: Box<dyn Fn() -> Option<Duration>>,
    app: Option<AppHandle>,
) -> windows::core::Result<Rc<Monitor>> {
    let core = unsafe { controller.CoreWebView2() }?;
    let monitor = Rc::new(Monitor {
        label,
        origin,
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
        idle: Cell::new(None),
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
    monitor.schedule(Instant::now() + START_TIMEOUT);
    let deadline_set = DRIVER.with_borrow(|driver| driver.timer.is_some());
    if !deadline_set || monitor.observe().is_err() {
        monitor.start_navigation(false);
    }
    Ok(monitor)
}

fn current_idle(state: &AppState, id: &str, scope: &Preference) -> Option<Duration> {
    let settings = state.settings.lock().unwrap();
    if super::super::storage::sandbox_for_service(&settings, id).is_some() {
        return None;
    }
    let preference = Preference::for_service(&settings, id)
        .filter(|current| current.origin == scope.origin && current.recipe_id == scope.recipe_id);
    let hibernation = settings
        .get("hibernationTimer")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0)
        > 0;
    drop(settings);
    let flags = state
        .flags
        .lock()
        .unwrap()
        .get(id)
        .copied()
        .unwrap_or_default();
    preference
        .filter(|_| !continuous(flags, hibernation))
        .map(|policy| Duration::from_secs(u64::from(policy.idle_seconds)))
}

pub(crate) fn refresh(app: &AppHandle) {
    if LIVE_MONITORS.load(Ordering::Relaxed) == 0 {
        return;
    }
    // Host visibility and child presentation can be updated by the native
    // window procedure after Tauri has delivered its event.
    let _ = app.run_on_main_thread(|| {
        let views = DRIVER.with_borrow(|driver| driver.views.values().cloned().collect::<Vec<_>>());
        let when = Instant::now() + Duration::from_millis(20);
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
    drop(removed);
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
                view.block();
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
        let first = self.deadlines.first().map(|entry| entry.0);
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
    let ready = DRIVER.with_borrow_mut(|driver| {
        if !driver.timer.is_some_and(|(current, _)| current == id) {
            return Vec::new();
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
        driver.arm();
        ready
    });
    for view in ready {
        view.tick();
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
        self.idle.set((self.policy)());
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
            self.block();
            self.set_phase(Phase::Running);
            return;
        }
        self.update_policy();
        let hidden = controller_hidden(&self.controller).unwrap_or(false);
        if self.hidden.replace(hidden) != hidden {
            self.activity.borrow_mut().last_active = Instant::now();
        }
        if self.idle.get().is_none() {
            self.block();
            return;
        }
        let Some(idle) = self
            .idle
            .get()
            .filter(|_| hidden && self.activity.borrow().can_sleep())
        else {
            self.wake();
            return;
        };
        if self.phase.get() == Phase::Suspended {
            if is_suspended(&self.sleep).unwrap_or(false) {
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
            return;
        }
        if !self.safe_now() {
            self.block();
            return;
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
                    && view.idle.get().is_some()
                    && document_idle
                    && view.safe_now()
                    && is_suspended(&view.sleep).unwrap_or(false);
                if accepted {
                    view.set_phase(Phase::Suspended);
                } else {
                    view.wake();
                    view.set_phase(Phase::Running);
                    if failed {
                        view.block();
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
            self.block();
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

    fn safe_now(&self) -> bool {
        let mut playing = BOOL::default();
        if !controller_hidden(&self.controller).unwrap_or(false)
            || unsafe { self.audio.IsDocumentPlayingAudio(&mut playing) }.is_err()
            || playing.as_bool()
        {
            return false;
        }
        let mut source = PWSTR::null();
        if unsafe { self.core.Source(&mut source) }.is_err() {
            return false;
        }
        let source = webview2_com::take_pwstr(source);
        Url::parse(&source).is_ok_and(|url| url.origin().ascii_serialization() == self.origin)
    }

    fn wake(&self) {
        let phase = self.phase.get();
        if matches!(phase, Phase::Attempt { .. }) {
            self.set_phase(Phase::Attempt { cancelled: true });
        }
        if phase != Phase::Running || is_suspended(&self.sleep).unwrap_or(true) {
            match unsafe { self.sleep.Resume() } {
                Ok(()) => {
                    if phase == Phase::Suspended
                        && is_suspended(&self.sleep).is_ok_and(|value| !value)
                    {
                        self.set_phase(Phase::Running);
                    }
                }
                Err(error) => {
                    self.activity.borrow_mut().uncertain = true;
                    if phase == Phase::Suspended {
                        self.set_phase(Phase::Running);
                    }
                    eprintln!("Unable to resume WebView2 explicitly: {error}");
                }
            }
        }
    }

    fn block(&self) {
        self.activity.borrow_mut().uncertain = true;
        self.wake();
        self.stop_observing();
    }

    fn note_activity(&self) {
        self.activity.borrow_mut().last_active = Instant::now();
        if self.phase.get() != Phase::Running {
            self.wake();
        }
        if self.hidden.get() && self.deadline.get().is_none() && self.activity.borrow().can_sleep()
        {
            if let Some(idle) = self.idle.get() {
                self.schedule(Instant::now() + idle);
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
                        if !valid
                            || !Url::parse(&source)
                                .is_ok_and(|url| url.origin().ascii_serialization() == view.origin)
                        {
                            view.block();
                        }
                        let mut activity = view.activity.borrow_mut();
                        activity.loading = valid.then_some(navigation);
                        activity.document_ready = false;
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
            ($interface:expr, $method:ident, $handler:ident) => {{
                let weak = Rc::downgrade(self);
                unsafe {
                    $interface.$method(
                        &$handler::create(Box::new(move |_, _| {
                            if let Some(view) = weak.upgrade() {
                                view.block();
                            }
                            Ok(())
                        })),
                        &mut token,
                    )
                }?;
            }};
        }
        veto!(native, add_FrameCreated, FrameCreatedEventHandler);
        veto!(native, add_DownloadStarting, DownloadStartingEventHandler);
        veto!(
            capture,
            add_ScreenCaptureStarting,
            ScreenCaptureStartingEventHandler
        );
        veto!(
            self.core,
            add_NewWindowRequested,
            NewWindowRequestedEventHandler
        );
        veto!(self.core, add_ProcessFailed, ProcessFailedEventHandler);
        veto!(
            self.core,
            add_PermissionRequested,
            PermissionRequestedEventHandler
        );

        let weak = Rc::downgrade(self);
        unsafe {
            self.audio.add_IsDocumentPlayingAudioChanged(
                &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |_, _| {
                    if let Some(view) = weak.upgrade() {
                        let mut playing = BOOL::default();
                        if view.audio.IsDocumentPlayingAudio(&mut playing).is_err()
                            || playing.as_bool()
                        {
                            view.block();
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
        ] {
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
            if !observed {
                self.block();
            }
            let target = windows::core::HSTRING::from(url.as_str());
            if let Err(error) = unsafe { self.core.Navigate(&target) } {
                eprintln!("Unable to start a service with WebView2 activity observation: {error}");
                self.block();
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
        if matches!(
            event,
            "Network.webSocketCreated"
                | "Network.webTransportCreated"
                | "Media.playersCreated"
                | "Target.attachedToTarget"
        ) {
            self.block();
            return;
        }
        let mut payload = PWSTR::null();
        if !args.is_some_and(|args| unsafe { args.ParameterObjectAsJson(&mut payload) }.is_ok()) {
            self.block();
            return;
        }
        let payload = webview2_com::take_pwstr(payload);
        if payload.len() > 256 * 1024 {
            self.block();
            return;
        }
        let Ok(data) = serde_json::from_str::<serde_json::Value>(&payload) else {
            self.block();
            return;
        };
        if let Some(key) = match event {
            "ServiceWorker.workerRegistrationUpdated" => Some("registrations"),
            "ServiceWorker.workerVersionUpdated" => Some("versions"),
            _ => None,
        } {
            if !data
                .get(key)
                .and_then(serde_json::Value::as_array)
                .is_some_and(Vec::is_empty)
            {
                self.block();
            }
            return;
        }
        let Some(request) = data
            .get("requestId")
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 128)
        else {
            self.block();
            return;
        };
        let mut activity = self.activity.borrow_mut();
        if event == "Network.requestWillBeSent" {
            if activity.requests.len() >= 1024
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
                drop(activity);
                self.block();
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
    use fixture::{assert_visibility, evaluate, pump_for, TestWindow};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::atomic::{AtomicBool, Ordering},
    };
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNOACTIVATE};
    use wry::{WebContext, WebViewBuilder, WebViewExtWindows};

    #[test]
    fn real_controller_suspends_passive_pages_and_vetoes_network_and_workers() {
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
                    let _ = socket.set_read_timeout(Some(Duration::from_secs(1)));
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
                    } else {
                        "fixture"
                    };
                    let mime = "text/html";
                    let _ = write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });

        for (route, allowed) in [("quiet", true), ("network", false), ("worker", false)] {
            let storage = tempfile::tempdir().unwrap();
            let mut context = WebContext::new(Some(storage.path().to_owned()));
            let host = TestWindow::new();
            host.show(SW_SHOWNOACTIVATE);
            let view = WebViewBuilder::new_with_web_context(&mut context)
                .with_url("about:blank")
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
                Box::new(move || policy.get().then_some(Duration::from_millis(120))),
                None,
            )
            .unwrap();
            let load_deadline = Instant::now() + Duration::from_secs(8);
            loop {
                pump_for(Duration::from_millis(150));
                if evaluate(&view, "window.marker") == 42 {
                    break;
                }
                if Instant::now() >= load_deadline {
                    let activity = monitor.activity.borrow();
                    panic!("{route} did not load: pending={} observed={} started={} document_ready={} outstanding={}",
                        monitor.initial_navigation.borrow().is_some(), activity.observed,
                        activity.started, activity.document_ready, monitor.observations_starting.get());
                }
            }
            if !allowed {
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
            assert_eq!(activity.uncertain, !allowed, "live observation for {route}");
            drop(activity);

            host.show(SW_HIDE);
            assert_visibility(&view, false, "hidden fixture");
            monitor.schedule(Instant::now());
            pump_for(Duration::from_millis(1000));
            assert_eq!(is_suspended(&monitor.sleep).unwrap(), allowed, "{route}");
            assert_eq!(
                skip_badge_poll("svc-fixture"),
                allowed,
                "badge evaluation guard for {route}"
            );
            // Re-enabling a background requirement revokes eligibility even
            // while the host remains hidden.
            permitted.set(false);
            monitor.schedule(Instant::now());
            pump_for(Duration::from_millis(240));
            assert!(!is_suspended(&monitor.sleep).unwrap());
            host.show(SW_SHOWNOACTIVATE);
            assert_eq!(evaluate(&view, "window.marker"), 42);
            remove("svc-fixture");
        }
        stop.store(true, Ordering::Relaxed);
        server.join().unwrap();
    }

    #[test]
    fn background_requirements_take_precedence_over_suspension() {
        assert!(continuous(ServiceFlags::default(), false));
        let flags = ServiceFlags {
            notif: false,
            badge: false,
            hibernation: true,
            ..ServiceFlags::default()
        };
        assert!(continuous(flags, true));
        assert!(!continuous(flags, false));
        assert!(continuous(
            ServiceFlags {
                badge: true,
                ..flags
            },
            false
        ));
        assert!(continuous(
            ServiceFlags {
                notif: true,
                ..flags
            },
            false
        ));
    }
}
