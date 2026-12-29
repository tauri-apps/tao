---
"tao": patch
---

On Windows, ignore `WM_CLOSE` sent to the event loop's hidden thread event target window. Tools that close every top-level window of a process could destroy it, after which the event loop never exited and the process stayed alive without windows.
