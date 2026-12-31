---
"tao": patch
---

On macOS, a change of the window style mask no longer moves the keyboard focus away from a child view. Before, a borderless window that entered and exited native fullscreen lost the focus of its webview, and a key press went to the window until a click.
