# Sol

**A standalone Luau runtime for scripting, tooling and Roblox-style emulation.**

```sh
sol run script.luau       # run a script
sol build script.luau     # standalone executable
sol build --bundle a.luau b.luau   # bundle several modules into one script
sol list --json           # available globals and libraries
sol setup                 # type definitions for luau-lsp
sol                       # REPL
```

Libraries are required as `@sol/<name>` (e.g. `require("@sol/fs")`).

## Highlights

- **Roblox emulation** - `@sol/roblox` instances, services, signals, enums and datatypes
  follow real engine semantics: dual-form tag methods, destroy semantics, `Changed`
  tokens, enum exactness, query selectors (`:in-radius`, attribute comparisons),
  `typeof` identity, and hundreds of pinned edge cases. `Enum` is available as a global.
- **Speed** - release profile at `opt-level = 3` with fat LTO and one codegen unit,
  Luau compiler optimization level 2 for every chunk, JIT on by default
  (`SOL_LUAU_JIT=0` disables), Roblox fast flags applied where the linked Luau declares
  them (`SOL_ROBLOX_FFLAGS=0` disables).
- **Broad standard library** - filesystem (incl. polling `fs.watch`, virtual filesystems,
  path helpers), networking (TCP/UDP sockets, DNS, URL encode/decode), process control,
  regex (named captures, iterators, callback replacement, glob), serialization and
  compression (json/jsonc/yaml/toml/csv/xml, zlib/gzip/deflate/zstd/brotli/lz4,
  base64/hex), hashing, DateTime parsing/formatting/arithmetic, task scheduling, stdio
  with ANSI-aware helpers, and Roblox datatypes and place/model files.
- **No executor surface** - a plain Sol guest has no `getgenv`, `hookfunction`, `getgc`,
  `crypt`, `Drawing` or `identifyexecutor`; the runtime is a plain Luau environment.

## Building

Windows (MSVC):

```sh
cargo build --release -p sol
# -> target/release/sol.exe
```

(`sol` is the internal workspace package name; the produced binary is `sol`.)

Linux: see `docs/LINUX.md` (VPS / Discord bot hosting, systemd example, cross-compile notes).

## Tests

The upstream test suite runs against Sol. Intentional differences from the stock runtime
are documented: `_G` aliases the global environment (as in Roblox), `_VERSION` reports the
genuine Luau version, and destroyed instances keep readable names.

## License

MPL-2.0, see `LICENSE.txt`. Luau is MIT licensed.
