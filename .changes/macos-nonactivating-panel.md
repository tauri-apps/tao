---
"tao": patch
---

On macOS, added `WindowBuilderExtMacOS::with_nonactivating_panel` to create the window as a nonactivating `NSPanel`. Clicking the panel or making it the key window doesn't activate the application, so the application the user is in stays active. `Window::set_focus` makes such a panel the key window without activating the application.
