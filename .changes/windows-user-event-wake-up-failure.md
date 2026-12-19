---
"tao": patch
---

On Windows, return an undelivered user event to the caller when `EventLoopProxy::send_event` cannot post its wake-up message.
