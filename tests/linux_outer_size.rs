// Copyright 2021-2023 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0

#![cfg(all(target_os = "linux", feature = "x11"))]

use tao::{
  dpi::{LogicalPosition, LogicalSize},
  event_loop::EventLoopBuilder,
  platform::unix::EventLoopBuilderExtUnix,
  window::WindowBuilder,
};

// Run with: xvfb-run -a cargo test --test linux_outer_size -- --ignored
#[test]
#[ignore = "requires an X11 display without a window manager"]
fn outer_size_is_initialized_from_window_dimensions() {
  let event_loop = EventLoopBuilder::new().with_any_thread(true).build();
  let window = WindowBuilder::new()
    .with_position(LogicalPosition::new(0, 0))
    .with_inner_size(LogicalSize::new(800, 600))
    .with_decorations(false)
    .build(&event_loop)
    .unwrap();

  // No configure events have been dispatched by the event loop yet.
  let expected = LogicalSize::new(800, 600).to_physical(window.scale_factor());
  assert_eq!(window.inner_size(), expected);
  assert_eq!(window.outer_size(), expected);

  let moved = WindowBuilder::new()
    .with_position(LogicalPosition::new(120, 80))
    .with_inner_size(LogicalSize::new(400, 300))
    .with_decorations(false)
    .build(&event_loop)
    .unwrap();
  let expected = LogicalSize::new(400, 300).to_physical(moved.scale_factor());
  assert_eq!(moved.inner_size(), expected);
  assert_eq!(moved.outer_size(), expected);

  let hidden = WindowBuilder::new()
    .with_inner_size(LogicalSize::new(640, 480))
    .with_visible(false)
    .build(&event_loop)
    .unwrap();
  // An unrealized window has no GDK frame; its GTK dimensions are the fallback.
  let expected = LogicalSize::new(640, 480).to_physical(hidden.scale_factor());
  assert_eq!(hidden.inner_size(), expected);
  assert_eq!(hidden.outer_size(), expected);
}
