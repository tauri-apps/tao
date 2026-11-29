---
"tao": minor
"tao-macros": minor
---

Update `jni` to 0.22.2 on Android. This changes the public Android API:

- `android_fn!` and `android_binding!` now give the function an `EnvUnowned` in place of a `JNIEnv`.
- `GlobalRef` and `JNIEnv` are replaced by `Global`, `Env` and `EnvUnowned`.
- The `on_activity_create` hook now has the signature `unsafe fn(&str, &mut Env, &ThreadLooper, Global<JObject<'static>>)`.
- The `handle_intent` signature now uses the new `jni` types.
- The window manager getters now return `Option<Arc<Global<JObject<'static>>>>`.
