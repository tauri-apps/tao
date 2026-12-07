---
"tao": patch
---

On Windows, fix `Window::drag_window` and `Window::drag_resize_window` becoming unresponsive after a call that does not start a modal move/size loop (such as a call arriving after the mouse button is released or resizing a maximized window), and pack screen coordinates directly into `WM_NCLBUTTONDOWN`'s `lParam`.
