// Copyright 2021-2025 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0

use objc2::{
  define_class, msg_send, rc::Retained, runtime::ProtocolObject, ClassType, MainThreadMarker,
  MainThreadOnly,
};
use objc2_foundation::{
  NSBundle, NSError, NSObject, NSObjectProtocol, NSSet, NSString, NSUserActivity,
  NSUserActivityTypeBrowsingWeb,
};
use objc2_ui_kit::{
  UIApplication, UIOpenURLContext, UIScene, UISceneConnectionOptions, UISceneDelegate,
  UISceneSession, UISceneWindowingControlStyle, UIWindowScene, UIWindowSceneDelegate,
  UIWindowSceneSessionRoleApplication,
};

use crate::{
  event::{Event, WindowEvent},
  platform_impl::platform::{app_state, event_loop::EventWrapper},
  window::WindowId as RootWindowId,
};

// true when the app enabled `UIApplicationSupportsMultipleScenes` in its Info.plist
// and the device allows it to display multiple scenes
// https://developer.apple.com/documentation/uikit/uiapplication/supportsmultiplescenes?language=objc
pub unsafe fn app_supports_multiple_scenes() -> bool {
  let mtm = MainThreadMarker::new().unwrap();
  let application = UIApplication::sharedApplication(mtm);
  application.supportsMultipleScenes()
}

// check whether the app adopted the scene lifecycle by declaring a
// `UIApplicationSceneManifest` in its Info.plist
//
// such apps get their windows and their lifecycle callbacks from a `UISceneDelegate`
// instead of the application delegate, so a `UIWindow` is only visible once it is
// attached to a scene
// https://developer.apple.com/documentation/bundleresources/information-property-list/uiapplicationscenemanifest
pub unsafe fn scene_lifecycle_enabled() -> bool {
  let bundle = NSBundle::mainBundle();
  let Some(info) = bundle.infoDictionary() else {
    return false;
  };

  let key = NSString::from_str("UIApplicationSceneManifest");
  (*info).objectForKey(&key).is_some()
}

// takes over a connecting window scene that iOS set up with a delegate other than ours
//
// iOS persists the scene session of an app, including the name of its delegate class, and keeps it
// across app updates. When the previous version of the app was not built with tao, the restored
// session names the delegate of that version. UIKit only asks for a new configuration when it can't
// find that class: `SwiftUI.AppSceneDelegate` is found as soon as something loaded SwiftUI, and the
// app would stay black because `TaoSceneDelegate` never gets to connect its windows
pub unsafe fn adopt_restored_scene(scene: &UIScene) {
  if !scene
    .session()
    .role()
    .isEqualToString(UIWindowSceneSessionRoleApplication)
  {
    return;
  }

  let delegate: Option<Retained<NSObject>> = msg_send![scene, delegate];
  if delegate.is_some_and(|d| d.isKindOfClass(TaoSceneDelegate::class())) {
    return;
  }

  log::warn!("the scene was restored with the delegate of a previous app version, replacing it");
  let mtm = MainThreadMarker::new().unwrap();
  let delegate: Retained<TaoSceneDelegate> = msg_send![TaoSceneDelegate::alloc(mtm), init];
  // the scene retains its delegate
  scene.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
  // the connection options were only given to the previous delegate
  app_state::connect_scene(scene, None);
}

unsafe fn handle_scene_window_events(scene: &UIScene, event: impl Fn() -> WindowEvent<'static>) {
  if let Some(window_scene) = scene.downcast_ref::<UIWindowScene>() {
    let windows = window_scene.windows();

    if windows.is_empty() {
      log::debug!("scene has no windows; no window events were emitted");
    }

    for window in windows {
      app_state::handle_nonuser_event(EventWrapper::StaticEvent(Event::WindowEvent {
        window_id: RootWindowId(window.into()),
        event: event(),
      }));
    }
  }
}

// parses the URLs carried by the given contexts, skipping (and logging) the ones that are not
// valid; `source` names the delivery path in the log
pub unsafe fn urls_from_contexts(
  url_contexts: &NSSet<UIOpenURLContext>,
  source: &str,
) -> Vec<url::Url> {
  url_contexts
    .iter()
    .filter_map(|ctx| {
      ctx
        .URL()
        .absoluteString()
        .and_then(|url| parse_url(&url.to_string(), source))
    })
    .collect()
}

// the URL of a universal link activity, if `activity` is one: other activities, such as
// Handoff, can carry a web page URL too and are not links that opened the app
pub unsafe fn universal_link_url(activity: &NSUserActivity, source: &str) -> Option<url::Url> {
  if !activity
    .activityType()
    .isEqualToString(NSUserActivityTypeBrowsingWeb)
  {
    return None;
  }
  activity
    .webpageURL()
    .and_then(|url| url.absoluteString())
    .and_then(|url| parse_url(&url.to_string(), source))
}

fn parse_url(url: &str, source: &str) -> Option<url::Url> {
  url
    .parse()
    .map_err(|e| log::error!("failed to parse URL {url} from {source}: {e}"))
    .ok()
}

define_class!(
  #[unsafe(super(NSObject))]
  #[name = "TaoSceneDelegate"]
  #[thread_kind = MainThreadOnly]
  pub struct TaoSceneDelegate;

  unsafe impl NSObjectProtocol for TaoSceneDelegate {}

  #[allow(non_snake_case)]
  unsafe impl UISceneDelegate for TaoSceneDelegate {
    #[unsafe(method(scene:willConnectToSession:options:))]
    fn scene_willConnectToSession_options(
      &self,
      scene: &UIScene,
      _session: &UISceneSession,
      connection_options: &UISceneConnectionOptions,
    ) {
      unsafe {
        app_state::connect_scene(scene, Some(connection_options));
      }
    }

    // iOS may disconnect a scene because the user closed it, or because
    // the system discarded a backgrounded scene to free resources. A
    // restored scene goes through `scene:willConnectToSession:` again
    // and gets a new `UIWindow` and `WindowId`.
    #[unsafe(method(sceneDidDisconnect:))]
    fn sceneDidDisconnect(&self, scene: &UIScene) {
      unsafe {
        if app_state::is_terminated() {
          log::debug!("ignoring `sceneDidDisconnect` after application termination");
          return;
        }

        handle_scene_window_events(scene, || WindowEvent::Destroyed);
      }
    }

    #[unsafe(method(sceneDidBecomeActive:))]
    fn sceneDidBecomeActive(&self, scene: &UIScene) {
      unsafe {
        handle_scene_window_events(scene, || WindowEvent::Focused(true));
      }
    }

    #[unsafe(method(sceneWillResignActive:))]
    fn sceneWillResignActive(&self, scene: &UIScene) {
      unsafe {
        handle_scene_window_events(scene, || WindowEvent::Focused(false));
        handle_scene_window_events(scene, || WindowEvent::Suspended);
      }
    }

    #[unsafe(method(sceneWillEnterForeground:))]
    fn sceneWillEnterForeground(&self, scene: &UIScene) {
      unsafe {
        handle_scene_window_events(scene, || WindowEvent::Resumed);
      }
    }

    #[unsafe(method(sceneDidEnterBackground:))]
    fn sceneDidEnterBackground(&self, _scene: &UIScene) {}

    #[unsafe(method(scene:openURLContexts:))]
    fn scene_openURLContexts(&self, _scene: &UIScene, url_contexts: &NSSet<UIOpenURLContext>) {
      unsafe {
        let urls = urls_from_contexts(url_contexts, "scene:openURLContexts:");
        if !urls.is_empty() {
          app_state::handle_nonuser_event(EventWrapper::StaticEvent(Event::Opened { urls }));
        }
      }
    }

    #[unsafe(method(stateRestorationActivityForScene:))]
    fn stateRestorationActivityForScene(
      &self,
      _scene: &UIScene,
    ) -> Option<std::ptr::NonNull<NSUserActivity>> {
      None
    }

    #[unsafe(method(scene:restoreInteractionStateWithUserActivity:))]
    fn scene_restoreInteractionStateWithUserActivity(
      &self,
      _scene: &UIScene,
      _state_restoration_activity: &NSUserActivity,
    ) {
    }

    #[unsafe(method(scene:willContinueUserActivityWithType:))]
    fn scene_willContinueUserActivityWithType(
      &self,
      _scene: &UIScene,
      _user_activity_type: &NSString,
    ) {
    }

    #[unsafe(method(scene:continueUserActivity:))]
    fn scene_continueUserActivity(&self, _scene: &UIScene, user_activity: &NSUserActivity) {
      unsafe {
        // universal app links
        if let Some(url) = universal_link_url(user_activity, "scene:continueUserActivity:") {
          app_state::handle_nonuser_event(EventWrapper::StaticEvent(Event::Opened {
            urls: vec![url],
          }));
        }
      }
    }

    #[unsafe(method(scene:didFailToContinueUserActivityWithType:error:))]
    fn scene_didFailToContinueUserActivityWithType_error(
      &self,
      _scene: &UIScene,
      _user_activity_type: &NSString,
      _error: &NSError,
    ) {
    }

    #[unsafe(method(scene:didUpdateUserActivity:))]
    fn scene_didUpdateUserActivity(&self, _scene: &UIScene, _user_activity: &NSUserActivity) {}
  }

  #[allow(non_snake_case)]
  unsafe impl UIWindowSceneDelegate for TaoSceneDelegate {}

  // Registered from a plain `impl` because objc2 panics in debug builds when a
  // protocol-block selector is missing from the runtime protocol, and this one is
  // iOS 26+. Both paths register the same method, so iOS 26 still resolves it.
  //
  // TODO: Move back into the protocol block once objc2 0.7.0 fixes the check,
  // ref <https://github.com/madsmtm/objc2/issues/645>.
  #[allow(non_snake_case)]
  impl TaoSceneDelegate {
    #[unsafe(method_id(preferredWindowingControlStyleForScene:))]
    fn preferredWindowingControlStyleForScene(
      &self,
      _window_scene: &UIWindowScene,
    ) -> Retained<UISceneWindowingControlStyle> {
      UISceneWindowingControlStyle::minimalStyle()
    }
  }
);
