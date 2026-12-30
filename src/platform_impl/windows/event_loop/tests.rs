// Copyright 2021-2023 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0

use super::*;
use std::cell::RefCell;

fn event_loop() -> EventLoop<u32> {
  EventLoop::new(&mut PlatformSpecificEventLoopAttributes {
    any_thread: true,
    dpi_aware: false,
    ..Default::default()
  })
}

#[test]
fn failed_wake_up_returns_only_the_unsent_event() {
  let event_loop = event_loop();
  let runner = &event_loop.window_target.p.runner_shared;
  let proxy = event_loop.create_proxy();
  let received = Rc::new(RefCell::new(Vec::new()));
  let events = received.clone();
  let handler_proxy = proxy.clone();

  unsafe {
    runner.set_event_handler(move |event, flow| {
      *flow = ControlFlow::Wait;
      if let Event::UserEvent(value) = event {
        events.borrow_mut().push(value);
        if value == 3 {
          assert_eq!(handler_proxy.send_event(4), Ok(()));
        }
      }
    });
    runner.poll();

    let window = CreateWindowExW(
      WINDOW_EX_STYLE::default(),
      w!("STATIC"),
      PCWSTR::null(),
      WINDOW_STYLE::default(),
      0,
      0,
      0,
      0,
      None,
      None,
      None,
      None,
    )
    .unwrap();
    DestroyWindow(window).unwrap();
    assert!(PostMessageW(Some(window), *USER_EVENT_MSG_ID, WPARAM(0), LPARAM(0)).is_err());
    let unreachable_proxy = EventLoopProxy {
      target_window: window,
      ..proxy.clone()
    };

    // A wake-up without a queued event must still return without waiting for a sender.
    SendMessageW(proxy.target_window, *USER_EVENT_MSG_ID, None, None);
    assert_eq!(proxy.send_event(1), Ok(()));
    assert_eq!(unreachable_proxy.send_event(2), Err(EventLoopClosed(2)));
    assert_eq!(proxy.send_event(3), Ok(()));

    let mut msg = MSG::default();
    while PeekMessageW(&mut msg, Some(proxy.target_window), 0, 0, PM_REMOVE).as_bool() {
      DispatchMessageW(&msg);
    }
    assert!(runner.take_panic_error().is_ok());
    assert_eq!(*received.borrow(), [1, 3, 4]);
    runner.reset_runner();
  }
}

#[test]
fn an_event_already_taken_by_the_loop_cannot_be_returned() {
  let event_loop = event_loop();
  let runner = &event_loop.window_target.p.runner_shared;
  let received = Rc::new(RefCell::new(Vec::new()));
  let events = received.clone();
  let queue = event_loop.user_events.upgrade().unwrap();

  unsafe {
    runner.set_event_handler(move |event, _| {
      if let Event::UserEvent(value) = event {
        events.borrow_mut().push(value);
      }
    });
    runner.poll();

    let id = queue.lock().push(1);
    SendMessageW(runner.thread_msg_target(), *USER_EVENT_MSG_ID, None, None);
    assert_eq!(*received.borrow(), [1]);
    assert_eq!(queue.lock().take_back(id), None);
    assert!(runner.take_panic_error().is_ok());
    runner.reset_runner();
  }
}

#[test]
fn dropping_the_loop_returns_the_event_to_its_sender() {
  let event_loop = event_loop();
  let proxy = event_loop.create_proxy();
  drop(event_loop);
  assert_eq!(proxy.send_event(1), Err(EventLoopClosed(1)));
}
