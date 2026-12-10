use std::num::NonZeroIsize;
use windows::{
    core::{w, BOOL},
    Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, ShowWindow, SHOW_WINDOW_CMD, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW,
        },
    },
};
use wry::{
    raw_window_handle::{
        HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
    },
    WebView, WebViewExtWindows,
};

pub struct TestWindow(pub HWND);

impl TestWindow {
    pub fn new() -> Self {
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

    pub fn show(&self, mode: SHOW_WINDOW_CMD) {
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

pub fn assert_visibility(view: &WebView, expected: bool, stage: &str) {
    let mut visible = BOOL::default();
    // Read the actual WebView2 controller. The container's Win32 visible
    // style is deliberately preserved while the host is hidden.
    unsafe { view.controller().IsVisible(&mut visible) }.expect("read WebView2 visibility");
    assert_eq!(visible.as_bool(), expected, "{stage}");
}

pub fn pump_for(duration: std::time::Duration) {
    use std::time::Instant;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };

    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[track_caller]
pub fn await_native<T>(receiver: std::sync::mpsc::Receiver<T>) -> T {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Ok(value) = receiver.try_recv() {
            return value;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "WebView2 callback timed out"
        );
        pump_for(std::time::Duration::from_millis(5));
    }
}

#[track_caller]
pub fn evaluate(view: &WebView, script: &str) -> serde_json::Value {
    let (send, receive) = std::sync::mpsc::channel();
    view.evaluate_script_with_callback(script, move |result| {
        let _ = send.send(result);
    })
    .expect("submit fixture script");
    serde_json::from_str(&await_native(receive)).expect("parse fixture value")
}
