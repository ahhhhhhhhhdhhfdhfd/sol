--[=[
	@class RegexMatch

	A match from a regular expression.

	Contains the following values:

	- `start` -- The start index of the match in the original string.
	- `finish` -- The end index of the match in the original string.
	- `text` -- The text that was matched.
	- `len` -- The length of the text that was matched.
]=]
local RegexMatch = {
	start = 0,
	finish = 0,
	text = "",
	len = 0,
}

export type RegexMatch = typeof(RegexMatch)

local RegexCaptures = {}

function RegexCaptures.get(self: RegexCaptures, index: number): RegexMatch?
	return nil :: any
end

function RegexCaptures.group(self: RegexCaptures, group: string): RegexMatch?
	return nil :: any
end

--[=[
	@within RegexCaptures
	@tag Method
	@method toTable

	Returns all capture groups as a plain table.

	Numbered groups are stored under numeric keys (`[0]` is the full match),
	and named groups are stored under their name as well.

	@return { [any]: RegexMatch } -- The capture groups as a table
]=]
function RegexCaptures.toTable(self: RegexCaptures): { [any]: RegexMatch }
	return nil :: any
end

function RegexCaptures.format(self: RegexCaptures, format: string): string
	return nil :: any
end

--[=[
	@class RegexCaptures

	Capture groups from a single match of a regular expression.

	The length operator (`#`) returns the number of numbered and named capture
	groups, not including the full match, which can be retrieved using `get(0)`.
]=]
export type RegexCaptures = typeof(setmetatable(
	{} :: {
		--[=[
			@within RegexCaptures
			@tag Method
			@method get

			Returns the match for the capture group at the given index, if one exists.

			Index `0` is the full match, and index `1` is the first capture group.

			@param index -- The index of the capture group to get
			@return RegexMatch -- The match, if one exists
		]=]

		get: (self: RegexCaptures, index: number) -> RegexMatch?,

		--[=[
			@within RegexCaptures
			@tag Method
			@method group

			Returns the match for the given named match group, if one exists.

			Named groups are written as `(?<name>...)` or `(?P<name>...)` in the pattern.

			@param group -- The name of the group to get
			@return RegexMatch -- The match, if one exists
		]=]
		group: (self: RegexCaptures, group: string) -> RegexMatch?,

		--[=[
			@within RegexCaptures
			@tag Method
			@method format

			Formats the captures using the given format string.

			### Example usage

			```lua
			local regex = require("@sol/regex")

			local re = regex.new("(?<day>[0-9]{2})-(?<month>[0-9]{2})-(?<year>[0-9]{4})")

			local caps = re:captures("On 14-03-2010, I became a Tenneessee lamb.");
			assert(caps ~= nil, "Example pattern should match example text")

			local formatted = caps:format("year=$year, month=$month, day=$day")
			print(formatted) -- "year=2010, month=03, day=14"
			```

			@param format -- The format string to use
			@return string -- The formatted string
		]=]
		format: (self: RegexCaptures, format: string) -> string,
	},
	{} :: {
		__len: (self: RegexCaptures) -> number,
	}
))

--[=[
	@within Regex
	@tag Type

	A match collected by `collectMatches`, with the full match and its
	capture groups. Capture groups are keyed by index and by name.
]=]
export type CollectedMatch = {
	match: RegexMatch,
	captures: { [any]: RegexMatch },
}

--[=[
	@within Regex
	@tag Type

	Options for `regex.new`, all defaulting to `false`:

	- `caseInsensitive` -- Match without regard to case.
	- `multiLine` -- Make `^` and `$` match at line boundaries.
	- `dotAll` -- Make `.` also match newlines.
]=]
export type RegexOptions = {
	caseInsensitive: boolean?,
	multiLine: boolean?,
	dotAll: boolean?,
}

--[=[
	@within Regex
	@tag Type

	Callback used by `replaceAll`, receiving the full match text and a table
	of capture groups keyed by index and by name. Returning `nil` keeps the
	matched text unchanged.
]=]
export type ReplaceCallback = (matched: string, captures: { [any]: string }) -> string?

local Regex = {}

--[=[
	@within Regex
	@tag Method

	Check if the given text matches the regular expression.

	This method may be slightly more efficient than calling `find`
	if you only need to know if the text matches the pattern.

	@param text -- The text to search
	@return boolean -- Whether the text matches the pattern
]=]
function Regex.isMatch(self: Regex, text: string): boolean
	return nil :: any
end

--[=[
	@within Regex
	@tag Method

	Finds the first match in the given text.

	Returns `nil` if no match was found.

	@param text -- The text to search
	@return RegexMatch? -- The match object
]=]
function Regex.find(self: Regex, text: string): RegexMatch?
	return nil :: any
end

--[=[
	@within Regex
	@tag Method

	Finds every match in the given text.

	Matches are returned as an ordered table, left to right.

	@param text -- The text to search
	@return { RegexMatch } -- Every match, in order
]=]
function Regex.findIter(self: Regex, text: string): { RegexMatch }
	return nil :: any
end

--[=[
	@within Regex
	@tag Method

	Finds the first match in the given text, and returns its capture groups as a `RegexCaptures` object.

	Returns `nil` if no match was found.

	@param text -- The text to search
	@return RegexCaptures? -- The captures object
]=]
function Regex.captures(self: Regex, text: string): RegexCaptures?
	return nil :: any
end

--[=[
	@within Regex
	@tag Method

	Finds every match in the given text together with its capture groups.

	Each entry has a `match` field and a `captures` field, where capture
	groups are keyed by index and by name. Entries are ordered, left to right.

	@param text -- The text to search
	@return { CollectedMatch } -- Every match with its captures, in order
]=]
function Regex.collectMatches(self: Regex, text: string): { CollectedMatch }
	return nil :: any
end

--[=[
	@within Regex
	@tag Method

	Returns the names of every named capture group in the pattern, in order.

	@return { string } -- The group names
]=]
function Regex.captureNames(self: Regex): { string }
	return nil :: any
end

--[=[
	@within Regex
	@tag Method

	Splits the given text using the regular expression.

	@param text -- The text to split
	@return { string } -- The split text
]=]
function Regex.split(self: Regex, text: string): { string }
	return nil :: any
end

--[=[
	@within Regex
	@tag Method

	Replaces the first match in the given text with the given replacer string.

	The replacer may refer to capture groups with `$1` or `$name`.

	@param haystack -- The text to search
	@param replacer -- The string to replace matches with
	@return string -- The text with the first match replaced
]=]
function Regex.replace(self: Regex, haystack: string, replacer: string): string
	return nil :: any
end

--[=[
	@within Regex
	@tag Method

	Replaces all matches in the given text.

	When the replacer is a string it may refer to capture groups with `$1`
	or `$name`. When it is a function it is called once per match with the
	matched text and a table of capture groups, and must return the
	replacement string, or `nil` to keep the matched text unchanged.

	@param haystack -- The text to search
	@param replacer -- The string or function to replace matches with
	@return string -- The text with all matches replaced
]=]
function Regex.replaceAll(self: Regex, haystack: string, replacer: string | ReplaceCallback): string
	return nil :: any
end

export type Regex = typeof(Regex)

--[=[
	@class Regex

	Built-in library for regular expressions

	### Example usage

	```lua
	local Regex = require("@sol/regex")

	local re = Regex.new("(\\w+), (\\w+)!")

	if re:isMatch("hello, world!") then
		print("Matched!")
	end

	local caps = re:captures("hello, world! hello, again!")

	print(#caps) -- 2
	print(caps:get(1).text) -- "hello"
	print(caps:get(2).text) -- "world"
	print(caps:get(3)) -- nil
	```
]=]
local regex = {}

--[=[
	@within Regex
	@tag Constructor

	Creates a new `Regex` from a given string pattern.

	The optional `options` table enables flags, see `RegexOptions`.
	The compiled pattern is shared between every reference to the
	returned object, so it is compiled exactly once.

	### Errors

	This constructor throws an error if the given pattern is invalid.

	@param pattern -- The string pattern to use
	@param options -- Optional flags for the pattern
	@return Regex -- The new Regex object
]=]
function regex.new(pattern: string, options: RegexOptions?): Regex
	return nil :: any
end

--[=[
	@within Regex
	@tag Function

	Escapes every regular-expression metacharacter in the given text, so the
	result matches the text literally.

	@param text -- The text to escape
	@return string -- The escaped text
]=]
function regex.escape(text: string): string
	return nil :: any
end

local glob = {}

--[=[
	@within Glob
	@tag Function

	Matches a path against a glob pattern.

	Supported syntax: `*` (any characters except a separator), `**` (any
	characters, crossing separators), `**/` (zero or more path segments),
	`?` (one non-separator character), `[abc]` / `[a-z]` / `[!abc]`
	(character classes), and `{a,b}` (alternation, nestable). Both `/`
	and `\` are treated as path separators.

	@param pattern -- The glob pattern
	@param path -- The path to test
	@return boolean -- Whether the path matches the pattern
]=]
function glob.match(pattern: string, path: string): boolean
	return nil :: any
end

--[=[
	@within Regex
	@tag Field

	Glob matching helpers, available as `regex.glob`.
]=]
export type Glob = typeof(glob)

regex.glob = glob

return regex
