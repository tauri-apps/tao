// Copyright 2014-2021 The winit contributors
// Copyright 2021-2023 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0

// AppKit windows can only be created on the main thread, so this test runs
// without the libtest harness (see `harness = false` in Cargo.toml).

#[cfg(all(target_os = "macos", not(miri)))]
mod macos {
  use std::cell::Cell;

  use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Sel},
    sel, DefinedClass, MainThreadMarker, MainThreadOnly,
  };
  use objc2_app_kit::{NSResponder, NSView, NSWindow};
  use objc2_foundation::NSObject;
  use tao::{event_loop::EventLoop, platform::macos::WindowExtMacOS, window::WindowBuilder};

  define_class!(
    // Stands in for the responder WebKit appends after the window to find out
    // whether a command it sent up the responder chain was handled.
    #[unsafe(super(NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<Option<Sel>>]
    struct CommandSink;

    impl CommandSink {
      #[unsafe(method(noop:))]
      fn noop(&self, _sender: Option<&AnyObject>) {
        self.ivars().set(Some(sel!(noop:)));
      }

      #[unsafe(method(insertTab:))]
      fn insert_tab(&self, _sender: Option<&AnyObject>) {
        self.ivars().set(Some(sel!(insertTab:)));
      }
    }
  );

  define_class!(
    // A subview that can take focus, like a child webview.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    struct FocusableView;

    impl FocusableView {
      #[unsafe(method(acceptsFirstResponder))]
      fn accepts_first_responder(&self) -> bool {
        true
      }
    }
  );

  fn command_reaches_sink(
    window: &NSWindow,
    sink: &CommandSink,
    first_responder: &NSResponder,
    command: Sel,
  ) -> bool {
    sink.ivars().set(None);
    assert!(window.makeFirstResponder(Some(first_responder)));
    let _: () = unsafe { msg_send![first_responder, doCommandBySelector: command] };
    sink.ivars().get() == Some(command)
  }

  pub fn run() {
    let mtm = MainThreadMarker::new().expect("must run on the main thread");
    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
      .with_visible(false)
      .build(&event_loop)
      .unwrap();
    let ns_window: &NSWindow = unsafe { &*(window.ns_window() as *const NSWindow) };
    let tao_view: &NSView = unsafe { &*(window.ns_view() as *const NSView) };

    let sink: Retained<CommandSink> = {
      let this = CommandSink::alloc(mtm).set_ivars(Cell::new(None));
      unsafe { msg_send![super(this), init] }
    };
    unsafe { ns_window.setNextResponder(Some(&sink)) };

    let child: Retained<FocusableView> = unsafe { msg_send![FocusableView::alloc(mtm), init] };
    tao_view.addSubview(&child);

    // A command that a focused subview doesn't handle has to travel past the
    // tao view to the rest of the responder chain.
    assert!(
      command_reaches_sink(ns_window, &sink, &child, sel!(noop:)),
      "doCommandBySelector: sent by a subview stopped at the tao view"
    );

    // The tao view has its own handlers for some commands, like `insertTab:`.
    // They are for key presses on the tao view, so a subview's command skips them.
    assert!(
      command_reaches_sink(ns_window, &sink, &child, sel!(insertTab:)),
      "insertTab: sent by a subview was handled by the tao view"
    );

    // Commands sent to the tao view itself while it has focus are still
    // swallowed, so key presses in a plain tao window don't beep.
    assert!(
      !command_reaches_sink(ns_window, &sink, tao_view, sel!(noop:)),
      "doCommandBySelector: sent to the focused tao view went up the responder chain"
    );
  }
}

fn main() {
  #[cfg(all(target_os = "macos", not(miri)))]
  macos::run();
}
