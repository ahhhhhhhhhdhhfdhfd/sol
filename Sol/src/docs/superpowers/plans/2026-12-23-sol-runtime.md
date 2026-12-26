# Sol runtime fixes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let Luau tasks progress during child waits, lower CPU use, and catch compiler failures at the right boundary.

**Architecture:** Keep child lookup and change notifications under the existing DOM lock. Use mlua async callbacks and the existing timer runtime. Check bundles with the same Luau compiler that runs them.

**Tech Stack:** Rust, mlua 0.12.3, async-io, event-listener, futures-lite, Luau.

**Spec:** [Runtime design](../specs/2026-12-23-sol-runtime-design.md)

## Global Constraints

Paths below are relative to both `Sol/src` and `Sol-Linux/src`. Apply focused patches, retaining differences. These are non-Git distributions. Use `crates/sol/tests/runtime_fixes.rs` for self-contained tests through the real CLI; the upstream `tests/` fixtures are absent.

## Review Focus

1. An existing child returns without yielding.
2. An unrelated child cannot satisfy or restart a timed wait.
3. Renames, destruction and reparenting preserve duplicate-name order.
4. A malformed dependency must leave an existing bundle intact.
5. Guest writes still reach `__newindex` after loading.

---

### 1. Scheduler and direct-child lookups

- [ ] Add CLI tests `child_wait`, `child_order` and `wait_pacing`: `assert(parent:WaitForChild('Later', 0.5)==child)`, `assert(parent:WaitForChild('absent',0)==nil)`, `assert(parent:FindFirstChild('same')==first)` before and after mutations, `assert(task.wait(0)>=0.001)`. Check immediate ordering, unrelated children and destruction.
- [ ] Run `cargo test -p sol --test runtime_fixes` and confirm the missed child and unpaced wait.
- [ ] In `crates/sol-std-task/src/lib.rs`, use one minimum timer delay for omitted and nonpositive durations. Keep the elapsed return value.
- [ ] In `crates/sol-roblox/src/instance/dom_registry.rs` add a bounded cache for direct named lookups and notify waiting futures on mutations. In `base.rs` use the lookup for `FindFirstChild`, child properties and `WaitForChild`. Register an async wait, preserve the five-second warning, race changes against the original deadline and release borrows before yielding. Enable the async dependencies in `crates/sol-roblox/Cargo.toml` and refresh `Cargo.lock` offline.
- [ ] Run the same tests and the child-search and zero-wait CPU probes. Expect all assertions to pass and lower CPU time on both workloads.

### 2. Compiler and loader

- [ ] Add `invalid_bundle` and `load_environment` in the same CLI suite. Assert `!status.success()`, `assert_eq!(old_output, new_output)` for a malformed second module, and `assert(x==42 and writes==0)` on load followed by `assert(writes==1)` after a guest write. Include a runnable valid bundle.
- [ ] Confirm `cargo test -p sol --test runtime_fixes` catches both failures.
- [ ] Validate the rendered text in `crates/sol/src/cli/build/mod.rs::run_bundle` before writing, identifying faulty source files on failure. Use raw insertion during `crates/sol-std-luau/src/lib.rs::load_source` and retain the metatable for script execution.
- [ ] Rerun the tests for both trees, `cargo test --workspace` and `cargo build --release -p sol`. Record missing fixtures separately. Test the Windows release and report Linux build coverage accurately.
