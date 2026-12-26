---
"tao": patch
---

On iOS, fix a black screen after updating an app whose previous version was not built with tao, such as a SwiftUI app: iOS restores the scene with the delegate of the previous version, and its windows were never connected.
