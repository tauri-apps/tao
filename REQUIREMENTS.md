# Requirements: tao

Contract-level requirements. Measurement requirements follow the estate
measurement standard (MS-1..MS-12): every crate declares its blast-radius
tier, and "not measured" is only allowed when documented here.

## Measurement tier (MS-1)

| Crate | Tier | Why | N/A items |
|-------|------|-----|-----------|
| tao | T2 | cross-platform window manager library | MS-5, MS-6, MS-7, MS-8, MS-12: no hot path, service, binary, numeric output or telemetry |
| tao-macros | T1 | proc-macro codegen, build time only | MS-4, MS-5, MS-6, MS-7, MS-8, MS-12: offline tooling, no runtime consumers |
