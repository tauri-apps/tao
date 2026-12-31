---
tao: patch
---

On macOS, stop emitting `WindowEvent::CursorMoved` from `pressureChangeWithEvent:` to fix wrong cursor positions when dragging outside the window with a Force Touch trackpad.
