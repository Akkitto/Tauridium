#![cfg(windows)]

use std::num::NonZeroIsize;
use windows::{
    core::{w, BOOL},
    Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, IsIconic, IsWindowVisible, ShowWindow, SHOW_WINDOW_CMD,
            SW_HIDE, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_OVERLAPPEDWINDOW,
        },
    },
};
use wry::{
    raw_window_handle::{
        HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
    },
    WebContext, WebView, WebViewBuilder, WebViewExtWindows,
};

struct TestWindow(HWND);

impl TestWindow {
    fn new() -> Self {
        // An off-screen, nonactivating host exercises native window messages
        // without stealing focus or using the installed application's profile.
        Self(
            unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!("Tauridium visibility test"),
                    WS_OVERLAPPEDWINDOW,
                    -30_000,
                    -30_000,
                    480,
                    320,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .expect("create off-screen test host"),
        )
    }

    fn show(&self, mode: SHOW_WINDOW_CMD) {
        let _ = unsafe { ShowWindow(self.0, mode) };
    }
}

impl HasWindowHandle for TestWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = NonZeroIsize::new(self.0 .0 as isize).expect("live test window");
        // SAFETY: The borrow cannot outlive the owned HWND.
        Ok(unsafe {
            WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(handle)))
        })
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

fn builder(context: &mut WebContext) -> WebViewBuilder<'_> {
    WebViewBuilder::new_with_web_context(context)
        .with_html("<!doctype html><title>Visibility fixture</title>")
        .with_focused(false)
}

fn assert_visibility(view: &WebView, expected: bool, stage: &str) {
    let mut visible = BOOL::default();
    // Read the actual WebView2 controller. The container's Win32 visible
    // style is deliberately preserved while the host is hidden.
    unsafe { view.controller().IsVisible(&mut visible) }.expect("read WebView2 visibility");
    assert_eq!(visible.as_bool(), expected, "{stage}");
}

#[test]
fn controllers_follow_their_host_and_restore_each_views_visibility_intent() {
    let storage = tempfile::tempdir().expect("isolated WebView2 data folder");
    let mut context = WebContext::new(Some(storage.path().to_owned()));
    let host = TestWindow::new();
    let shell = builder(&mut context).build(&host).expect("shell");
    let service = builder(&mut context)
        .build_as_child(&host)
        .expect("service");
    let panel = builder(&mut context)
        .with_visible(false)
        .build_as_child(&host)
        .expect("hidden panel");

    assert_visibility(&shell, false, "hidden startup shell");
    assert_visibility(&service, false, "hidden startup service");
    host.show(SW_SHOWNOACTIVATE);
    assert!(unsafe { IsWindowVisible(host.0) }.as_bool());
    assert_visibility(&shell, true, "startup reveal");
    assert_visibility(&service, true, "visible service");
    assert_visibility(&panel, false, "explicitly hidden panel");

    host.show(SW_SHOWMINNOACTIVE);
    assert!(unsafe { IsIconic(host.0) }.as_bool());
    assert_visibility(&shell, false, "taskbar minimize");
    assert_visibility(&service, false, "service minimized with host");
    let late = builder(&mut context)
        .build_as_child(&host)
        .expect("late preload");
    assert_visibility(&late, false, "child created while minimized");
    panel.set_visible(true).expect("queue a show");
    service.set_visible(false).expect("queue a hide");
    assert_visibility(&panel, false, "show during minimize");
    host.show(SW_SHOWNOACTIVATE);
    assert!(!unsafe { IsIconic(host.0) }.as_bool());
    assert_visibility(&shell, true, "taskbar restore");
    assert_visibility(&late, true, "late child restored");
    assert_visibility(&panel, true, "queued show restored");
    assert_visibility(&service, false, "queued hide preserved");

    host.show(SW_HIDE);
    assert!(!unsafe { IsWindowVisible(host.0) }.as_bool());
    assert_visibility(&shell, false, "tray hide");
    assert_visibility(&panel, false, "panel hidden with host");
    drop(late);
    let other_host = TestWindow::new();
    panel
        .reparent(other_host.0 .0 as isize)
        .expect("move child to another host");
    host.show(SW_SHOWNOACTIVATE);
    assert_visibility(&shell, true, "tray restore");
    assert_visibility(&service, false, "explicit hide persists");
    assert_visibility(&panel, false, "original host cannot reveal a moved child");
    other_host.show(SW_SHOWNOACTIVATE);
    assert_visibility(&panel, true, "moved child follows its new host");
    drop(panel);
}
