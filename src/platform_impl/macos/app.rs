// Copyright 2014-2021 The winit contributors
// Copyright 2021-2023 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0

use objc2::{define_class, MainThreadOnly};
use objc2_app_kit::{self as appkit, NSApplication, NSEvent, NSEventType, NSResponder};
use objc2_foundation::NSObject;

use super::{app_state::AppState, event::EventWrapper, util, DEVICE_ID};
use crate::event::{DeviceEvent, ElementState, Event};

define_class!(
  #[unsafe(super(NSApplication, NSResponder, NSObject))]
  #[thread_kind = MainThreadOnly]
  #[name = "TaoApp"]
  pub(super) struct TaoApp;

  impl TaoApp {
    // Normally, holding Cmd + any key never sends us a `keyUp` event for that key.
    // Overriding `sendEvent:` like this fixes that. (https://stackoverflow.com/a/15294196)
    // Fun fact: Firefox still has this bug! (https://bugzilla.mozilla.org/show_bug.cgi?id=1299553)
    #[unsafe(method(sendEvent:))]
    fn send_event(&self, event: &NSEvent) {
      unsafe {
        // For posterity, there are some undocumented event types
        // (https://github.com/servo/cocoa-rs/issues/155)
        // but that doesn't really matter here.
        let event_type = event.r#type();
        let modifier_flags = event.modifierFlags();
        if event_type == NSEventType::KeyUp
          && util::has_flag(modifier_flags, appkit::NSEventModifierFlags::Command)
        {
          if let Some(key_window) = self.keyWindow() {
            key_window.sendEvent(event);
          } else {
            log::debug!("skip sending CMD keyEvent - app has no keyWindow");
          }
        } else {
          maybe_dispatch_device_event(event);
          let _: () = msg_send![super(self), sendEvent: event];
        }
      }
    }
  }
);

fn mouse_motion_events(x: f64, y: f64) -> impl Iterator<Item = DeviceEvent> {
  [
    (x != 0.0).then_some(DeviceEvent::Motion { axis: 0, value: x }),
    (y != 0.0).then_some(DeviceEvent::Motion { axis: 1, value: y }),
    (x != 0.0 || y != 0.0).then_some(DeviceEvent::MouseMotion { delta: (x, y) }),
  ]
  .into_iter()
  .flatten()
}

unsafe fn maybe_dispatch_device_event(event: &NSEvent) {
  let event_type = event.r#type();
  match event_type {
    NSEventType::MouseMoved
    | NSEventType::LeftMouseDragged
    | NSEventType::OtherMouseDragged
    | NSEventType::RightMouseDragged => {
      let delta_x = event.deltaX() as f64;
      let delta_y = event.deltaY() as f64;
      AppState::queue_events(mouse_motion_events(delta_x, delta_y).map(|event| {
        EventWrapper::StaticEvent(Event::DeviceEvent {
          device_id: DEVICE_ID,
          event,
        })
      }));
    }
    NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown => {
      AppState::queue_event(EventWrapper::StaticEvent(Event::DeviceEvent {
        device_id: DEVICE_ID,
        event: DeviceEvent::Button {
          button: event.buttonNumber() as u32,
          state: ElementState::Pressed,
        },
      }));
    }
    NSEventType::LeftMouseUp | NSEventType::RightMouseUp | NSEventType::OtherMouseUp => {
      AppState::queue_event(EventWrapper::StaticEvent(Event::DeviceEvent {
        device_id: DEVICE_ID,
        event: DeviceEvent::Button {
          button: event.buttonNumber() as u32,
          state: ElementState::Released,
        },
      }));
    }
    _ => (),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn motion_reports_changed_axes_before_the_combined_delta() {
    for (x, y, axes) in [
      (0.0, 0.0, &[][..]),
      (2.0, 0.0, &[0][..]),
      (0.0, -3.0, &[1][..]),
      (2.0, -3.0, &[0, 1][..]),
    ] {
      let mut events = mouse_motion_events(x, y);
      for &axis in axes {
        assert_eq!(
          events.next(),
          Some(DeviceEvent::Motion {
            axis,
            value: if axis == 0 { x } else { y }
          })
        );
      }
      if !axes.is_empty() {
        assert_eq!(
          events.next(),
          Some(DeviceEvent::MouseMotion { delta: (x, y) })
        );
      }
      assert_eq!(events.next(), None);
    }
  }
}
