---
tao: patch
---

On macOS, pass `doCommandBySelector:` on to the next responder when it comes from a focused subview, such as a child webview, instead of dropping it in the tao view. WebKit sends a command up the responder chain to find out whether the page handled a key, and dropping it there made Cmd+C, Cmd+V, Cmd+X and Cmd+A do nothing in child webviews. Commands sent to the tao view itself are still dropped.
