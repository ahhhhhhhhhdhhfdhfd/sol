export type Color =
	"reset"
	| "black"
	| "red"
	| "green"
	| "yellow"
	| "blue"
	| "purple"
	| "cyan"
	| "white"
export type Style = "reset" | "bold" | "dim"

type Validator = (value: any) -> boolean

type PromptFn = (
	(() -> string)
	& ((kind: "text", message: string?, defaultOrOptions: string?, validator: Validator?) -> string)
	& ((kind: "confirm", message: string, defaultOrOptions: boolean?) -> boolean)
	& ((kind: "select", message: string?, defaultOrOptions: { string }) -> number?)
	& ((kind: "multiselect", message: string?, defaultOrOptions: { string }) -> { number }?)
)

--[=[
	@within Stdio
	@function prompt
	@tag must_use

	Prompts for user input using the wanted kind of prompt:

	* `"text"` - Prompts for a plain text string from the user
	* `"confirm"` - Prompts the user to confirm with y / n (yes / no)
	* `"select"` - Prompts the user to select *one* value from a list
	* `"multiselect"` - Prompts the user to select *one or more* values from a list
	* `nil` - Equivalent to `"text"` with no extra arguments

	@param kind The kind of prompt to use
	@param message The message to show the user
	@param defaultOrOptions The default value for the prompt, or options to choose from for selection prompts
	@param validator Optional callback that receives the answer; returning `false` or `nil` re-prompts
]=]
local prompt: PromptFn = function(kind: any, message: any, defaultOrOptions: any)
	return nil :: any
end

--[=[
	@class Stdio

	Built-in standard input / output & utility functions

	### Example usage

	```lua
	local stdio = require("@sol/stdio")

	-- Prompting the user for basic input
	local text: string = stdio.prompt("text", "Please write some text")
	local confirmed: boolean = stdio.prompt("confirm", "Please confirm this action")

	-- Writing directly to stdout or stderr, without the auto-formatting of print/warn/error
	stdio.write("Hello, ")
	stdio.write("World! ")
	stdio.write("All on the same line")
	stdio.ewrite("\nAnd some error text, too")

	-- Reading a single line from stdin
	local line = stdio.readLine()

	-- Reading the entire input from stdin
	local input = stdio.readToEnd()
	```
]=]
local stdio = {}

stdio.prompt = prompt

--[=[
	@within Stdio
	@tag must_use

	Return an ANSI string that can be used to modify the persistent output color.

	Pass `"reset"` to get a string that can reset the persistent output color.

	### Example usage

	```lua
	stdio.write(stdio.color("red"))
	print("This text will be red")
	stdio.write(stdio.color("reset"))
	print("This text will be normal")
	```

	@param color The color to use
	@return A printable ANSI string
]=]
function stdio.color(color: Color): string
	return nil :: any
end

--[=[
	@within Stdio
	@tag must_use

	Return an ANSI string that can be used to modify the persistent output style.

	Pass `"reset"` to get a string that can reset the persistent output style.

	### Example usage

	```lua
	stdio.write(stdio.style("bold"))
	print("This text will be bold")
	stdio.write(stdio.style("reset"))
	print("This text will be normal")
	```

	@param style The style to use
	@return A printable ANSI string
]=]
function stdio.style(style: Style): string
	return nil :: any
end

--[=[
	@within Stdio
	@tag must_use

	Return an ANSI string that can be used to modify the persistent output color,
	but only when stdout is connected to a terminal. Returns an empty string otherwise.

	@param color The color to use
	@return A printable ANSI string, or an empty string when not a terminal
]=]
function stdio.colorTty(color: Color): string
	return nil :: any
end

--[=[
	@within Stdio
	@tag must_use

	Return an ANSI string that can be used to modify the persistent output style,
	but only when stdout is connected to a terminal. Returns an empty string otherwise.

	@param style The style to use
	@return A printable ANSI string, or an empty string when not a terminal
]=]
function stdio.styleTty(style: Style): string
	return nil :: any
end

--[=[
	@within Stdio
	@tag must_use

	Removes ANSI escape sequences (colors, styles, cursor movement, OSC titles)
	from the given string. All other bytes, including multi-byte UTF-8, are kept.

	@param text The string to strip
	@return The string without ANSI escape sequences
]=]
function stdio.stripAnsi(text: string): string
	return nil :: any
end

--[=[
	@within Stdio
	@tag must_use

	Returns whether each standard stream is connected to a terminal (TTY).

	@return A table with `stdin`, `stdout`, and `stderr` boolean fields
]=]
function stdio.isTerminal(): { stdin: boolean, stdout: boolean, stderr: boolean }
	return nil :: any
end

--[=[
	@within Stdio
	@tag must_use

	Formats arguments into a human-readable string with syntax highlighting for tables.

	@param ... The values to format
	@return The formatted string
]=]
function stdio.format(...: any): string
	return nil :: any
end

--[=[
	@within Stdio

	Writes values directly to stdout, without any newline.

	Values are formatted like `print`: each one goes through `tostring`
	(honoring `__tostring`) and they are joined with a single tab.

	@param ... The values to write to stdout
]=]
function stdio.write(...: any) end

--[=[
	@within Stdio

	Writes values directly to stderr, without any newline.

	Values are formatted like `print`: each one goes through `tostring`
	(honoring `__tostring`) and they are joined with a single tab.

	@param ... The values to write to stderr
]=]
function stdio.ewrite(...: any) end

--[=[
	@within Stdio

	Flushes the stdout buffer.

	@yields
]=]
function stdio.flush() end

--[=[
	@within Stdio

	Flushes the stderr buffer.

	@yields
]=]
function stdio.eflush() end

--[=[
    @within Stdio
    @tag must_use

    Reads a single line from stdin.

    If stdin is closed, returns all input up until its closure.

    @return The input from stdin
]=]
function stdio.readLine(): string
	return nil :: any
end

--[=[
    @within Stdio
    @tag must_use

    Reads the entire input from stdin.

    @return The input from stdin
]=]
function stdio.readToEnd(): string
	return nil :: any
end

--[=[
    @within Stdio
    @tag must_use

    Reads the entire input from stdin. Alias of `readToEnd`.

    @return The input from stdin
]=]
function stdio.readAll(): string
	return nil :: any
end

--[=[
    @within Stdio
    @tag must_use

    Reads a single line from stdin and converts it with `tonumber`.

    @return The parsed number, or `nil` if the line is not a number
]=]
function stdio.readNumber(): number?
	return nil :: any
end

return stdio
