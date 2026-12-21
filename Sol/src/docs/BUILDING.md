# Building Sol

## Profiles

| Profile | Command | Use |
|---|---|---|
| `release` | `cargo build --release -p sol` | Shipping. opt-level 3, fat LTO, 1 codegen unit - slowest to build, fastest to run. |
| `fast` | `cargo build --profile fast -p sol` | Iteration. opt-level 2, thin LTO, 16 codegen units, incremental - much faster rebuilds, small runtime cost. |
| `dev` | `cargo build -p sol` | Debugging with full checks. |

Build scripts and proc macros are compiled with `opt-level = 0` in release
(`[profile.release.build-override]`), which removes pure build-time cost.

## Cutting build time with feature subsets

Every standard library is a cargo feature; native-heavy libraries dominate
build time (C/C++ dependencies). Build only what you need:

```sh
# minimal runtime: core + fs + task + roblox
cargo build --release -p sol --no-default-features \
  --features std,std-fs,std-task,std-roblox
```

| Feature | Pulls in (approx. build cost) |
|---|---|
| `std-net` | rustls + ring/aws-lc (large C build) |
| `std-serde` | zip, zstd, brotli, flate2 (C builds) |
| `std-db` | bundled SQLite (C build) |
| `std-image` | image codecs (Rust, moderate) |
| `std-ffi` | libloading (tiny) |
| `std-archive` | zip, tar, flate2 (mostly shared with serde) |
| `std-thread` | std only |
| `std-roblox` | large Rust crate (schema data) |

The default feature set builds everything.

## Linking limits on Windows

The Luau C++ sources compile fine with MSVC, but a **Linux** ELF cannot be
linked from this machine without a Linux C/C++ toolchain - build on Linux or CI
(see `docs/LINUX.md`).

## Caching

`target/` is reused automatically; `cargo clean -p <crate>` forces one crate to
rebuild without nuking the rest. For cross-machine caching, sccache works if
installed (not bundled).
