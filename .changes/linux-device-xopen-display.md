---
"tao": patch
---

Fix a segfault on Linux/X11 when the X11 device event thread fails to open a display connection. The thread now logs a warning and exits instead of passing a null display pointer to Xlib.
