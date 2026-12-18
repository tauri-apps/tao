// Copyright 2014-2021 The winit contributors
// Copyright 2021-2023 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0

#[cfg(target_os = "macos")]
fn main() {
  use tao::{
    dpi::LogicalSize,
    event::{ElementState, Event, KeyEvent, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    keyboard::Key,
    platform::macos::WindowBuilderExtMacOS,
    window::WindowBuilder,
  };

  env_logger::init();
  let event_loop = EventLoop::new();

  let _window = WindowBuilder::new()
    .with_title("Nonactivating panel")
    .with_inner_size(LogicalSize::new(400.0, 160.0))
    .with_always_on_top(true)
    .with_nonactivating_panel(true)
    .build(&event_loop)
    .unwrap();

  println!("Switch to another application, then click the panel and type into it:");
  println!("the other application stays active.");
  println!("Press Escape or close the panel to quit.");

  event_loop.run(move |event, _, control_flow| {
    *control_flow = ControlFlow::Wait;

    if let Event::WindowEvent { event, .. } = event {
      match event {
        WindowEvent::CloseRequested => *control_flow = ControlFlow::Exit,
        WindowEvent::Focused(focused) => println!("Focused: {focused}"),
        WindowEvent::MouseInput {
          state: ElementState::Pressed,
          button,
          ..
        } => println!("Mouse pressed: {button:?}"),
        WindowEvent::KeyboardInput {
          event:
            KeyEvent {
              logical_key,
              state: ElementState::Pressed,
              ..
            },
          ..
        } => {
          if logical_key == Key::Escape {
            *control_flow = ControlFlow::Exit;
          } else {
            println!("Key pressed: {logical_key:?}");
          }
        }
        _ => (),
      }
    }
  });
}

#[cfg(not(target_os = "macos"))]
fn main() {
  println!("This example only runs on macOS.");
}
