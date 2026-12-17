---
tao: minor
---

On Linux, add `EventLoopBuilderExtUnix::with_non_unique` to let processes that share an application id run independently instead of forming a single application. The default is unchanged.
