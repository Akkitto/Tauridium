//! Keep WebView2 controller visibility in step with the top-level window.
use std::{
  cell::{Cell, RefCell},
  collections::HashMap,
};

use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller;
use windows::Win32::{
  Foundation::{HWND, LPARAM, LRESULT, WPARAM},
  UI::{
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
    WindowsAndMessaging::{
      GetAncestor, GetWindowLongW, IsIconic, IsWindowVisible, GA_ROOT, GWL_STYLE, WM_NCDESTROY,
      WM_SHOWWINDOW, WM_SIZE, WM_WINDOWPOSCHANGED, WS_VISIBLE,
    },
  },
};

// A subclass is identified by its procedure and ID on each HWND.
const SUBCLASS_ID: usize = 0;

struct Host {
  presented: Option<bool>,
  controllers: HashMap<usize, ICoreWebView2Controller>,
}

thread_local! {
  // The HWNDs, COM controllers and subclass callbacks belong to this UI thread.
  static HOSTS: RefCell<HashMap<usize, Host>> = RefCell::new(HashMap::new());
}

fn presented(root: HWND) -> bool {
  // SAFETY: These accessors query the current state of a Win32 window.
  unsafe { IsWindowVisible(root).as_bool() && !IsIconic(root).as_bool() }
}

fn update_host(root: HWND) {
  let key = root.0 as usize;
  let is_presented = presented(root);
  let children = HOSTS.with_borrow_mut(|hosts| {
    let host = hosts.get_mut(&key)?;
    if host.presented == Some(is_presented) {
      return None;
    }
    host.presented = Some(is_presented);
    Some(host.controllers.keys().copied().collect::<Vec<_>>())
  });
  let Some(children) = children else { return };

  let mut retry = false;
  for child in children {
    let controller = HOSTS.with_borrow(|hosts| hosts.get(&key)?.controllers.get(&child).cloned());
    if let Some(controller) = controller {
      // Hiding the controller preserves its container's WS_VISIBLE style.
      // Query live state after any reentrant messages and release the registry
      // borrow before calling the controller on its owning thread.
      let visible = presented(root) && unsafe { IsWindowVisible(HWND(child as _)).as_bool() };
      if let Err(error) = unsafe { controller.SetIsVisible(visible) } {
        retry = true;
        eprintln!("Unable to apply WebView2 host visibility: {error}");
      }
    }
  }
  if retry {
    // Try again on the next host message without scheduling idle polling.
    HOSTS.with_borrow_mut(|hosts| {
      if let Some(host) = hosts.get_mut(&key) {
        if host.presented == Some(is_presented) {
          host.presented = None;
        }
      }
    });
  }
}

unsafe extern "system" fn host_subclass(
  hwnd: HWND,
  message: u32,
  wparam: WPARAM,
  lparam: LPARAM,
  _: usize,
  _: usize,
) -> LRESULT {
  if message == WM_NCDESTROY {
    let _ = RemoveWindowSubclass(hwnd, Some(host_subclass), SUBCLASS_ID);
    let removed = HOSTS.with_borrow_mut(|hosts| hosts.remove(&(hwnd.0 as usize)));
    drop(removed);
  }
  let result = DefSubclassProc(hwnd, message, wparam, lparam);
  // WM_WINDOWPOSCHANGED also covers transitions which omit WM_SHOWWINDOW.
  // Read the HWND's current show state after delivering the native message.
  if matches!(message, WM_WINDOWPOSCHANGED | WM_SHOWWINDOW | WM_SIZE) {
    update_host(hwnd);
  }
  result
}

pub(super) struct Visibility {
  child: HWND,
  root: Cell<Option<HWND>>,
}

impl Visibility {
  pub(super) fn new(parent: HWND, child: HWND, controller: &ICoreWebView2Controller) -> Self {
    let visibility = Self {
      child,
      root: Cell::new(None),
    };
    visibility.attach(parent, controller);
    visibility
  }

  fn attach(&self, parent: HWND, controller: &ICoreWebView2Controller) {
    // SAFETY: Construction and reparenting happen on the window's thread.
    let root = unsafe { GetAncestor(parent, GA_ROOT) };
    if root.0.is_null() {
      return;
    }
    let key = root.0 as usize;
    if !HOSTS.with_borrow(|hosts| hosts.contains_key(&key)) {
      // Preserve Wry's direct visibility behavior if the restore hook fails.
      if !unsafe { SetWindowSubclass(root, Some(host_subclass), SUBCLASS_ID, 0) }.as_bool() {
        eprintln!("Unable to observe WebView2 host visibility");
        return;
      }
      HOSTS.with_borrow_mut(|hosts| {
        hosts.insert(
          key,
          Host {
            presented: Some(presented(root)),
            controllers: HashMap::new(),
          },
        );
      });
    }
    let previous = HOSTS.with_borrow_mut(|hosts| {
      hosts
        .get_mut(&key)?
        .controllers
        .insert(self.child.0 as usize, controller.clone())
    });
    drop(previous);
    self.root.set(Some(root));
  }

  pub(super) fn detach(&self) {
    if let Some(root) = self.root.take() {
      let removed = HOSTS.with_borrow_mut(|hosts| {
        hosts
          .get_mut(&(root.0 as usize))?
          .controllers
          .remove(&(self.child.0 as usize))
      });
      drop(removed);
    }
  }

  pub(super) fn effective(&self, requested: bool) -> bool {
    requested && self.root.get().map_or(true, presented)
  }

  pub(super) fn reparent(
    &self,
    parent: HWND,
    controller: &ICoreWebView2Controller,
  ) -> crate::Result<()> {
    self.detach();
    self.attach(parent, controller);
    // The child's own style records intent even under a hidden HWND.
    let requested = unsafe { GetWindowLongW(self.child, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0 };
    unsafe { controller.SetIsVisible(self.effective(requested))? };
    Ok(())
  }
}

impl Drop for Visibility {
  fn drop(&mut self) {
    self.detach();
  }
}
