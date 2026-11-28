//! Service orchestration. Commands share one lifecycle, preserving view identity and sessions.

mod badges;
pub(crate) mod commands;
mod downloads;
pub(crate) mod lifecycle;
pub(crate) mod navigation;
mod shortcuts;
mod storage;
mod webview;

pub(crate) use badges::{clear_badges, start_badge_poller};
#[cfg(windows)]
pub(crate) use lifecycle::refresh_inactive_service_visibility;
pub(crate) use lifecycle::{hide_service_webviews, service_rect, service_toast_overlay_script};
pub(crate) use shortcuts::SHORTCUT_ACTIONS;

#[cfg(test)]
mod tests;
