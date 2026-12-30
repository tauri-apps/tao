---
"tao": patch
---

On macOS, `Window::cursor_position` and `EventLoopWindowTarget::cursor_position` now convert the cursor location with the scale factor of the monitor under the cursor instead of the primary monitor's, fixing wrong values when monitors have different scale factors.
