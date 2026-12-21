--!nocheck

local DateTime = require("@sol/datetime")
type DateTime = DateTime.DateTime

export type MetadataKind = "file" | "dir"

--[=[
	@interface MetadataPermissions
	@within FS

	Permissions for the given file or directory.

	This is a dictionary that will contain the following values:

	* `readOnly` - If the target path is read-only or not
]=]
export type MetadataPermissions = {
	readOnly: boolean,
}

-- FIXME: We lose doc comments here below in Metadata because of the union type

--[=[
	@interface Metadata
	@within FS

	Metadata for the given file or directory.

	This is a dictionary that will contain the following values:

	* `kind` - If the target path is a `file`, `dir` or `symlink`
	* `exists` - If the target path exists
	* `createdAt` - The timestamp represented as a `DateTime` object at which the file or directory was created
	* `modifiedAt` - The timestamp represented as a `DateTime` object at which the file or directory was last modified
	* `accessedAt` - The timestamp represented as a `DateTime` object at which the file or directory was last accessed
	* `permissions` - Current permissions for the file or directory

	Note that timestamps are relative to the unix epoch, and
	may not be accurate if the system clock is not accurate.
]=]
export type Metadata =
	{
		kind: "file",
		exists: true,
		size: number,
		createdAt: DateTime,
		modifiedAt: DateTime,
		accessedAt: DateTime,
		permissions: MetadataPermissions,
	}
	| {
		kind: "dir",
		exists: true,
		size: nil,
		createdAt: DateTime,
		modifiedAt: DateTime,
		accessedAt: DateTime,
		permissions: MetadataPermissions,
	}
	| {
		kind: nil,
		exists: false,
		size: nil,
		createdAt: nil,
		modifiedAt: nil,
		accessedAt: nil,
		permissions: nil,
	}

--[=[
	@interface WriteOptions
	@within FS

	Options for filesystem APIs what write to files and/or directories.

	This is a dictionary that may contain one or more of the following values:

	* `overwrite` - If the target path should be overwritten or not, in the case that it already exists
]=]
export type WriteOptions = {
	overwrite: boolean?,
}

--[=[
	@interface ReadOptions
	@within FS

	Options for filesystem APIs that read files.

	This is a dictionary that may contain one or more of the following values:

	* `as` - What to return the contents as, `"string"` (default) or `"buffer"`
]=]
export type ReadOptions = {
	as: ("string" | "buffer")?,
}

--[=[
	@interface FileChange
	@within FS

	A single change reported by a polling watcher.

	* `path` - Absolute path of the entry that changed
	* `kind` - One of `"created"`, `"modified"` or `"deleted"`
]=]
export type FileChange = {
	path: string,
	kind: "created" | "modified" | "deleted",
}

--[=[
	@interface Watcher
	@within FS

	A polling watcher returned by `fs.watch`. There are no OS notifications;
	each call re-walks the tree and diffs mtime + size against the previous
	snapshot.
]=]
export type Watcher = {
	changed: (self: Watcher) -> boolean,
	poll: (self: Watcher) -> { FileChange },
	close: (self: Watcher) -> (),
}

--[=[
	@class FS

	Built-in library for filesystem access

	### Example usage

	```lua
	local fs = require("@sol/fs")

	-- Reading a file
	local myTextFile: string = fs.readFile("myFileName.txt")

	-- Reading entries (files & dirs) in a directory
	for _, entryName in fs.readDir("myDirName") do
		if fs.isFile("myDirName/" .. entryName) then
			print("Found file " .. entryName)
		elseif fs.isDir("myDirName/" .. entryName) then
			print("Found subdirectory " .. entryName)
		end
	end
	```
]=]
local fs = {}

--[=[
	@within FS
	@tag must_use

	Reads a file at `path`.

	An error will be thrown in the following situations:

	* `path` does not point to an existing file.
	* The current process lacks permissions to read the file.
	* Some other I/O error occurred.

	@param path The path to the file to read
	@return The contents of the file
]=]
function fs.readFile(path: string): string
	return nil :: any
end

--[=[
	@within FS
	@tag must_use

	Reads entries in a directory at `path`.

	An error will be thrown in the following situations:

	* `path` does not point to an existing directory.
	* The current process lacks permissions to read the contents of the directory.
	* Some other I/O error occurred.

	@param path The directory path to search in
	@return A list of files & directories found
]=]
function fs.readDir(path: string): { string }
	return {}
end

--[=[
	@within FS

	Writes to a file at `path`.

	An error will be thrown in the following situations:

	* The file's parent directory does not exist.
	* The current process lacks permissions to write to the file.
	* Some other I/O error occurred.

	@param path The path of the file
	@param contents The contents of the file
]=]
function fs.writeFile(path: string, contents: buffer | string) end

--[=[
	@within FS

	Creates a directory and its parent directories if they are missing.

	An error will be thrown in the following situations:

	* `path` already points to an existing file or directory.
	* The current process lacks permissions to create the directory or its missing parents.
	* Some other I/O error occurred.

	@param path The directory to create
]=]
function fs.writeDir(path: string) end

--[=[
	@within FS

	Removes a file.

	An error will be thrown in the following situations:

	* `path` does not point to an existing file.
	* The current process lacks permissions to remove the file.
	* Some other I/O error occurred.

	@param path The file to remove
]=]
function fs.removeFile(path: string) end

--[=[
	@within FS

	Removes a directory and all of its contents.

	An error will be thrown in the following situations:

	* `path` is not an existing and empty directory.
	* The current process lacks permissions to remove the directory.
	* Some other I/O error occurred.

	@param path The directory to remove
]=]
function fs.removeDir(path: string) end

--[=[
	@within FS
	@tag must_use

	Gets metadata for the given path.

	An error will be thrown in the following situations:

	* The current process lacks permissions to read at `path`.
	* Some other I/O error occurred.

	@param path The path to get metadata for
	@return Metadata for the path
]=]
function fs.metadata(path: string): Metadata
	return nil :: any
end

--[=[
	@within FS
	@tag must_use

	Checks if a given path is a file.

	An error will be thrown in the following situations:

	* The current process lacks permissions to read at `path`.
	* Some other I/O error occurred.

	@param path The file path to check
	@return If the path is a file or not
]=]
function fs.isFile(path: string): boolean
	return nil :: any
end

--[=[
	@within FS
	@tag must_use

	Checks if a given path is a directory.

	An error will be thrown in the following situations:

	* The current process lacks permissions to read at `path`.
	* Some other I/O error occurred.

	@param path The directory path to check
	@return If the path is a directory or not
]=]
function fs.isDir(path: string): boolean
	return nil :: any
end

--[=[
	@within FS

	Moves a file or directory to a new path.

	Throws an error if a file or directory already exists at the target path.
	This can be bypassed by passing `true` as the third argument, or a dictionary of options.
	Refer to the documentation for `WriteOptions` for specific option keys and their values.

	An error will be thrown in the following situations:

	* The current process lacks permissions to read at `from` or write at `to`.
	* The new path exists on a different mount point.
	* Some other I/O error occurred.

	@param from The path to move from
	@param to The path to move to
	@param overwriteOrOptions Options for the target path, such as if should be overwritten if it already exists
]=]
function fs.move(from: string, to: string, overwriteOrOptions: (boolean | WriteOptions)?) end

--[=[
	@within FS

	Copies a file or directory recursively to a new path.

	Throws an error if a file or directory already exists at the target path.
	This can be bypassed by passing `true` as the third argument, or a dictionary of options.
	Refer to the documentation for `WriteOptions` for specific option keys and their values.

	An error will be thrown in the following situations:

	* The current process lacks permissions to read at `from` or write at `to`.
	* Some other I/O error occurred.

	@param from The path to copy from
	@param to The path to copy to
	@param overwriteOrOptions Options for the target path, such as if should be overwritten if it already exists
]=]
function fs.copy(from: string, to: string, overwriteOrOptions: (boolean | WriteOptions)?) end

--[=[
	@within FS
	@tag must_use

	Reads a file at `path` through a buffered fast path - one open, one
	allocation sized from the file metadata, one read loop. The memory-map
	shape without a memory map. Shares its read core with `fs.readFile`;
	this one is blocking (no async dispatch).

	An error will be thrown in the following situations:

	* `path` does not point to an existing file.
	* The current process lacks permissions to read the file.
	* Some other I/O error occurred.

	@param path The path to the file to read
	@param options What to return the contents as - `true` or `{ as = "buffer" }` for a buffer, string otherwise
	@return The contents of the file
]=]
function fs.read_mmap(path: string, options: (boolean | ReadOptions)?): (string | buffer)
	return nil :: any
end

--[=[
	@within FS
	@tag must_use

	Reads a file once and returns an iterator over its lines, split on `\n`
	with trailing `\r` stripped. Usable directly in a generic `for`. The
	whole file is buffered up front.

	An error will be thrown in the following situations:

	* `path` does not point to an existing file.
	* The current process lacks permissions to read the file.
	* Some other I/O error occurred.

	@param path The path to the file to read
	@return An iterator yielding one line per call, then nil
]=]
function fs.read_lines(path: string): () -> string?
	return nil :: any
end

--[=[
	@within FS
	@tag must_use

	Creates a polling watcher for a file or directory tree.

	No OS notifications are used - each `:changed()` / `:poll()` re-walks the
	tree and diffs mtime + size against the previous snapshot. The snapshot
	is taken at creation. `:changed()` refreshes and reports whether anything
	is pending; `:poll()` refreshes and drains the pending list; `:close()`
	stops watching. The optional callback is called with the change list on
	every refresh that found changes.

	@param path The file or directory to watch
	@param callback Optional callback receiving the list of changes
	@return A watcher object
]=]
function fs.watch(path: string, callback: ((changes: { FileChange }) -> ())?): Watcher
	return nil :: any
end

--[=[
	@within FS

	Mounts a table of `{ [path] = contents }` over read paths, replacing any
	previous mount. Passing `nil` unmounts. Entries are consulted by
	`fs.vfs_read`.

	@param mount The table to mount, or nil to unmount
]=]
function fs.mount_vfs(mount: { [string]: string }?) end

--[=[
	@within FS
	@tag must_use

	Reads a path through the mounted VFS when an entry matches - the exact
	key first, then the normalized key - falling back to the real filesystem.

	An error will be thrown in the following situations:

	* A matching VFS entry is not a string.
	* No entry matches and the file cannot be read from disk.

	@param path The path to read
	@return The contents of the file
]=]
function fs.vfs_read(path: string): string
	return nil :: any
end

--[=[
	@within FS
	@tag must_use

	Joins path segments with the platform separator. Purely string-based -
	a later absolute segment does not reset the result.

	@param ... The segments to join
	@return The joined path
]=]
function fs.join(...: string): string
	return nil :: any
end

--[=[
	@within FS
	@tag must_use

	Lexically normalizes a path - resolves `.` and `..`, collapses repeated
	separators, keeps the root. No filesystem access.

	@param path The path to normalize
	@return The normalized path
]=]
function fs.normalize(path: string): string
	return nil :: any
end

--[=[
	@within FS
	@tag must_use

	Makes a path absolute against the working directory. Does not resolve
	symlinks and does not require the path to exist.

	@param path The path to make absolute
	@return The absolute path
]=]
function fs.absolute(path: string): string
	return nil :: any
end

--[=[
	@within FS
	@tag must_use

	Computes the lexical relative path from one path to another.

	@param from The path to start from
	@param to The path to reach
	@return The relative path
]=]
function fs.relative(from: string, to: string): string
	return nil :: any
end

--[=[
	@within FS
	@tag must_use

	Returns the extension of the final component, including the dot, or an
	empty string when there is none.

	@param path The path to inspect
	@return The extension
]=]
function fs.extname(path: string): string
	return nil :: any
end

--[=[
	@within FS
	@tag must_use

	Returns the final component of a path - the file or directory name.

	@param path The path to inspect
	@return The final component
]=]
function fs.basename(path: string): string
	return nil :: any
end

--[=[
	@within FS
	@tag must_use

	Returns the parent directory of a path, or `.` when there is none.

	@param path The path to inspect
	@return The parent directory
]=]
function fs.dirname(path: string): string
	return nil :: any
end

return fs
