//! On-demand explanations for the UI, using the existing lifecycle observations.

use super::{controller_hidden, eligible_preference, is_suspended, Monitor, Phase, DRIVER};
use crate::{require_known_service, AppState, ServiceFlags};
use serde::Serialize;
use std::time::Instant;
use tauri::{AppHandle, Manager};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Reason {
    NotLoaded,
    Hibernated,
    Suspended,
    Visible,
    AdaptiveLifecycleOff,
    SharedSession,
    Notifications,
    UnreadBadge,
    BackgroundFeatures,
    PausingOff,
    ReloadRequired,
    CheckingSafety,
    LoadingPage,
    PendingRequests,
    WaitingForInactivity,
    CheckingBadge,
    DownloadStarted,
    BackgroundNetwork,
    BackgroundWorker,
    MediaActivity,
    PageChanged,
    SafetyUnknown,
    SuspendUnavailable,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Explanation {
    current: Reason,
    last_background: Option<Reason>,
}

pub(super) fn background_requirement(flags: ServiceFlags) -> Option<Reason> {
    if flags.notif {
        Some(Reason::Notifications)
    } else if flags.badge {
        Some(Reason::UnreadBadge)
    } else {
        flags
            .background_required
            .then_some(Reason::BackgroundFeatures)
    }
}

impl Monitor {
    fn running_reason(&self) -> Reason {
        if let Some(reason) = self.blocked_by.get() {
            return reason;
        }
        if self.initial_navigation.borrow().is_some() {
            return Reason::CheckingSafety;
        }
        let activity = self.activity.borrow();
        if activity.loading.is_some() {
            return Reason::LoadingPage;
        }
        if !activity.started {
            return Reason::CheckingSafety;
        }
        if !activity.observed || !activity.document_ready {
            return Reason::SafetyUnknown;
        }
        if !activity.requests.is_empty() {
            return Reason::PendingRequests;
        }
        if self
            .plan
            .get()
            .is_some_and(|plan| activity.last_active + plan.suspend_after > Instant::now())
        {
            return Reason::WaitingForInactivity;
        }
        if self.waiting_for_badge.get() {
            return Reason::CheckingBadge;
        }
        Reason::CheckingSafety
    }

    pub(super) fn remember_background(&self) {
        if self.hidden.get() {
            let reason = if self.phase.get() == Phase::Suspended && self.blocked_by.get().is_none()
            {
                Reason::Suspended
            } else {
                self.running_reason()
            };
            self.background_decision.set(Some(reason));
        }
    }

    pub(super) fn finish_background_period(&self) {
        if let Some(reason) = self.background_decision.take() {
            self.last_background.set(Some(reason));
        }
    }

    fn explain(&self) -> Reason {
        match is_suspended(&self.sleep) {
            Ok(true) => return Reason::Suspended,
            Err(_) => return Reason::SafetyUnknown,
            Ok(false) => {}
        }
        // Keep a known veto visible after activation. It still applies to
        // this page when it next goes into the background.
        if let Some(reason) = self.blocked_by.get() {
            return reason;
        }
        if (self.policy)().is_none() {
            return Reason::ReloadRequired;
        }
        match controller_hidden(&self.controller) {
            Ok(false) => Reason::Visible,
            Ok(true) => self.running_reason(),
            Err(_) => Reason::SafetyUnknown,
        }
    }
}

fn snapshot(state: &AppState, id: &str) -> Explanation {
    let label = format!("svc-{id}");
    let monitor = DRIVER.with_borrow(|driver| driver.views.get(&label).cloned());
    let last_background = monitor.as_ref().and_then(|view| view.last_background.get());
    let current = if state.hibernated.lock().unwrap().contains(id) {
        Reason::Hibernated
    } else if !state.created.lock().unwrap().contains(id) {
        Reason::NotLoaded
    } else if let Err(reason) = eligible_preference(state, id) {
        reason
    } else if let Some(view) = monitor {
        view.explain()
    } else if state.badges.lifecycle_managed(id) {
        Reason::CheckingSafety
    } else {
        Reason::ReloadRequired
    };
    Explanation {
        current,
        last_background: last_background.filter(|last| *last != current),
    }
}

#[tauri::command]
pub(crate) async fn get_service_lifecycle(
    app: AppHandle,
    service_id: String,
) -> Result<Explanation, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    let shell = app.clone();
    app.run_on_main_thread(move || {
        let state = shell.state::<AppState>();
        let _ = send.send(
            require_known_service(&state, &service_id).map(|()| snapshot(&state, &service_id)),
        );
    })
    .map_err(|error| error.to_string())?;
    receive
        .await
        .map_err(|_| "Service lifecycle details are unavailable".to_string())?
}
