--[=[
	@class Thread

	Native worker threads and parallel VM execution.

	Every worker owns its own Lua VM, so jobs truly run in parallel, but values
	crossing a VM boundary are copied: only nil, booleans, numbers, strings and
	tables can be passed. Functions, threads and userdata cannot, and table
	identity, shared references and cycles are not preserved.

	Worker VMs are reused between jobs: a worker's globals can persist from one
	job to the next, but nothing is shared between workers or with this VM, and
	no job should rely on another job's leftovers. Workers do not inherit this
	VM's globals or `require`. Each job starts with the standard Luau libraries
	plus a `thread` global exposing the cross-VM primitives of this module
	(`atomic`, `shared_atomic` and `channel`); `pool` and `parallel` are not
	available inside a job, so jobs cannot spawn more workers.

	### Example usage

	```lua
	local thread = require("@sol/thread")

	local pool = thread.pool(4)
	local job = pool:submit([[
		local args = ...
		local total = 0
		for i = 1, args.n do
			total += i
		end
		return total
	]], { n = 100 })

	print(job:join()) -- 5050
	pool:close()
	```
]=]
local thread = {}

--[=[
	@class Job
	@within Thread

	A handle to one queued execution, returned by `Pool:submit`.
]=]
local Job = {}

--[=[
	@within Job

	Waits for the job to finish and returns its result.

	The source chunk's first return value is copied back to this VM. If the
	chunk failed or the worker panicked, this raises an error with the worker's
	message.
]=]
function Job:join(): any
	return nil :: any
end

--[=[
	@class Pool
	@within Thread

	A fixed set of native worker threads sharing one job queue.
]=]
local Pool = {}

--[=[
	@within Pool

	Queues a job and returns its handle.

	`source` is a Luau chunk executed in a fresh worker VM. It receives `args`
	(if given) as its single argument, so read it with `local args = ...`.
	Only the first return value is copied back.

	@param source The Luau source to run
	@param args A value (usually a table) passed to the chunk as its single argument
	@return A handle to the queued job
]=]
function Pool:submit(source: string, args: any?): Job
	return nil :: any
end

--[=[
	@within Pool

	Runs `source` once per element of `list`, in parallel across the pool's
	workers, and waits for all of them.

	Each element is passed to the chunk as its single argument. Results are
	returned in the same order as `list`, regardless of completion order.
	Only the first return value of each run is kept.

	If any run fails, this waits for the remaining runs and then raises the
	first error (by list index).

	@param source The Luau source to run
	@param list The values to run the source on
	@return The results, in list order
]=]
function Pool:map(source: string, list: { any }): { any }
	return nil :: any
end

--[=[
	@within Pool

	Waits for every job queued with `Pool:submit` and raises the first error
	among them, if any.

	Jobs started by `Pool:map` are already waited on by `map` itself.
]=]
function Pool:join() end

--[=[
	@within Pool

	Returns the number of worker threads in this pool.
]=]
function Pool:size(): number
	return 0
end

--[=[
	@within Pool

	Stops accepting jobs, waits for the queued ones to finish and shuts the
	workers down.

	Calling this twice is harmless (the second call waits for the first).
	Submitting after it raises an error.
]=]
function Pool:close() end

--[=[
	@within Thread

	Creates a pool of worker threads.

	@param size Number of workers, from 1 to 64; defaults to the machine's available parallelism
	@return The new pool
]=]
function thread.pool(size: number?): Pool
	return nil :: any
end

--[=[
	@within Thread

	Runs something `count` times and returns the results in index order.

	When `source` is a string it runs on real worker threads, each invocation
	receiving its 1-based index as its single argument.

	When `source` is a function it runs in the calling VM, one call at a time:
	Lua closures cannot cross a VM boundary, so pass source code as a string if
	you need true parallelism. The function also receives the index.

	@param source Luau source code (parallel) or a function (calling VM only)
	@param count How many times to run it (1 to 1,000,000); defaults to the machine's available parallelism. At most 64 worker threads are used
	@return The results, in index order
]=]
function thread.parallel(source: string | ((index: number) -> any), count: number?): { any }
	return nil :: any
end

--[=[
	@class Atomic
	@within Thread

	A shared signed 64-bit atomic integer.

	Atomics created with `thread.atomic` are private to the VM that made them.
	Use `thread.shared_atomic` to share one between VMs by name.

	Lua numbers are doubles, so values above 2^53 lose precision on the Lua
	side even though the counter itself stays exact.
]=]
local Atomic = {}

--[=[
	@within Atomic

	Atomically adds `n` and returns the new value.

	@param n The integer to add
	@return The value after the addition
]=]
function Atomic:add(n: number): number
	return 0
end

--[=[
	@within Atomic

	Atomically subtracts `n` and returns the new value.

	@param n The integer to subtract
	@return The value after the subtraction
]=]
function Atomic:sub(n: number): number
	return 0
end

--[=[
	@within Atomic

	Returns the current value.
]=]
function Atomic:load(): number
	return 0
end

--[=[
	@within Atomic

	Overwrites the current value.

	@param value The new value
]=]
function Atomic:store(value: number) end

--[=[
	@within Atomic

	Atomically replaces the value with `new` only if it currently equals
	`expected`.

	@param expected The value to compare against
	@param new The value to store on success
	@return Whether the swap happened
]=]
function Atomic:cas(expected: number, new: number): boolean
	return false
end

--[=[
	@within Atomic

	Atomically stores `value` and returns the previous value.

	@param value The new value
	@return The value before the swap
]=]
function Atomic:exchange(value: number): number
	return 0
end

--[=[
	@within Thread

	Creates a private atomic, initialized to `value` or zero.
]=]
function thread.atomic(value: number?): Atomic
	return nil :: any
end

--[=[
	@within Thread

	Returns the process-wide atomic registered under `name`, creating it with
	`initial` (or zero) the first time.

	The same name gives the same atomic in every VM of the process, including
	worker VMs running job source. `initial` is ignored if the name already
	exists. Names live for the whole process.

	@param name The registry name
	@param initial The value used when the name is first created
	@return The shared atomic
]=]
function thread.shared_atomic(name: string, initial: number?): Atomic
	return nil :: any
end

--[=[
	@class Channel
	@within Thread

	A message queue that can be reached from several VMs at once.

	Messages are copied like job values (numbers, strings, booleans and shallow
	tables). The receiver is single-consumer: concurrent receives are
	serialized and each message goes to exactly one of them. A blocking
	receive releases the queue between short slices, so other consumers
	(including try_receive) stay responsive.
]=]
local Channel = {}

--[=[
	@within Channel

	Sends a value. Raises an error if the channel is closed.

	@param value The value to copy into the queue
]=]
function Channel:send(value: any) end

--[=[
	@within Channel

	Waits for and returns the next message.

	With a `timeout` (in seconds) it returns nil when nothing arrived in time.
	Without one it blocks until a message arrives or the channel is closed, in
	which case it returns nil.

	@param timeout Optional maximum wait, in seconds
	@return The next message, or nil
]=]
function Channel:receive(timeout: number?): any
	return nil
end

--[=[
	@within Channel

	Returns the next message without waiting, or nil if the queue is empty.
]=]
function Channel:try_receive(): any
	return nil
end

--[=[
	@within Channel

	Closes the sending side. Queued messages can still be received; later
	sends raise an error and a blocked or future receive returns nil once the
	queue is empty.
]=]
function Channel:close() end

--[=[
	@within Thread

	Creates a channel.

	Without a name the channel is private to the returned endpoint. With a
	name it is registered process-wide, and `thread.channel(name)` returns
	another endpoint to the same queue from any VM, including workers. Names
	live for the whole process.

	@param name Optional registry name
	@return The channel endpoint
]=]
function thread.channel(name: string?): Channel
	return nil :: any
end

return thread
