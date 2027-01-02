---
"tao": patch
---

Fix stale `NSWindow.contentLayoutRect` during macOS native fullscreen transitions so `WKWebView` does not compute a wrong top inset when entering or exiting fullscreen.
