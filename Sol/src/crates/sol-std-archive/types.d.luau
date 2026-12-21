--[=[
	@class ArchiveEntry

	One entry inside an opened archive, as returned by `Archive:list()`.

	- `name` -- The entry path inside the archive, with `\` separators
	  normalized to `/`. Directory entries usually end with a trailing `/`.
	- `size` -- The uncompressed size of the entry in bytes (`0` for
	  directories).
	- `isDir` -- Whether the entry is a directory.
]=]
export type ArchiveEntry = {
	name: string,
	size: number,
	isDir: boolean,
}

local Archive = {}

--[=[
	@within Archive
	@tag Method

	Lists every entry in the archive, in archive order.

	@return { ArchiveEntry } -- Every entry in the archive
]=]
function Archive.list(self: Archive): { ArchiveEntry }
	return nil :: any
end

--[=[
	@within Archive
	@tag Method

	Reads one entry into memory.

	The lookup accepts the name exactly as listed, with `/` or `\`
	separators, and ignores a trailing slash.

	### Errors

	Throws if the archive is closed, the entry does not exist, or the entry
	is a directory.

	@param name -- The entry path to read
	@return buffer -- The uncompressed entry contents
]=]
function Archive.read(self: Archive, name: string): buffer
	return nil :: any
end

--[=[
	@within Archive
	@tag Method

	Extracts one entry to an explicit destination path. Parent directories
	are created as needed. A directory entry creates a directory at
	`destPath`.

	### Errors

	Throws if the archive is closed, the entry does not exist, or the
	destination cannot be written.

	@param name -- The entry path to extract
	@param destPath -- Where to write the entry
]=]
function Archive.extract(self: Archive, name: string, destPath: string) end

--[=[
	@within Archive
	@tag Method

	Extracts every entry under `dir`, creating the directory if needed.

	Entry names are validated before anything is written: absolute paths
	(`/x`, `\x`, `C:\x`) and `..` traversal entries are rejected with
	`unsafe archive entry '<name>'`.

	### Errors

	Throws if the archive is closed, any entry name is unsafe, or a file
	cannot be written.

	@param dir -- The directory to extract into
]=]
function Archive.extractAll(self: Archive, dir: string) end

--[=[
	@within Archive
	@tag Method

	Closes the archive and releases its entries. Calling it again is a
	no-op; every other method throws `archive is closed` afterwards.
]=]
function Archive.close(self: Archive) end

--[=[
	@class Archive

	An opened archive. Returned by `archive.open`.
]=]
export type Archive = typeof(Archive)

local Writer = {}

--[=[
	@within Writer
	@tag Method

	Adds a file entry with the given contents.

	### Errors

	Throws if the writer is already finished.

	@param name -- The entry path inside the archive
	@param data -- The file contents, as a string or a Luau buffer
]=]
function Writer.add(self: Writer, name: string, data: string | buffer) end

--[=[
	@within Writer
	@tag Method

	Adds a directory entry.

	### Errors

	Throws if the writer is already finished.

	@param name -- The directory path inside the archive
]=]
function Writer.addDir(self: Writer, name: string) end

--[=[
	@within Writer
	@tag Method

	Reads a local file and adds it as an entry.

	### Errors

	Throws if the local file cannot be read or the writer is already
	finished.

	@param name -- The entry path inside the archive
	@param localPath -- The file on disk to read
]=]
function Writer.addFile(self: Writer, name: string, localPath: string) end

--[=[
	@within Writer
	@tag Method

	Writes the archive to the path given to `archive.create`.

	The call is idempotent: a second `finish()` is a no-op. Adding entries
	after finishing throws.

	### Errors

	Throws if the archive cannot be written to disk. On error the writer
	stays usable, so `finish()` may be retried.
]=]
function Writer.finish(self: Writer) end

--[=[
	@class Writer

	An archive being built. Returned by `archive.create`.
]=]
export type Writer = typeof(Writer)

--[=[
	@within archive
	@tag Type

	Archive container formats supported by `archive.create`:

	- `"zip"` -- ZIP, deflate-compressed.
	- `"tar"` -- Uncompressed POSIX tar.
	- `"tar.gz"` -- Gzip-compressed tar (`"tgz"` is accepted as an alias).
]=]
export type ArchiveFormat = "zip" | "tar" | "tar.gz"

--[=[
	@class archive

	Built-in library for reading, writing and extracting archives.

	Supports ZIP (deflate), tar and tar.gz. Formats are auto-detected by
	magic bytes when opening, not by file extension.

	### Example usage

	```lua
	local archive = require("@sol/archive")

	local writer = archive.create("bundle.zip", "zip")
	writer:add("hello.txt", "hello world")
	writer:addDir("nested")
	writer:addFile("nested/copy.txt", "local.txt")
	writer:finish()

	local bundle = archive.open("bundle.zip")
	for _, entry in bundle:list() do
		print(entry.name, entry.size, entry.isDir)
	end
	print(buffer.tostring(bundle:read("hello.txt")))
	bundle:extractAll("out")
	bundle:close()
	```
]=]
local archive = {}

--[=[
	@within archive
	@tag Function

	Opens an archive for reading, detecting zip, tar or tar.gz from its
	magic bytes.

	### Errors

	Throws if the file cannot be read or the bytes are not a supported
	archive.

	@param path -- The archive file to open
	@return Archive -- The opened archive
]=]
function archive.open(path: string): Archive
	return nil :: any
end

--[=[
	@within archive
	@tag Function

	Creates a writer for a new archive at `path`. Nothing is written until
	`Writer:finish()`.

	### Errors

	Throws if `format` is not a supported format.

	@param path -- The archive file to write
	@param format -- The container format to write
	@return Writer -- The archive writer
]=]
function archive.create(path: string, format: ArchiveFormat): Writer
	return nil :: any
end

--[=[
	@within archive
	@tag Function

	Builds a ZIP archive in memory.

	Accepts either a single string or buffer (stored as one entry named
	`data`), or a table mapping entry names to string/buffer contents. A
	table key ending in `/` or `\` becomes a directory entry and its value
	is ignored.

	@param input -- The entries to pack
	@return string -- The ZIP archive bytes
]=]
function archive.zip(input: string | buffer | { [string]: string | buffer }): string
	return nil :: any
end

--[=[
	@within archive
	@tag Function

	Extracts a ZIP archive held in memory.

	When the archive contains exactly one file, that file's contents are
	returned directly. Otherwise a table is returned with each file keyed by
	its entry name (and repeated at sequential integer indices); directory
	entries are omitted.

	### Errors

	Throws if `bytes` is not a valid ZIP archive.

	@param bytes -- The ZIP archive bytes
	@return string | { [any]: string } -- The single entry, or all file entries
]=]
function archive.unzip(bytes: string | buffer): string | { [any]: string }
	return nil :: any
end

return archive
