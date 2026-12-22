# Sol

**A standalone Luau runtime**

```sh
sol run script.luau       # run a script
sol build script.luau     # standalone executable
sol build --bundle a.luau b.luau   # bundle several modules into one script
sol list --json           # available globals and libraries
sol setup                 # type definitions for luau-lsp
sol                       # REPL
```

Libraries are required as `@sol/<name>`.

## Highlights

- **Roblox** - `@sol/roblox` instances, services, signals, enums and datatypes
  follow real engine semantics: dual-form tag methods, destroy semantics, `Changed`
  tokens, enum exactness, query selectors (`:in-radius`, attribute comparisons),
  `typeof` identity, and hundreds of pinned edge cases. `Enum` is available as a global.
- **Speed** - release profile at `opt-level = 3` with fat LTO and one codegen unit,
  Luau compiler optimization level 2 for every chunk, JIT on by default
  (`SOL_LUAU_JIT=0` disables), Roblox fast flags applied where the linked Luau declares
  them (`SOL_ROBLOX_FFLAGS=0` disables).
- **Standard library** - filesystem (incl. polling `fs.watch`, virtual filesystems,
  path helpers), networking (TCP/UDP sockets, DNS, URL encode/decode), process control,
  regex (named captures, iterators, callback replacement, glob), serialization and
  compression (json/jsonc/yaml/toml/csv/xml, zlib/gzip/deflate/zstd/brotli/lz4,
  base64/hex), hashing, DateTime parsing/formatting/arithmetic, task scheduling, stdio,
  and Roblox datatypes and place/model files.

## Building

Windows (MSVC):

```sh
cargo build --release -p sol
# -> target/release/sol.exe
```

## License

MPL-2.0, see `LICENSE.txt`. Luau is MIT licensed.
