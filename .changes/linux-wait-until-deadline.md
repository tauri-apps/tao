---
"tao": patch
---

On Linux, `ControlFlow::WaitUntil` now wakes the event loop at the requested time. Before, the loop slept until the next GTK event arrived, which could be seconds after the deadline or never.
