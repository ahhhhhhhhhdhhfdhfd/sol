# Sol on Linux

Building, running, and cross-compiling `sol` (the standalone Luau runtime) on Linux,
aimed at VPS hosts and Discord bot servers.

## Build on Linux

Requirements: Rust stable (via rustup), a C/C++ toolchain (`build-essential` on
Debian/Ubuntu covers gcc/g++), and git with submodules.

```bash
git clone --recursive <repo-url> sol
cd sol
cargo build --release -p sol
```

The binary lands at `target/release/sol`. `-p sol` is the internal package name; the binary it
produces is named `sol` (`[[bin]] name = "sol"` in `crates/sol/Cargo.toml`).

Copy it anywhere on `PATH`:

```bash
install -m 0755 target/release/sol /usr/local/bin/sol
sol --version
```

## Running on a VPS / Discord bot host

### systemd unit

`/etc/systemd/system/mybot.service`:

```ini
[Unit]
Description=My Sol Discord bot
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=bot
Group=bot
WorkingDirectory=/opt/mybot
ExecStart=/usr/local/bin/sol /opt/mybot/main.luau
Restart=on-failure
RestartSec=5

# Environment for the bot (tokens etc.) - keep the file 0600
EnvironmentFile=/opt/mybot/bot.env

# Hardening that costs nothing for a bot
NoNewPrivileges=yes
PrivateTmp=yes
ProtectSystem=strict
ProtectHome=read-only
ReadWritePaths=/opt/mybot/data

[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now mybot
journalctl -u mybot -f
```

### Memory notes

- `sol` is a normal userspace process - size it like any Rust/async runtime, not a
  Node process. A Discord gateway bot with a handful of guilds typically sits in
  the low tens to low hundreds of MB, dominated by your own caches, not the runtime.
- Long-lived bots accumulate memory through Lua tables that never get released.
  Keep per-guild / per-message caches bounded (LRU or plain size caps) and nil out
  references when a guild leaves.
- Put a ceiling on the service so a leak restarts instead of OOM-killing the box:
  `MemoryMax=512M` in the `[Service]` section (systemd will kill and `Restart=`
  brings it back).
- `vm.swappiness=10` on a small VPS keeps the bot resident instead of swapping.

### Notes

- `process.ppid` works on Linux (`getppid`); under systemd the parent is the
  service manager, not a shell.
- `process.os` is `"linux"`, `process.arch` is `"x86_64"` (or `"aarch64"` on ARM hosts).
- `process.exec` with `shell = true` uses `/bin/sh -c` on Linux.
- `detached` / `creation_flags` spawn options are Windows-only and error on Linux.
- File permissions: `fs.metadata().permissions` exposes `readOnly` only; full
  `rwx` bits are not surfaced on any platform.

## Cross-compiling

Cross-compiling to Linux from Windows needs both a Rust target and a C/C++
cross toolchain, because Luau (via `luau0-src`/`mlua-sys`) is C++:

1. `rustup target add x86_64-unknown-linux-gnu`
2. A Linux-targeting C++ compiler and linker. Two working options:
   - **clang + lld** with a Linux sysroot:
     `CC_x86_64_unknown_linux_gnu=clang CXX_x86_64_unknown_linux_gnu=clang++`
     plus `--target=x86_64-unknown-linux-gnu` flags and a glibc sysroot.
   - **zig cc** as the C/C++ compiler (ships its own glibc):
     `cargo zigbuild --release -p sol --target x86_64-unknown-linux-gnu`
     (requires `cargo-zigbuild` and `zig`).
3. MinGW (`x86_64-w64-mingw32-gcc`) does **not** work for a Linux target - it
   produces Windows binaries.

`cargo check --target x86_64-unknown-linux-gnu -p sol` typechecks without linking,
but still builds the Luau C++ dependency, so it too needs the cross C++ compiler.

## Verified vs not verified

Verified on this tree:

- All `cfg(unix)` paths in `crates/sol/src/standalone/**`,
  `crates/sol-std-fs/**`, `crates/sol-std-process/**`, `crates/sol-std-task/**`
  reviewed by inspection: `getppid` in `sys.rs`, Windows-only imports gated
  (`async_process::windows`, `creation_flags`), `MAIN_SEPARATOR`-based path
  helpers, polling file watcher (no OS-specific APIs), `async_io::Timer` for
  `task.wait` (epoll on Linux).
- Symlink handling in `fs.copy` fixed to `symlink_metadata` (a symlink cycle on
  a Linux tree previously walked unbounded).
- `fs.metadata` no longer panics on fifos/sockets/device nodes (common on Linux).

Not verified here:

- A real Linux compile and run. This machine has no Linux C++ toolchain, so
  `cargo check --target x86_64-unknown-linux-gnu` stops at `mlua-sys`'s build
  script ("failed to find tool x86_64-linux-gnu-g++"). The GitHub Actions
  workflow (`.github/workflows/linux.yml`) covers the actual Linux build.
- Runtime behavior of a Discord bot under systemd - the unit above is the
  standard shape, not a tested deployment.
