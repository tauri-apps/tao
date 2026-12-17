// Copyright 2014-2021 The winit contributors
// Copyright 2021-2023 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0

mod r#async;
mod cursor;

pub use self::{cursor::*, r#async::*};

use std::ops::{BitAnd, Deref};

use objc2::{
  class,
  runtime::{AnyObject as Object, Bool, Sel},
};
use objc2_app_kit::{NSApp, NSEvent, NSView, NSWindow, NSWindowStyleMask};
use objc2_core_graphics::{
  CGDisplayPixelsHigh, CGDisplayRelease, CGError, CGMainDisplayID,
  CGRestorePermanentDisplayConfiguration,
};
use objc2_foundation::{
  MainThreadMarker, NSAutoreleasePool, NSNotFound, NSPoint, NSRange, NSRect, NSUInteger,
};

use crate::{
  dpi::{LogicalPosition, PhysicalPosition},
  error::ExternalError,
  platform_impl::OsError,
};

// Replace with `!` once stable
#[derive(Debug)]
pub enum Never {}

pub fn has_flag<T>(bitset: T, flag: T) -> bool
where
  T: Copy + PartialEq + BitAnd<T, Output = T>,
{
  bitset & flag == flag
}

pub const EMPTY_RANGE: NSRange = NSRange {
  location: NSNotFound as NSUInteger,
  length: 0,
};

#[derive(Debug, PartialEq)]
pub struct IdRef(*mut Object);

impl IdRef {
  pub fn new(inner: *mut Object) -> IdRef {
    IdRef(inner)
  }

  #[allow(dead_code)]
  pub fn retain(inner: *mut Object) -> IdRef {
    if !inner.is_null() {
      let _: *mut Object = unsafe { msg_send![inner, retain] };
    }
    IdRef(inner)
  }
}

impl Drop for IdRef {
  fn drop(&mut self) {
    if !self.0.is_null() {
      unsafe {
        let _pool = NSAutoreleasePool::new();
        let () = msg_send![self.0, release];
      };
    }
  }
}

impl Deref for IdRef {
  type Target = *mut Object;
  #[allow(clippy::needless_lifetimes)]
  fn deref<'a>(&'a self) -> &'a *mut Object {
    &self.0
  }
}

impl Clone for IdRef {
  fn clone(&self) -> IdRef {
    IdRef::retain(self.0)
  }
}

// For consistency with other platforms, this will...
// 1. translate the bottom-left window corner into the top-left window corner
// 2. translate the coordinate from a bottom-left origin coordinate system to a top-left one
pub fn bottom_left_to_top_left(rect: NSRect) -> f64 {
  CGDisplayPixelsHigh(CGMainDisplayID()) as f64 - (rect.origin.y + rect.size.height)
}

/// Converts from tao screen-coordinates to macOS screen-coordinates.
/// Tao: top-left is (0, 0) and y increasing downwards
/// macOS: bottom-left is (0, 0) and y increasing upwards
pub fn window_position(position: LogicalPosition<f64>) -> NSPoint {
  NSPoint::new(
    position.x,
    CGDisplayPixelsHigh(CGMainDisplayID()) as f64 - position.y,
  )
}

pub fn cursor_position() -> Result<PhysicalPosition<f64>, ExternalError> {
  let point = NSEvent::mouseLocation();
  let y = CGDisplayPixelsHigh(CGMainDisplayID()) as f64 - point.y;
  let point = LogicalPosition::new(point.x, y);
  Ok(point.to_physical(super::monitor::primary_monitor().scale_factor()))
}

pub unsafe fn create_input_context(view: &NSView) -> IdRef {
  let input_context: *mut Object = msg_send![class!(NSTextInputContext), alloc];
  let input_context: *mut Object = msg_send![input_context, initWithClient: view];
  IdRef::new(input_context)
}

#[allow(dead_code)]
pub unsafe fn open_emoji_picker() {
  // SAFETY: TODO
  let mtm = unsafe { MainThreadMarker::new_unchecked() };
  NSApp(mtm).orderFrontCharacterPalette(None);
}

pub extern "C-unwind" fn yes(_: &Object, _: Sel) -> Bool {
  Bool::new(true)
}

pub unsafe fn toggle_style_mask(
  window: &NSWindow,
  view: &NSView,
  mask: NSWindowStyleMask,
  on: bool,
) {
  let current_style_mask = window.styleMask();
  if on {
    set_style_mask(window, view, current_style_mask | mask);
  } else {
    set_style_mask(window, view, current_style_mask & (!mask));
  }
}

/// Sets the style mask of the window and keeps the keyboard focus.
///
/// A change of the style mask can make the window its own first responder.
/// If we don't fix this, key handling will break. Therefore, never call
/// `setStyleMask` directly!
///
/// The function gives the first responder back to the view that had it before
/// the change, if that view is still in the window. This can be a child view,
/// for example a webview. If no such view had it, the function makes `view`
/// the first responder.
pub unsafe fn set_style_mask(window: &NSWindow, view: &NSView, mask: NSWindowStyleMask) {
  let previous_responder = window.firstResponder();
  window.setStyleMask(mask);

  let previous_view = previous_responder
    .as_deref()
    .and_then(|responder| responder.downcast_ref::<NSView>())
    .filter(|previous_view| {
      previous_view
        .window()
        .is_some_and(|previous_window| std::ptr::eq(&*previous_window, window))
    });
  window.makeFirstResponder(Some(previous_view.unwrap_or(view)));
}

// Window operations and delegate callbacks run on the main thread.
pub fn is_main_thread() -> bool {
  MainThreadMarker::new().is_some()
}

pub unsafe fn restore_display_mode(ns_screen: u32) {
  CGRestorePermanentDisplayConfiguration();
  assert_eq!(CGDisplayRelease(ns_screen), CGError::Success);
}

#[track_caller]
pub(crate) fn cgerr(err: CGError) -> Result<(), ExternalError> {
  if err == CGError::Success {
    Ok(())
  } else {
    Err(ExternalError::Os(os_error!(OsError::CGError(err))))
  }
}
