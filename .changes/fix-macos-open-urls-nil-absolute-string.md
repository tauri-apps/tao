---
tao: patch
---

On macOS, avoid panicking in `application:openURLs:` when an `NSURL` has a `nil` `absoluteString`.
