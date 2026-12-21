--[=[
	@class SqlValue

	A value crossing the SQLite boundary.

	Lua to SQLite:

	- `nil` -> NULL
	- `boolean` -> INTEGER `0` / `1`
	- `number` -> INTEGER when integral and in range, REAL otherwise
	- `string` -> TEXT
	- `buffer` -> BLOB

	SQLite to Lua (row values):

	- NULL -> `nil` (the column is absent from the row table)
	- INTEGER / REAL -> `number`
	- TEXT -> `string`
	- BLOB -> `buffer`
]=]
export type SqlValue = nil | boolean | number | string | buffer

--[=[
	@within Database
	@tag Type

	A single result row, mapping column name to value.

	NULL columns are absent from the table, since a Lua table cannot hold
	`nil` entries. When a query returns two columns with the same name, the
	later column wins.
]=]
export type Row = { [string]: SqlValue }

--[=[
	@within Database
	@tag Type

	Parameters for `Database:execute` and `Database:query`.

	Pass an array table for positional parameters (`?` or `?NNN`), or a
	single value for a one-parameter statement. Named parameters are not
	supported. Gaps in the array are bound as NULL, so `{ [2] = "x" }`
	binds NULL then `"x"`.
]=]
export type Params = { SqlValue } | SqlValue

local Database = {}

--[=[
	@within Database
	@tag Method

	Executes one SQL statement and returns the number of rows it changed,
	inserted or deleted (`sqlite3_changes`).

	Use `query` for statements that return rows (`SELECT`, `INSERT ...
	RETURNING`, ...): `execute` throws when the statement returns rows.

	### Example usage

	```lua
	local db = require("@sol/db")

	local conn = db.open(":memory:")
	conn:execute("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT)")
	local changed = conn:execute("INSERT INTO items (name) VALUES (?)", { "apple" })
	print(changed) -- 1
	```

	@param sql -- The SQL statement to execute
	@param params -- Optional parameter values
	@return number -- The number of affected rows
]=]
function Database.execute(self: Database, sql: string, params: Params?): number
	return nil :: any
end

--[=[
	@within Database
	@tag Method

	Executes one SQL statement and returns every result row as an array of
	row tables, keyed by column name.

	### Example usage

	```lua
	local rows = conn:query("SELECT * FROM items WHERE id > ?", { 0 })
	for _, row in rows do
		print(row.id, row.name)
	end
	```

	@param sql -- The SQL statement to execute
	@param params -- Optional parameter values
	@return { Row } -- Every result row, in order
]=]
function Database.query(self: Database, sql: string, params: Params?): { Row }
	return nil :: any
end

--[=[
	@within Database
	@tag Method

	Prepares a SQL statement for incremental use.

	The SQL is validated immediately; it is executed lazily, the first time
	the returned statement is stepped or its rows are read.

	@param sql -- The SQL statement to prepare
	@return Statement -- The prepared statement
]=]
function Database.prepare(self: Database, sql: string): Statement
	return nil :: any
end

--[=[
	@within Database
	@tag Method

	Returns the rowid of the most recent successful INSERT on this
	connection (`sqlite3_last_insert_rowid`).

	@return number -- The last inserted rowid
]=]
function Database.lastInsertRowId(self: Database): number
	return nil :: any
end

--[=[
	@within Database
	@tag Method

	Closes the connection. Closing an already-closed handle is a no-op, so
	this is safe to call more than once. Any statement still holding the
	handle will throw `database is closed` afterwards.

	The connection is also closed when the last reference to it is garbage
	collected.
]=]
function Database.close(self: Database): ()
	return nil :: any
end

--[=[
	@within Database
	@tag Method

	Runs `callback` inside a SQLite transaction and returns its result.

	The callback receives this database handle as its argument. If it
	returns normally the transaction is committed; if it throws, the
	transaction is rolled back and the error is re-thrown. Transactions do
	not nest: starting one inside another throws a SQLite error.

	### Example usage

	```lua
	local total = conn:transaction(function(c)
		c:execute("INSERT INTO items (name) VALUES (?)", { "one" })
		c:execute("INSERT INTO items (name) VALUES (?)", { "two" })
		return 2
	end)
	```

	@param callback -- The function to run inside the transaction
	@return T -- Whatever the callback returned
]=]
function Database.transaction<T>(self: Database, callback: (db: Database) -> T): T
	return nil :: any
end

export type Database = typeof(Database)

local Statement = {}

--[=[
	@within Statement
	@tag Method

	Binds parameter values for the next execution, discarding any result
	already materialized by `step` or `rows`.

	Accepts any number of values, matching the matrix in `SqlValue`. Bound
	values persist across `reset` and are cleared by `finalize`.

	@param ... -- The parameter values to bind
]=]
function Statement.bind(self: Statement, ...: SqlValue): ()
	return nil :: any
end

--[=[
	@within Statement
	@tag Method

	Executes the statement if needed, then returns the next row, or `nil`
	once every row has been returned.

	The result set is materialized on the first call after `bind` or
	`reset`, so later changes made by other statements do not show up
	mid-iteration.

	@return Row? -- The next row, if one remains
]=]
function Statement.step(self: Statement): Row?
	return nil :: any
end

--[=[
	@within Statement
	@tag Method

	Executes the statement if needed, then returns every remaining row and
	exhausts the statement.

	Called before any `step`, this is every row; called after one or more
	steps, it is the rows not yet consumed.

	@return { Row } -- The remaining rows, in order
]=]
function Statement.rows(self: Statement): { Row }
	return nil :: any
end

--[=[
	@within Statement
	@tag Method

	Rewinds the statement so it can be executed again. Bound parameters are
	kept, like `sqlite3_reset`.
]=]
function Statement.reset(self: Statement): ()
	return nil :: any
end

--[=[
	@within Statement
	@tag Method

	Releases the statement. Calling it more than once is a no-op; any later
	`bind`, `step`, `rows` or `reset` throws `statement is finalized`.
]=]
function Statement.finalize(self: Statement): ()
	return nil :: any
end

export type Statement = typeof(Statement)

local db = {}

--[=[
	@within DB
	@tag Function

	Opens a SQLite database.

	`:memory:` opens a private in-memory database; anything else is a file
	path, created if it does not exist. The path may be a SQLite URI since
	the underlying connection is opened with `SQLITE_OPEN_URI`.

	### Example usage

	```lua
	local db = require("@sol/db")

	local conn = db.open(":memory:")
	conn:execute("CREATE TABLE t (value INTEGER)")
	conn:close()
	```

	@param path -- The database file path or `:memory:`
	@return Database -- The open database handle
]=]
function db.open(path: string): Database
	return nil :: any
end

--[=[
	@within DB
	@tag Field

	Identifies this standard library module (`"sol-db"`).
]=]
db.version = "sol-db"

export type DB = typeof(db)

return db
