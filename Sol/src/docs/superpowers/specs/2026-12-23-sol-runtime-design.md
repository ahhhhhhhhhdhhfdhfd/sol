# Sol runtime fixes, Windows and Linux

The same small programs should behave consistently in both Rust workspaces. An existing child is returned immediately. Waiting for a missing child must let other Luau tasks make progress, and expire with `nil` if a timeout is supplied. Repeated direct-child lookups should use less CPU and preserve first-match order after edits. A zero-duration task wait should use the same pacing as an omitted duration.

`sol build --bundle` should reject invalid Luau before touching the output. `luau.load` should copy existing environment entries without triggering user writes, while respecting the metatable when the loaded code runs.

## Approaches

The user chose timer-paced zero waits over preserving immediate yields. Immediate yields allow more iterations but spent 453 ms of process CPU in the 0.5 s baseline loop. Paced waits yield fewer times and leave CPU for other work. Use the existing Rust scheduler and Luau compiler, preserve per-package differences, and compare CPU and elapsed time with the same workloads before and after. This is a targeted compatibility change, not a full frame simulator.
