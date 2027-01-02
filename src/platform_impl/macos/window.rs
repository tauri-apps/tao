// Copyright 2014-2021 The winit contributors
// Copyright 2021-2023 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0

use super::{
  event_loop::EventLoopWindowTarget, monitor::MonitorHandle, window_delegate::WindowDelegate,
};
use crate::{
  dpi::{PhysicalPosition, PhysicalSize, Position, Size},
  error::{ExternalError, NotSupportedError, OsError as RootOsError},
  icon::Icon,
  monitor::MonitorHandle as RootMonitorHandle,
  platform::macos::WindowExtMacOS,
  window::{
    CursorIcon, Fullscreen, ProgressBarState, ResizeDirection, Theme, UserAttentionType,
    WindowAttributes, WindowSizeConstraints,
  },
};
use dispatch2::MainThreadBound;
use objc2::{
  define_class, msg_send,
  rc::{autoreleasepool, Retained},
  runtime::AnyObject,
  DefinedClass, MainThreadOnly,
};
use objc2_app_kit::{
  NSEvent, NSEventType, NSResponder, NSWindow, NSWindowButton, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSObject, NSPoint, NSRect, NSSize};
use std::{cell::Cell, collections::VecDeque, os::raw::c_void};

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(pub usize);

impl Id {
  pub unsafe fn dummy() -> Self {
    Id(0)
  }
}

// Convert the `NSWindow` associated with a window to a usize to use as a unique identifier
// for the window.
pub fn get_window_id(window_cocoa_id: &NSWindow) -> Id {
  Id(window_cocoa_id as *const NSWindow as _)
}

const RECT_EPSILON: f64 = 0.01;

fn rects_approx_eq(a: NSRect, b: NSRect) -> bool {
  (a.origin.x - b.origin.x).abs() <= RECT_EPSILON
    && (a.origin.y - b.origin.y).abs() <= RECT_EPSILON
    && (a.size.width - b.size.width).abs() <= RECT_EPSILON
    && (a.size.height - b.size.height).abs() <= RECT_EPSILON
}

fn sanitize_top_inset(inset: f64, frame_height: f64) -> Option<f64> {
  if inset.is_finite() && inset >= 0.0 && inset <= frame_height {
    Some(inset)
  } else {
    None
  }
}

fn fallback_titlebar_height(
  frame: NSRect,
  style_mask: NSWindowStyleMask,
  mtm: MainThreadMarker,
) -> f64 {
  let base_mask =
    style_mask & !(NSWindowStyleMask::FullScreen | NSWindowStyleMask::FullSizeContentView);
  let content_rect = NSWindow::contentRectForFrameRect_styleMask(frame, base_mask, mtm);
  (frame.size.height - content_rect.size.height).max(0.0)
}

fn has_visible_toolbar(window: &NSWindow) -> bool {
  // SAFETY: `-[NSWindow toolbar]` is in `NoneFamily` and returns a nullable
  // `NSToolbar*`, which `objc2` retains safely into `Option<Retained<AnyObject>>`
  // (`nil` -> `None`). `-[NSToolbar isVisible]` returns `BOOL` (`bool`).
  // `AnyObject` avoids enabling `objc2-app-kit`'s `NSToolbar` feature.
  unsafe {
    let toolbar: Option<Retained<AnyObject>> = msg_send![window, toolbar];
    toolbar.is_some_and(|toolbar| msg_send![&toolbar, isVisible])
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct FullscreenTransition {
  pub(super) entering: bool,
  pub(super) start_frame: NSRect,
  pub(super) windowed_top_inset: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ContentLayoutInput {
  pub(super) transition: Option<FullscreenTransition>,
  pub(super) frame: NSRect,
  pub(super) super_rect: NSRect,
  pub(super) style_has_fullsize_content_view: bool,
  pub(super) style_has_fullscreen: bool,
  pub(super) style_has_titled: bool,
}

pub(super) fn resolve_content_layout_rect(
  input: ContentLayoutInput,
  fallback_titlebar_height: impl FnOnce() -> f64,
  has_visible_toolbar: impl FnOnce() -> bool,
) -> NSRect {
  let Some(transition) = input.transition else {
    return input.super_rect;
  };
  if !input.style_has_fullsize_content_view {
    return input.super_rect;
  }

  let same_as_start = rects_approx_eq(input.frame, transition.start_frame);
  let is_expected_direction = input.style_has_fullscreen == transition.entering;
  if is_expected_direction && same_as_start {
    // Before AppKit resizes the window, `FullScreen` may already be toggled
    // while `frame` is still `start_frame`. Preserve `super_rect` in that
    // pre-resize moment. Limitation: if the pre-transition frame already equals
    // the fullscreen frame (e.g. a screen-sized window on a non-notched display
    // with auto-hidden menu bar/dock), those states are indistinguishable from
    // `(frame, style_mask)` alone, so the override stays inactive.
    return input.super_rect;
  }

  if !is_expected_direction && !same_as_start {
    // Rollback (e.g. macOS aborting a failed enter/exit transition) before
    // `frame` reverts to `start_frame`: only step in when AppKit's rect is
    // clearly stale for the current frame.
    let clearly_stale = input.super_rect.origin.x.abs() > RECT_EPSILON
      || input.super_rect.origin.y.abs() > RECT_EPSILON
      || (input.super_rect.size.width - input.frame.size.width).abs() > RECT_EPSILON
      || input.super_rect.size.height > input.frame.size.height + RECT_EPSILON;
    if !clearly_stale {
      return input.super_rect;
    }
  }

  // Note: when `!is_expected_direction && same_as_start`, both style mask and
  // frame are back at `start_frame`, so any mismatch against `destination`
  // (including screen-wide rollbacks where `super_rect.height <= frame.height`
  // or un-inset `super_rect`) is overridden while valid rects pass through.
  let top_inset =
    if !input.style_has_titled || (input.style_has_fullscreen && !has_visible_toolbar()) {
      0.0
    } else {
      transition
        .windowed_top_inset
        .unwrap_or_else(fallback_titlebar_height)
    };
  let height = (input.frame.size.height - top_inset).max(0.0);
  let destination = NSRect::new(
    NSPoint::new(0.0, 0.0),
    NSSize::new(input.frame.size.width, height),
  );

  if rects_approx_eq(input.super_rect, destination) {
    input.super_rect
  } else {
    destination
  }
}

#[derive(Debug)]
pub(super) struct WindowState {
  pub(super) focusable: Cell<bool>,
  pub(super) maximizable: Cell<bool>,
  pub(super) fullscreen_transition: Cell<Option<FullscreenTransition>>,
  pub(super) saved_windowed_top_inset: Cell<Option<f64>>,
}

define_class!(
  #[unsafe(super(NSWindow, NSResponder, NSObject))]
  #[thread_kind = MainThreadOnly]
  #[name = "TaoWindow"]
  #[ivars = WindowState]
  #[derive(Debug)]
  pub(super) struct TaoWindow;

  impl TaoWindow {
    #[unsafe(method(setStyleMask:))]
    fn set_style_mask(&self, mask: NSWindowStyleMask) {
      unsafe {
        let _: () = msg_send![super(self), setStyleMask: mask];
        if let Some(button) = self.standardWindowButton(NSWindowButton::ZoomButton) {
          button.setEnabled(self.ivars().maximizable.get());
        }
      }
    }

    #[unsafe(method(canBecomeMainWindow))]
    fn can_become_main_window(&self) -> bool {
      self.ivars().focusable.get()
    }

    #[unsafe(method(canBecomeKeyWindow))]
    fn can_become_key_window(&self) -> bool {
      self.ivars().focusable.get()
    }

    #[unsafe(method(contentLayoutRect))]
    fn content_layout_rect(&self) -> NSRect {
      let super_rect: NSRect = unsafe { msg_send![super(self), contentLayoutRect] };
      let Some(transition) = self.ivars().fullscreen_transition.get() else {
        return super_rect;
      };
      let style_mask = self.styleMask();
      if !style_mask.contains(NSWindowStyleMask::FullSizeContentView) {
        return super_rect;
      }
      let frame = self.frame();
      let mtm = MainThreadMarker::from(self);
      let is_fullscreen = style_mask.contains(NSWindowStyleMask::FullScreen);
      let is_titled = style_mask.contains(NSWindowStyleMask::Titled);
      resolve_content_layout_rect(
        ContentLayoutInput {
          transition: Some(transition),
          frame,
          super_rect,
          style_has_fullsize_content_view: true,
          style_has_fullscreen: is_fullscreen,
          style_has_titled: is_titled,
        },
        || fallback_titlebar_height(frame, style_mask, mtm),
        || has_visible_toolbar(self),
      )
    }

    #[unsafe(method(sendEvent:))]
    fn send_event(&self, event: &NSEvent) {
      unsafe {
        if event.r#type() == NSEventType::LeftMouseDown {
          // When WKWebView is set on NSWindow, movable_by_window_background
          // requires explicitly starting the window drag on a left mouse down.
          if self.isMovableByWindowBackground() {
            self.performWindowDragWithEvent(event);
          }
        }
        let _: () = msg_send![super(self), sendEvent: event];
      }
    }
  }
);

impl TaoWindow {
  pub(super) fn begin_fullscreen_transition(&self, entering: bool) {
    let frame = self.frame();
    let windowed_top_inset = if entering {
      let style_mask = self.styleMask();
      let inset = if style_mask.contains(NSWindowStyleMask::Titled) {
        let super_rect: NSRect = unsafe { msg_send![super(self), contentLayoutRect] };
        sanitize_top_inset(
          frame.size.height - super_rect.size.height,
          frame.size.height,
        )
      } else {
        Some(0.0)
      };
      self.ivars().saved_windowed_top_inset.set(inset);
      inset
    } else {
      self.ivars().saved_windowed_top_inset.get()
    };
    self
      .ivars()
      .fullscreen_transition
      .set(Some(FullscreenTransition {
        entering,
        start_frame: frame,
        windowed_top_inset,
      }));
  }

  pub(super) fn end_fullscreen_transition(&self, clear_saved_inset: bool) {
    self.ivars().fullscreen_transition.set(None);
    if clear_saved_inset {
      self.ivars().saved_windowed_top_inset.set(None);
    }
  }
}

pub struct Window {
  delegate: MainThreadBound<Retained<WindowDelegate>>,
}

impl Window {
  pub fn new<T: 'static>(
    _window_target: &EventLoopWindowTarget<T>,
    attributes: WindowAttributes,
    pl_attribs: super::PlatformSpecificWindowBuilderAttributes,
  ) -> Result<Self, RootOsError> {
    let mtm =
      MainThreadMarker::new().expect("Windows can only be created on the main thread on macOS");
    let delegate = autoreleasepool(|_| WindowDelegate::new(attributes, pl_attribs, mtm))?;
    Ok(Self {
      delegate: MainThreadBound::new(delegate, mtm),
    })
  }

  pub fn id(&self) -> Id {
    self.delegate.get_on_main(|delegate| delegate.id())
  }

  pub fn set_title(&self, title: &str) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_title(title))
  }

  pub fn title(&self) -> String {
    self.delegate.get_on_main(|delegate| delegate.title())
  }

  pub fn set_visible(&self, visible: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_visible(visible))
  }

  pub fn set_focus(&self) {
    self.delegate.get_on_main(|delegate| delegate.set_focus())
  }

  #[inline]
  pub fn set_focusable(&self, focusable: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_focusable(focusable))
  }

  #[inline]
  pub fn is_focused(&self) -> bool {
    self.delegate.get_on_main(|delegate| delegate.is_focused())
  }

  pub fn request_redraw(&self) {
    self
      .delegate
      .get_on_main(|delegate| delegate.request_redraw())
  }

  pub fn outer_position(&self) -> Result<PhysicalPosition<i32>, NotSupportedError> {
    self
      .delegate
      .get_on_main(|delegate| delegate.outer_position())
  }

  pub fn inner_position(&self) -> Result<PhysicalPosition<i32>, NotSupportedError> {
    self
      .delegate
      .get_on_main(|delegate| delegate.inner_position())
  }

  pub fn set_outer_position(&self, position: Position) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_outer_position(position))
  }

  #[inline]
  pub fn inner_size(&self) -> PhysicalSize<u32> {
    self.delegate.get_on_main(|delegate| delegate.inner_size())
  }

  #[inline]
  pub fn outer_size(&self) -> PhysicalSize<u32> {
    self.delegate.get_on_main(|delegate| delegate.outer_size())
  }

  #[inline]
  pub fn set_inner_size(&self, size: Size) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_inner_size(size))
  }

  pub fn set_min_inner_size(&self, dimensions: Option<Size>) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_min_inner_size(dimensions))
  }

  pub fn set_max_inner_size(&self, dimensions: Option<Size>) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_max_inner_size(dimensions))
  }

  pub fn set_inner_size_constraints(&self, constraints: WindowSizeConstraints) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_inner_size_constraints(constraints))
  }

  #[inline]
  pub fn set_resizable(&self, resizable: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_resizable(resizable))
  }

  #[inline]
  pub fn set_minimizable(&self, minimizable: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_minimizable(minimizable))
  }

  #[inline]
  pub fn set_maximizable(&self, maximizable: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_maximizable(maximizable))
  }

  #[inline]
  pub fn set_closable(&self, closable: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_closable(closable))
  }

  pub fn set_cursor_icon(&self, cursor: CursorIcon) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_cursor_icon(cursor))
  }

  #[inline]
  pub fn set_cursor_grab(&self, grab: bool) -> Result<(), ExternalError> {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_cursor_grab(grab))
  }

  #[inline]
  pub fn set_cursor_visible(&self, visible: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_cursor_visible(visible))
  }

  #[inline]
  pub fn cursor_position(&self) -> Result<PhysicalPosition<f64>, ExternalError> {
    self
      .delegate
      .get_on_main(|delegate| delegate.cursor_position())
  }

  #[inline]
  pub fn scale_factor(&self) -> f64 {
    self
      .delegate
      .get_on_main(|delegate| delegate.scale_factor())
  }

  #[inline]
  pub fn set_cursor_position(&self, cursor_position: Position) -> Result<(), ExternalError> {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_cursor_position(cursor_position))
  }

  #[inline]
  pub fn set_background_color(&self, color: Option<crate::window::RGBA>) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_background_color(color))
  }

  #[inline]
  pub fn drag_window(&self) -> Result<(), ExternalError> {
    self.delegate.get_on_main(|delegate| delegate.drag_window())
  }

  pub fn drag_resize_window(&self, _direction: ResizeDirection) -> Result<(), ExternalError> {
    self
      .delegate
      .get_on_main(|delegate| delegate.drag_resize_window(_direction))
  }

  #[inline]
  pub fn set_ignore_cursor_events(&self, ignore: bool) -> Result<(), ExternalError> {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_ignore_cursor_events(ignore))
  }

  #[inline]
  pub fn set_minimized(&self, minimized: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_minimized(minimized))
  }

  #[inline]
  pub fn set_maximized(&self, maximized: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_maximized(maximized))
  }

  #[inline]
  pub fn fullscreen(&self) -> Option<Fullscreen> {
    self.delegate.get_on_main(|delegate| delegate.fullscreen())
  }

  #[inline]
  pub fn is_visible(&self) -> bool {
    self.delegate.get_on_main(|delegate| delegate.is_visible())
  }

  #[inline]
  pub fn is_always_on_top(&self) -> bool {
    self
      .delegate
      .get_on_main(|delegate| delegate.is_always_on_top())
  }

  #[inline]
  pub fn is_maximized(&self) -> bool {
    self
      .delegate
      .get_on_main(|delegate| delegate.is_maximized())
  }

  #[inline]
  pub fn is_minimized(&self) -> bool {
    self
      .delegate
      .get_on_main(|delegate| delegate.is_minimized())
  }

  #[inline]
  pub fn is_resizable(&self) -> bool {
    self
      .delegate
      .get_on_main(|delegate| delegate.is_resizable())
  }

  #[inline]
  pub fn is_minimizable(&self) -> bool {
    self
      .delegate
      .get_on_main(|delegate| delegate.is_minimizable())
  }

  #[inline]
  pub fn is_maximizable(&self) -> bool {
    self
      .delegate
      .get_on_main(|delegate| delegate.is_maximizable())
  }

  #[inline]
  pub fn is_closable(&self) -> bool {
    self.delegate.get_on_main(|delegate| delegate.is_closable())
  }

  #[inline]
  pub fn is_decorated(&self) -> bool {
    self
      .delegate
      .get_on_main(|delegate| delegate.is_decorated())
  }

  #[inline]
  pub fn set_fullscreen(&self, fullscreen: Option<Fullscreen>) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_fullscreen(fullscreen))
  }

  #[inline]
  pub fn set_decorations(&self, decorations: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_decorations(decorations))
  }

  #[inline]
  pub fn set_always_on_bottom(&self, always_on_bottom: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_always_on_bottom(always_on_bottom))
  }

  #[inline]
  pub fn set_always_on_top(&self, always_on_top: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_always_on_top(always_on_top))
  }

  #[inline]
  pub fn set_window_icon(&self, _icon: Option<Icon>) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_window_icon(_icon))
  }

  #[inline]
  pub fn set_ime_position(&self, spot: Position) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_ime_position(spot))
  }

  #[inline]
  pub fn request_user_attention(&self, request_type: Option<UserAttentionType>) {
    self
      .delegate
      .get_on_main(|delegate| delegate.request_user_attention(request_type))
  }

  #[inline]
  pub fn current_monitor(&self) -> Option<RootMonitorHandle> {
    self
      .delegate
      .get_on_main(|delegate| delegate.current_monitor())
  }

  #[inline]
  pub fn monitor_from_point(&self, x: f64, y: f64) -> Option<RootMonitorHandle> {
    self
      .delegate
      .get_on_main(|delegate| delegate.monitor_from_point(x, y))
  }

  #[inline]
  pub fn available_monitors(&self) -> VecDeque<MonitorHandle> {
    self
      .delegate
      .get_on_main(|delegate| delegate.available_monitors())
  }

  #[inline]
  pub fn primary_monitor(&self) -> Option<RootMonitorHandle> {
    self
      .delegate
      .get_on_main(|delegate| delegate.primary_monitor())
  }

  #[cfg(feature = "rwh_04")]
  #[inline]
  pub fn raw_window_handle_rwh_04(&self) -> rwh_04::RawWindowHandle {
    let mut window_handle = rwh_04::AppKitHandle::empty();
    window_handle.ns_window = self.ns_window();
    window_handle.ns_view = self.ns_view();
    rwh_04::RawWindowHandle::AppKit(window_handle)
  }

  #[cfg(feature = "rwh_05")]
  #[inline]
  pub fn raw_window_handle_rwh_05(&self) -> rwh_05::RawWindowHandle {
    let mut window_handle = rwh_05::AppKitWindowHandle::empty();
    window_handle.ns_window = self.ns_window();
    window_handle.ns_view = self.ns_view();
    rwh_05::RawWindowHandle::AppKit(window_handle)
  }

  #[cfg(feature = "rwh_05")]
  #[inline]
  pub fn raw_display_handle_rwh_05(&self) -> rwh_05::RawDisplayHandle {
    rwh_05::RawDisplayHandle::AppKit(rwh_05::AppKitDisplayHandle::empty())
  }

  #[cfg(feature = "rwh_06")]
  #[inline]
  pub fn raw_window_handle_rwh_06(&self) -> Result<rwh_06::RawWindowHandle, rwh_06::HandleError> {
    if let Some(mtm) = MainThreadMarker::new() {
      Ok(self.delegate.get(mtm).raw_window_handle_rwh_06())
    } else {
      Err(rwh_06::HandleError::Unavailable)
    }
  }

  #[cfg(feature = "rwh_06")]
  #[inline]
  pub fn raw_display_handle_rwh_06(&self) -> Result<rwh_06::RawDisplayHandle, rwh_06::HandleError> {
    Ok(rwh_06::RawDisplayHandle::AppKit(
      rwh_06::AppKitDisplayHandle::new(),
    ))
  }

  #[inline]
  pub fn theme(&self) -> Theme {
    self.delegate.get_on_main(|delegate| delegate.theme())
  }

  pub fn set_theme(&self, theme: Option<Theme>) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_theme(theme))
  }

  pub fn set_content_protection(&self, enabled: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_content_protection(enabled))
  }

  pub fn set_visible_on_all_workspaces(&self, visible: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_visible_on_all_workspaces(visible))
  }

  pub fn set_progress_bar(&self, progress: ProgressBarState) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_progress_bar(progress))
  }

  pub fn set_badge_label(&self, label: Option<String>) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_badge_label(label))
  }
}

impl WindowExtMacOS for Window {
  #[inline]
  fn ns_window(&self) -> *mut c_void {
    self
      .delegate
      .get_on_main(|delegate| delegate.ns_window() as usize) as *mut c_void
  }

  #[inline]
  fn ns_view(&self) -> *mut c_void {
    self
      .delegate
      .get_on_main(|delegate| delegate.ns_view() as usize) as *mut c_void
  }

  #[inline]
  fn simple_fullscreen(&self) -> bool {
    self
      .delegate
      .get_on_main(|delegate| delegate.simple_fullscreen())
  }

  #[inline]
  fn set_simple_fullscreen(&self, fullscreen: bool) -> bool {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_simple_fullscreen(fullscreen))
  }

  #[inline]
  fn has_shadow(&self) -> bool {
    self.delegate.get_on_main(|delegate| delegate.has_shadow())
  }

  #[inline]
  fn set_has_shadow(&self, has_shadow: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_has_shadow(has_shadow))
  }

  #[inline]
  fn set_traffic_light_inset<P: Into<Position>>(&self, position: P) {
    let position: Position = position.into();
    self
      .delegate
      .get_on_main(|delegate| delegate.set_traffic_light_inset(position))
  }

  #[inline]
  fn set_is_document_edited(&self, edited: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_is_document_edited(edited))
  }

  #[inline]
  fn is_document_edited(&self) -> bool {
    self
      .delegate
      .get_on_main(|delegate| delegate.is_document_edited())
  }

  #[inline]
  fn set_allows_automatic_window_tabbing(&self, enabled: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_allows_automatic_window_tabbing(enabled))
  }

  #[inline]
  fn allows_automatic_window_tabbing(&self) -> bool {
    self
      .delegate
      .get_on_main(|delegate| delegate.allows_automatic_window_tabbing())
  }

  #[inline]
  fn set_tabbing_identifier(&self, identifier: &str) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_tabbing_identifier(identifier))
  }

  #[inline]
  fn tabbing_identifier(&self) -> String {
    self
      .delegate
      .get_on_main(|delegate| delegate.tabbing_identifier())
  }

  #[inline]
  fn set_fullsize_content_view(&self, fullsize: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_fullsize_content_view(fullsize))
  }

  #[inline]
  fn set_titlebar_transparent(&self, transparent: bool) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_titlebar_transparent(transparent))
  }

  fn set_badge_label(&self, label: Option<String>) {
    self
      .delegate
      .get_on_main(|delegate| delegate.set_badge_label(label))
  }
}

impl Drop for Window {
  fn drop(&mut self) {
    self
      .delegate
      .get_on_main(|delegate| autoreleasepool(|_| delegate.close()));
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
  }

  fn input(
    transition: Option<FullscreenTransition>,
    frame: NSRect,
    super_rect: NSRect,
    style_has_fullsize_content_view: bool,
    style_has_fullscreen: bool,
    style_has_titled: bool,
  ) -> ContentLayoutInput {
    ContentLayoutInput {
      transition,
      frame,
      super_rect,
      style_has_fullsize_content_view,
      style_has_fullscreen,
      style_has_titled,
    }
  }

  #[test]
  fn returns_super_rect_outside_fullscreen_transition() {
    let frame = rect(256.0, 186.0, 1000.0, 700.0);
    let super_rect = rect(0.0, 0.0, 1000.0, 668.0);
    assert_eq!(
      resolve_content_layout_rect(
        input(None, frame, super_rect, true, false, true),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      super_rect
    );
  }

  #[test]
  fn fixes_stale_rect_when_entering_fullscreen_macos_27() {
    // Measured on macOS 27.3.1 (1512x982 built-in display with notch, fullscreen height 949).
    let start = rect(256.0, 186.0, 1000.0, 700.0);
    let transition = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: Some(32.0),
    };
    let fs_frame = rect(0.0, 0.0, 1512.0, 949.0);
    let stale_super = rect(0.0, 0.0, 1000.0, 700.0);
    assert_eq!(
      resolve_content_layout_rect(
        input(Some(transition), fs_frame, stale_super, true, true, true),
        || panic!("fallback should not be evaluated"),
        || false,
      ),
      rect(0.0, 0.0, 1512.0, 949.0)
    );
  }

  #[test]
  fn fixes_stale_rect_when_exiting_fullscreen_macos_15_and_27() {
    let fs_frame = rect(0.0, 0.0, 1512.0, 949.0);
    let windowed_frame = rect(256.0, 186.0, 1000.0, 700.0);
    let stale_super = rect(0.0, 0.0, 1512.0, 917.0);

    // macOS 27 (32 pt titlebar)
    let transition_27 = FullscreenTransition {
      entering: false,
      start_frame: fs_frame,
      windowed_top_inset: Some(32.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(transition_27),
          windowed_frame,
          stale_super,
          true,
          false,
          true
        ),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      rect(0.0, 0.0, 1000.0, 668.0)
    );

    // macOS 15 (28 pt titlebar via fallback)
    let transition_15 = FullscreenTransition {
      entering: false,
      start_frame: rect(0.0, 0.0, 1470.0, 919.0),
      windowed_top_inset: None,
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(transition_15),
          rect(135.0, 104.0, 1200.0, 801.0),
          rect(0.0, 0.0, 1470.0, 891.0),
          true,
          false,
          true,
        ),
        || 28.0,
        || panic!("toolbar check should not be evaluated"),
      ),
      rect(0.0, 0.0, 1200.0, 773.0)
    );
  }

  #[test]
  fn preserves_pre_resize_rect_when_frame_has_not_changed_yet() {
    let start = rect(256.0, 186.0, 1000.0, 700.0);
    let enter = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: Some(32.0),
    };
    // FullScreen bit flipped before window frame resized.
    let pre_resize_super = rect(0.0, 0.0, 1000.0, 668.0);
    assert_eq!(
      resolve_content_layout_rect(
        input(Some(enter), start, pre_resize_super, true, true, true),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      pre_resize_super
    );
  }

  #[test]
  fn fixes_stale_rect_during_failed_enter_rollback() {
    // Observed on macOS 27.3.1 when native fullscreen entry is aborted:
    // entering=true, fullScreen bit cleared back to false, frame back at start,
    // yet super.contentLayoutRect is still the fullscreen-sized (1512x917) rect.
    let start = rect(256.0, 186.0, 1000.0, 700.0);
    let enter = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: Some(32.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(enter),
          start,
          rect(0.0, 0.0, 1512.0, 917.0),
          true,
          false,
          true
        ),
        || 32.0,
        || false,
      ),
      rect(0.0, 0.0, 1000.0, 668.0)
    );
  }

  #[test]
  fn fixes_failed_enter_rollback_tall_screen_wide_and_uninset_rect() {
    // Tall screen-wide window where buggy fullscreen super_rect height (917)
    // is <= windowed frame height (944), so height-overflow alone would miss it.
    let tall_start = rect(0.0, 0.0, 1512.0, 944.0);
    let enter_tall = FullscreenTransition {
      entering: true,
      start_frame: tall_start,
      windowed_top_inset: Some(32.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(enter_tall),
          tall_start,
          rect(0.0, 0.0, 1512.0, 917.0),
          true,
          false,
          true,
        ),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      rect(0.0, 0.0, 1512.0, 912.0)
    );

    // Failed enter rollback where super_rect matches frame size (missing top inset).
    let start = rect(256.0, 186.0, 1000.0, 700.0);
    let enter = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: Some(32.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(enter),
          start,
          rect(0.0, 0.0, 1000.0, 700.0),
          true,
          false,
          true,
        ),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      rect(0.0, 0.0, 1000.0, 668.0)
    );
  }

  #[test]
  fn fixes_failed_exit_rollback_at_start_frame() {
    // Aborted exit on a screen-wide window: entering=false, FullScreen still set,
    // frame reverted to start_frame (1512x949), stale windowed super_rect (1512x917).
    let fs_frame = rect(0.0, 0.0, 1512.0, 949.0);
    let exit = FullscreenTransition {
      entering: false,
      start_frame: fs_frame,
      windowed_top_inset: Some(32.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(exit),
          fs_frame,
          rect(0.0, 0.0, 1512.0, 917.0),
          true,
          true,
          true,
        ),
        || panic!("fallback should not be evaluated"),
        || false,
      ),
      rect(0.0, 0.0, 1512.0, 949.0)
    );
  }

  #[test]
  fn preserves_settled_rect_during_rollback_before_frame_shrinks() {
    let start = rect(256.0, 186.0, 1000.0, 700.0);
    let enter = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: Some(32.0),
    };
    let fs_frame = rect(0.0, 0.0, 1512.0, 949.0);
    let fs_super = rect(0.0, 0.0, 1512.0, 949.0);
    assert_eq!(
      resolve_content_layout_rect(
        input(Some(enter), fs_frame, fs_super, true, false, true),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      fs_super
    );
  }

  #[test]
  fn handles_frame_resized_before_fullscreen_bit_flips() {
    let start = rect(256.0, 186.0, 1000.0, 700.0);
    let fs_frame = rect(0.0, 0.0, 1512.0, 949.0);

    // Enter: frame already resized to 1512x949 while FullScreen bit is still false.
    let enter = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: Some(32.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(enter),
          fs_frame,
          rect(0.0, 0.0, 1000.0, 668.0),
          true,
          false,
          true,
        ),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      rect(0.0, 0.0, 1512.0, 917.0)
    );

    // Exit: frame already shrunk to 1000x700 while FullScreen bit is still true.
    let exit = FullscreenTransition {
      entering: false,
      start_frame: fs_frame,
      windowed_top_inset: Some(32.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(exit),
          start,
          rect(0.0, 0.0, 1512.0, 949.0),
          true,
          true,
          true,
        ),
        || panic!("fallback should not be evaluated"),
        || false,
      ),
      rect(0.0, 0.0, 1000.0, 700.0)
    );
  }

  #[test]
  fn fixes_screen_wide_window_rollback_height_overflow() {
    let start = rect(0.0, 100.0, 1512.0, 700.0);
    let enter = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: Some(32.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(enter),
          start,
          rect(0.0, 0.0, 1512.0, 917.0),
          true,
          false,
          true
        ),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      rect(0.0, 0.0, 1512.0, 668.0)
    );
  }

  #[test]
  fn skips_windows_without_fullsize_content_view() {
    let start = rect(256.0, 162.0, 1000.0, 732.0);
    let enter = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: Some(32.0),
    };
    let stale = rect(0.0, 0.0, 1000.0, 732.0);
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(enter),
          rect(0.0, 0.0, 1512.0, 949.0),
          stale,
          false,
          true,
          true
        ),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      stale
    );
  }

  #[test]
  fn undecorated_borderless_uses_zero_top_inset() {
    let fs_frame = rect(0.0, 0.0, 1512.0, 949.0);
    let windowed_frame = rect(256.0, 186.0, 1000.0, 700.0);
    let exit = FullscreenTransition {
      entering: false,
      start_frame: fs_frame,
      windowed_top_inset: Some(32.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(exit),
          windowed_frame,
          rect(0.0, 0.0, 1512.0, 949.0),
          true,
          false,
          false,
        ),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      rect(0.0, 0.0, 1000.0, 700.0)
    );
  }

  #[test]
  fn preserves_toolbar_and_accessory_insets() {
    let start = rect(256.0, 186.0, 1000.0, 700.0);
    let fs_frame = rect(0.0, 0.0, 1512.0, 949.0);

    // Unified NSToolbar (52 pt inset in both windowed and fullscreen on macOS 27.3.1)
    let enter_toolbar = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: Some(52.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(enter_toolbar),
          fs_frame,
          rect(0.0, 0.0, 1000.0, 648.0),
          true,
          true,
          true,
        ),
        || panic!("fallback should not be evaluated"),
        || true,
      ),
      rect(0.0, 0.0, 1512.0, 897.0)
    );

    // Bottom NSTitlebarAccessoryViewController (68 pt windowed, 0 pt fullscreen)
    let enter_accessory = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: Some(68.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(enter_accessory),
          fs_frame,
          rect(0.0, 0.0, 1000.0, 700.0),
          true,
          true,
          true,
        ),
        || panic!("fallback should not be evaluated"),
        || false,
      ),
      rect(0.0, 0.0, 1512.0, 949.0)
    );
    let exit_accessory = FullscreenTransition {
      entering: false,
      start_frame: fs_frame,
      windowed_top_inset: Some(68.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(exit_accessory),
          start,
          rect(0.0, 0.0, 1512.0, 917.0),
          true,
          false,
          true,
        ),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      rect(0.0, 0.0, 1000.0, 632.0)
    );
  }

  #[test]
  fn uses_fallback_height_when_entering_with_visible_toolbar_and_no_saved_inset() {
    let start = rect(256.0, 186.0, 1000.0, 700.0);
    let fs_frame = rect(0.0, 0.0, 1512.0, 949.0);
    let enter = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: None,
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(enter),
          fs_frame,
          rect(0.0, 0.0, 1000.0, 668.0),
          true,
          true,
          true,
        ),
        || 32.0,
        || true,
      ),
      rect(0.0, 0.0, 1512.0, 917.0)
    );
  }

  #[test]
  fn returns_super_rect_verbatim_when_matching_destination_within_epsilon() {
    let start = rect(256.0, 186.0, 1000.0, 700.0);
    let fs_frame = rect(0.0, 0.0, 1512.0, 949.0);
    let enter = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: Some(32.0),
    };
    let approx_super = rect(0.002, -0.003, 1512.004, 948.996);
    let result = resolve_content_layout_rect(
      input(Some(enter), fs_frame, approx_super, true, true, true),
      || panic!("fallback should not be evaluated"),
      || false,
    );
    assert_eq!(result, approx_super);
  }

  #[test]
  fn clamps_top_inset_to_frame_height() {
    let exit = FullscreenTransition {
      entering: false,
      start_frame: rect(0.0, 0.0, 1512.0, 949.0),
      windowed_top_inset: Some(68.0),
    };
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(exit),
          rect(0.0, 0.0, 500.0, 40.0),
          rect(0.0, 0.0, 1512.0, 917.0),
          true,
          false,
          true,
        ),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      rect(0.0, 0.0, 500.0, 0.0)
    );
  }

  #[test]
  fn sanitizes_invalid_windowed_top_inset_values() {
    assert_eq!(sanitize_top_inset(32.0, 700.0), Some(32.0));
    assert_eq!(sanitize_top_inset(0.0, 700.0), Some(0.0));
    assert_eq!(sanitize_top_inset(-1.0, 700.0), None);
    assert_eq!(sanitize_top_inset(701.0, 700.0), None);
    assert_eq!(sanitize_top_inset(f64::NAN, 700.0), None);
    assert_eq!(sanitize_top_inset(f64::INFINITY, 700.0), None);
  }

  #[test]
  fn tolerates_sub_epsilon_rect_drift() {
    let start = rect(256.0, 186.0, 1000.0, 700.0);
    let enter = FullscreenTransition {
      entering: true,
      start_frame: start,
      windowed_top_inset: Some(32.0),
    };
    // Frame unchanged within epsilon; super rect must pass through.
    let drifted_frame = rect(256.001, 186.0, 1000.0, 700.0);
    let pre_resize_super = rect(0.0, 0.0, 1000.0, 668.0);
    assert_eq!(
      resolve_content_layout_rect(
        input(
          Some(enter),
          drifted_frame,
          pre_resize_super,
          true,
          true,
          true
        ),
        || panic!("fallback should not be evaluated"),
        || panic!("toolbar check should not be evaluated"),
      ),
      pre_resize_super
    );
  }
}
