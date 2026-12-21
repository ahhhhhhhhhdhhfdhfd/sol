--[=[
	@class Library

	A handle to a shared library loaded with `ffi.load`.

	The handle keeps the library loaded until it is closed. Functions
	returned by `get` hold the handle too, so they stay callable even after
	`close` is called, until they are garbage collected.

	### Example usage

	```lua
	local ffi = require("@sol/ffi")

	local kernel32 = ffi.load("kernel32.dll")
	local get_tick_count = kernel32:get("GetTickCount64", "L()")

	print(get_tick_count()) -- milliseconds since boot
	kernel32:close()
	```
]=]
local Library = {}

--[=[
	@within Library
	@tag Method
	@method get

	Resolves a symbol and returns a Lua function that calls it.

	The signature describes the native prototype, for example `i(i,i)` for
	`int f(int, int)`. See the `ffi` module documentation for the full list
	of type codes.

	The function performs the same argument conversion on every call, so a
	bad signature is rejected here, before any native code runs.

	### Errors

	- Throws if the signature is invalid or unsupported.
	- Throws if the library does not export `name`.
	- Throws if the library is closed.

	@param name -- The exported symbol name
	@param signature -- The native prototype, such as `i(i,i)`
	@return (...any) -> ...any -- A Lua function that calls the symbol
]=]
function Library.get(self: Library, name: string, signature: string): (...any) -> ...any
	return nil :: any
end

--[=[
	@within Library
	@tag Method
	@method has

	Returns whether the library exports a symbol called `name`.

	This only checks that the symbol resolves; it does not validate any
	signature.

	### Errors

	Throws if the library is closed.

	@param name -- The exported symbol name
	@return boolean -- Whether the symbol exists
]=]
function Library.has(self: Library, name: string): boolean
	return nil :: any
end

--[=[
	@within Library
	@tag Method
	@method close

	Releases the library handle.

	Idempotent: closing an already closed library does nothing. Functions
	obtained before closing keep the library loaded until they are garbage
	collected.

	@return () -- No values
]=]
function Library.close(self: Library): ()
	return nil :: any
end

--[=[
	@within Library
	@tag Field

	The path the library was loaded from, exactly as passed to `ffi.load`.

	Still readable after `close`.

	@type string
]=]
Library.path = (nil :: any) :: string

export type Library = typeof(Library)

--[=[
	@class ffi

	Built-in library for calling native code in shared libraries.

	This is a low-level escape hatch: it deliberately has no sandbox.

	### Safety

	- **Bad signatures and pointers can crash the process.** The signature
	  must match the real C prototype; passing a wrong type, a stale
	  pointer or a pointer to the wrong object is undefined behavior, not a
	  Lua error.
	- Calls run synchronously on the thread executing the Lua state and
	  never yield. A slow native function blocks every other Lua task for
	  its duration.
	- A `p` or `s` argument may be a Lua string. The string is copied to a
	  NUL-terminated C string and kept alive for the duration of the call,
	  so the callee must not retain the pointer.
	- Pointers returned as `p` are raw light userdata addresses. The
	  library does not own the memory they point at; if the native side
	  frees it, the value becomes dangling.
	- Only 64-bit targets are supported for calls.

	### Signature strings

	A signature is one return type code followed by a parenthesized,
	comma separated argument list, for example `i(i,i)` or `v()`.
	Whitespace is ignored. At most 4 arguments are supported.

	Return type codes:

	- `v` -- no return value
	- `i` -- int32, returned as a Lua integer
	- `I` -- uint32, returned as a Lua integer
	- `l` -- int64, returned as a Lua integer
	- `L` -- uint64, returned as a Lua integer, or a number when it does
	  not fit in a signed 64-bit integer
	- `f` -- float32, returned as a Lua number
	- `d` -- float64, returned as a Lua number
	- `p` -- pointer, returned as light userdata
	- `s` -- NUL terminated string, returned as a Lua string, or `nil`
	  when the pointer is NULL

	Argument type codes:

	- `i` -- int32, accepts an integer in `[-2147483648, 2147483647]`
	- `I` -- uint32, accepts an integer in `[0, 4294967295]`
	- `l` -- int64, accepts a Lua integer
	- `L` -- uint64, accepts a non-negative Lua integer
	- `f` -- float32, accepts a number
	- `d` -- float64, accepts a number
	- `p` -- pointer, accepts light userdata, a string (pinned for the
	  call), or `nil` for NULL
	- `s` -- C string, accepts a string (pinned for the call) or `nil`
	  for NULL

	Examples: `i(i,i)`, `d(d)`, `v()`, `p(s)`, `s(p)`, `L()`.

	Codes describe the actual C type size, not its spelling: on Windows
	`long` is 32-bit, so use `i`/`I` for it. Struct-by-value arguments and
	returns, and variadic functions, are not supported.

	### Example usage

	```lua
	local ffi = require("@sol/ffi")

	local libc = ffi.load("libc.so.6")
	local strlen = libc:get("strlen", "L(p)")

	print(strlen("hello")) -- 5

	libc:close()
	```
]=]
local ffi = {}

--[=[
	@within ffi
	@tag Function

	Loads a shared library, such as `kernel32.dll` on Windows or
	`libc.so.6` on Linux.

	The path is passed to the platform loader (`LoadLibrary` / `dlopen`),
	so the platform's normal search rules apply for names without a
	directory.

	### Errors

	Throws if the library cannot be loaded.

	@param path -- The library path or file name
	@return Library -- The loaded library handle
]=]
function ffi.load(path: string): Library
	return nil :: any
end

return ffi
