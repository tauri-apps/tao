---
tao: patch
---

On Linux, fix a segmentation fault when a window is created in a second process that uses the same application id (`EventLoopBuilderExtUnix::with_app_id`) as an already running one. The second process now builds the window without attaching it to the application, then exits cleanly once the event loop starts, as before.
