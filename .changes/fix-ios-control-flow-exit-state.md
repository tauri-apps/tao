---
"tao": patch
---

On iOS, restore `AppState` when `ControlFlow::Exit` / `ControlFlow::ExitWithCode` is ignored instead of leaving `app_state` as `None` and dropping the event handler.
