use std::{
    any::Any,
    panic::{self, AssertUnwindSafe},
    sync::{
        Arc, Condvar, Mutex, Weak,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
};

use mlua::prelude::*;

use crate::{
    lock,
    wire::{self, JOB_MAX_DEPTH, WireValue},
};

/// Upper bound for a pool: every worker owns a full Lua VM and an OS thread.
const MAX_POOL_SIZE: usize = 64;

/// Upper bound for `thread.parallel` invocations. `count` is a number of runs,
/// not a pool size: only `min(count, MAX_POOL_SIZE)` workers are spawned.
const MAX_PARALLEL_JOBS: usize = 1_000_000;

fn default_pool_size() -> usize {
    thread::available_parallelism()
        .map_or(4, |size| size.get())
        .min(MAX_POOL_SIZE)
}

fn pool_size(size: Option<f64>) -> Result<usize, String> {
    match size {
        None => Ok(default_pool_size()),
        Some(size) => {
            if !size.is_finite()
                || size.fract() != 0.0
                || !(1.0..=MAX_POOL_SIZE as f64).contains(&size)
            {
                return Err(format!(
                    "pool size must be an integer between 1 and {MAX_POOL_SIZE}, got {size}"
                ));
            }
            Ok(size as usize)
        }
    }
}

fn parallel_count(count: Option<f64>) -> Result<usize, String> {
    match count {
        None => Ok(default_pool_size()),
        Some(count) => {
            if !count.is_finite()
                || count.fract() != 0.0
                || !(1.0..=MAX_PARALLEL_JOBS as f64).contains(&count)
            {
                return Err(format!(
                    "parallel count must be an integer between 1 and {MAX_PARALLEL_JOBS}, got {count}"
                ));
            }
            Ok(count as usize)
        }
    }
}

/// The result slot of one job, shared between the submitting VM and a worker.
struct JobResult {
    // `Arc` so every waiter reads the result without deep-copying the value.
    outcome: Mutex<Option<Arc<Result<WireValue, String>>>>,
    done: Condvar,
}

impl JobResult {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            outcome: Mutex::new(None),
            done: Condvar::new(),
        })
    }

    fn complete(&self, outcome: Result<WireValue, String>) {
        let mut slot = lock(&self.outcome);
        if slot.is_none() {
            *slot = Some(Arc::new(outcome));
        }
        drop(slot);
        self.done.notify_all();
    }

    fn wait(&self) -> Arc<Result<WireValue, String>> {
        let mut slot = lock(&self.outcome);
        loop {
            if let Some(outcome) = slot.as_ref() {
                return Arc::clone(outcome);
            }
            slot = self
                .done
                .wait(slot)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

/// One queued execution: a source chunk plus serialized arguments.
struct WorkItem {
    source: Arc<[u8]>,
    args: WireValue,
    result: Arc<JobResult>,
}

struct PoolInner {
    size: usize,
    sender: Mutex<Option<Sender<WorkItem>>>,
    // Weak: a completed job's result is freed as soon as its `Job` handle is
    // gone instead of being retained until `Pool:join`.
    pending: Mutex<Vec<Weak<JobResult>>>,
    workers: Mutex<Vec<JoinHandle<()>>>,
    // Serializes `close` calls: a second close must not return while the
    // first one is still joining the workers.
    close_lock: Mutex<()>,
}

impl Drop for PoolInner {
    fn drop(&mut self) {
        // Closing the queue lets idle workers exit. The handles are detached
        // instead of joined so dropping the last Pool reference never blocks
        // on a running job.
        if let Ok(sender) = self.sender.get_mut() {
            sender.take();
        }
        if let Ok(workers) = self.workers.get_mut() {
            workers.clear();
        }
    }
}

/// The `Pool` userdata: a fixed set of worker threads sharing one queue.
#[derive(Clone)]
pub(crate) struct Pool {
    inner: Arc<PoolInner>,
}

impl Pool {
    fn submit_inner(
        &self,
        source: Arc<[u8]>,
        args: WireValue,
        track: bool,
    ) -> Result<Arc<JobResult>, String> {
        let result = JobResult::new();
        let item = WorkItem {
            source,
            args,
            result: Arc::clone(&result),
        };
        {
            let sender = lock(&self.inner.sender);
            let Some(sender) = sender.as_ref() else {
                return Err("pool is closed".to_owned());
            };
            sender.send(item).map_err(|_| "pool is closed".to_owned())?;
        }
        if track {
            lock(&self.inner.pending).push(Arc::downgrade(&result));
        }
        Ok(result)
    }

    fn join_pending(&self) -> Result<(), String> {
        let pending = {
            let mut pending = lock(&self.inner.pending);
            std::mem::take(&mut *pending)
        };
        let mut first_error = None;
        for job in pending {
            // A failed upgrade means the job finished and nobody holds its
            // result anymore: there is nothing left to wait for.
            let Some(job) = job.upgrade() else {
                continue;
            };
            if let Err(message) = &*job.wait()
                && first_error.is_none()
            {
                first_error = Some(message.clone());
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    fn close(&self) {
        // Held across the join so a concurrent close waits for the workers
        // too instead of returning early.
        let _closing = lock(&self.inner.close_lock);
        let sender = {
            let mut sender = lock(&self.inner.sender);
            sender.take()
        };
        drop(sender);
        let workers = {
            let mut workers = lock(&self.inner.workers);
            std::mem::take(&mut *workers)
        };
        for worker in workers {
            let _ = worker.join();
        }
    }
}

/// The `Job` userdata: a handle to one queued execution.
#[derive(Clone)]
pub(crate) struct Job {
    result: Arc<JobResult>,
}

impl LuaUserData for Job {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("join", |lua, this, ()| match &*this.result.wait() {
            Ok(value) => wire::from_wire(lua, value),
            Err(message) => Err(LuaError::runtime(format!("thread.job: {message}"))),
        });
    }
}

impl LuaUserData for Pool {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method(
            "submit",
            |lua, this, (source, args): (LuaString, Option<LuaValue>)| {
                let args = match args {
                    Some(args) => wire::to_wire(args, JOB_MAX_DEPTH),
                    None => Ok(WireValue::Nil),
                }
                .map_err(LuaError::runtime)?;
                let source: Arc<[u8]> = Arc::from(source.as_bytes().to_vec());
                let result = this
                    .submit_inner(source, args, true)
                    .map_err(LuaError::runtime)?;
                lua.create_userdata(Job { result })
            },
        );

        methods.add_method("map", |lua, this, (source, list): (LuaString, LuaTable)| {
            // Serialize everything first: a bad element fails the call
            // before any work is queued.
            let mut all_args = Vec::new();
            for value in list.sequence_values::<LuaValue>() {
                let value = value?;
                all_args.push(wire::to_wire(value, JOB_MAX_DEPTH).map_err(LuaError::runtime)?);
            }

            let source: Arc<[u8]> = Arc::from(source.as_bytes().to_vec());
            let mut jobs = Vec::with_capacity(all_args.len());
            let mut submit_error = None;
            for args in all_args {
                match this.submit_inner(Arc::clone(&source), args, false) {
                    Ok(job) => jobs.push(job),
                    Err(message) => {
                        submit_error = Some(message);
                        break;
                    }
                }
            }

            let results = lua.create_table_with_capacity(jobs.len(), 0)?;
            let mut first_error: Option<String> = None;
            for (index, job) in jobs.into_iter().enumerate() {
                match &*job.wait() {
                    Ok(value) => {
                        results.raw_seti(index + 1, wire::from_wire(lua, value)?)?;
                    }
                    Err(message) => {
                        if first_error.is_none() {
                            first_error = Some(format!("item {}: {message}", index + 1));
                        }
                    }
                }
            }
            // Jobs queued before the failure were still waited on above; the
            // earliest error is the one to report.
            if let Some(message) = first_error.or(submit_error) {
                return Err(LuaError::runtime(message));
            }
            Ok(results)
        });

        methods.add_method("join", |_, this, ()| {
            this.join_pending().map_err(LuaError::runtime)
        });

        methods.add_method("size", |_, this, ()| Ok(this.inner.size));

        methods.add_method("close", |_, this, ()| {
            this.close();
            Ok(())
        });
    }
}

/// Creates a pool of `size` worker threads (or the machine's parallelism).
///
/// # Errors
///
/// Errors for an invalid size or when a worker thread cannot be spawned.
pub(crate) fn create_pool(size: Option<f64>) -> Result<Pool, String> {
    let size = pool_size(size)?;
    let (sender, receiver) = mpsc::channel::<WorkItem>();
    let receiver = Arc::new(Mutex::new(receiver));

    let mut workers = Vec::with_capacity(size);
    for index in 0..size {
        let receiver = Arc::clone(&receiver);
        match thread::Builder::new()
            .name(format!("sol-thread-worker-{index}"))
            .spawn(move || worker_loop(receiver))
        {
            Ok(handle) => workers.push(handle),
            Err(err) => {
                drop(sender);
                for worker in workers {
                    let _ = worker.join();
                }
                return Err(format!("failed to spawn worker thread: {err}"));
            }
        }
    }

    Ok(Pool {
        inner: Arc::new(PoolInner {
            size,
            sender: Mutex::new(Some(sender)),
            pending: Mutex::new(Vec::new()),
            workers: Mutex::new(workers),
            close_lock: Mutex::new(()),
        }),
    })
}

fn worker_loop(receiver: Arc<Mutex<Receiver<WorkItem>>>) {
    // Each worker owns its Lua state. Lua states are not Send, so they are
    // created, used and dropped on this same thread. The VM is created on the
    // first job, not at pool creation: an idle pool costs no VMs.
    let mut lua: Option<Lua> = None;
    // Last compiled job source. `map` and `parallel` submit the same source
    // for every item, so each worker compiles it once instead of per item.
    let mut compiled: Option<(Arc<[u8]>, LuaFunction)> = None;

    loop {
        let item = {
            let receiver = lock(&receiver);
            receiver.recv()
        };
        let Ok(item) = item else {
            break;
        };

        if lua.is_none() {
            lua = new_worker_lua().ok();
        }
        let Some(vm) = lua.as_ref() else {
            item.result
                .complete(Err("worker VM could not be created".to_owned()));
            continue;
        };

        match panic::catch_unwind(AssertUnwindSafe(|| run_job(vm, &item, &mut compiled))) {
            Ok(outcome) => item.result.complete(outcome),
            Err(payload) => {
                item.result.complete(Err(format!(
                    "worker thread panicked: {}",
                    panic_message(payload.as_ref())
                )));
                // The state may be inconsistent after a panic; drop the
                // cached functions first, then start over with a new VM.
                compiled = None;
                lua = new_worker_lua().ok();
            }
        }
    }
}

fn new_worker_lua() -> LuaResult<Lua> {
    let lua = Lua::new_with(LuaStdLib::ALL_SAFE, LuaOptions::default())?;
    // mlua's Luau default `require` reads from the filesystem. Worker VMs stay
    // hermetic: code and data arrive through the job source and arguments.
    lua.globals().set("require", LuaValue::Nil)?;
    let thread_module = crate::worker_module(lua.clone())?;
    lua.globals().set("thread", thread_module)?;
    Ok(lua)
}

fn run_job(
    lua: &Lua,
    item: &WorkItem,
    compiled: &mut Option<(Arc<[u8]>, LuaFunction)>,
) -> Result<WireValue, String> {
    let args = wire::from_wire(lua, &item.args)
        .map_err(|err| format!("failed to pass arguments: {err}"))?;
    // The cache holds the source Arc it was compiled from, so `ptr_eq` cannot
    // be fooled by an address that a different chunk reused after a drop.
    let cached = compiled
        .as_ref()
        .filter(|(source, _)| Arc::ptr_eq(source, &item.source))
        .map(|(_, function)| function.clone());
    let function = match cached {
        Some(function) => function,
        None => {
            let function = lua
                .load(item.source.as_ref())
                .set_name("thread.job")
                .into_function()
                .map_err(|err| format!("job failed: {err}"))?;
            *compiled = Some((Arc::clone(&item.source), function.clone()));
            function
        }
    };
    let value = function
        .call::<LuaValue>(args)
        .map_err(|err| format!("job failed: {err}"))?;
    wire::to_wire(value, JOB_MAX_DEPTH)
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic".to_owned()
    }
}

/// `thread.parallel(source, count)`: runs `source` `count` times and returns
/// the results in index order.
///
/// A source string runs on real worker threads (each invocation receives its
/// 1-based index as its single argument). A function runs in the calling VM,
/// one call at a time: Lua closures cannot cross a VM boundary.
pub(crate) fn parallel(lua: &Lua, source: LuaValue, count: Option<f64>) -> LuaResult<LuaTable> {
    let count = parallel_count(count).map_err(LuaError::runtime)?;

    match source {
        LuaValue::String(source) => {
            let source: Arc<[u8]> = Arc::from(source.as_bytes().to_vec());
            // One worker per invocation only up to the pool cap: extra jobs
            // queue on the existing workers.
            let workers = count.min(MAX_POOL_SIZE);
            let pool = create_pool(Some(workers as f64)).map_err(LuaError::runtime)?;
            let mut jobs = Vec::with_capacity(count);
            let mut submit_error = None;
            for index in 1..=count {
                match pool.submit_inner(Arc::clone(&source), WireValue::Number(index as f64), false)
                {
                    Ok(job) => jobs.push(job),
                    Err(message) => {
                        submit_error = Some(message);
                        break;
                    }
                }
            }

            let results = lua.create_table_with_capacity(jobs.len(), 0)?;
            let mut first_error: Option<String> = None;
            for (index, job) in jobs.into_iter().enumerate() {
                match &*job.wait() {
                    Ok(value) => {
                        results.raw_seti(index + 1, wire::from_wire(lua, value)?)?;
                    }
                    Err(message) => {
                        if first_error.is_none() {
                            first_error = Some(format!("job {}: {message}", index + 1));
                        }
                    }
                }
            }
            pool.close();
            if let Some(message) = first_error.or(submit_error) {
                return Err(LuaError::runtime(message));
            }
            Ok(results)
        }
        LuaValue::Function(function) => {
            let results = lua.create_table_with_capacity(count, 0)?;
            for index in 1..=count {
                let value = function.call::<LuaValue>(index as f64)?;
                results.raw_seti(index, value)?;
            }
            Ok(results)
        }
        other => Err(LuaError::runtime(format!(
            "parallel expects a source string or a function, got {}",
            other.type_name()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lua_with_thread() -> Lua {
        let lua = Lua::new();
        let module = crate::module(lua.clone()).unwrap();
        lua.globals().set("thread", module).unwrap();
        lua
    }

    fn unique(prefix: &str) -> String {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        format!(
            "{prefix}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )
    }

    #[test]
    fn submit_and_join() {
        let lua = lua_with_thread();
        let total: f64 = lua
            .load(
                r#"
                local pool = thread.pool(2)
                local job = pool:submit([[
                    local args = ...
                    local total = 0
                    for i = 1, args.n do total += i end
                    return total
                ]], { n = 10 })
                local value = job:join()
                pool:join()
                pool:close()
                return value
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(total, 55.0);
    }

    #[test]
    fn map_preserves_order() {
        let lua = lua_with_thread();
        let results: Vec<f64> = lua
            .load(
                r#"
                local pool = thread.pool(3)
                local results = pool:map("return (...) * 2", { 4, 1, 3, 2 })
                pool:close()
                return results
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(results, vec![8.0, 2.0, 6.0, 4.0]);
    }

    #[test]
    fn map_accepts_table_elements() {
        let lua = lua_with_thread();
        let results: Vec<f64> = lua
            .load(
                r#"
                local pool = thread.pool(2)
                local results = pool:map("local args = ... return args.a + args.b", {
                    { a = 1, b = 2 },
                    { a = 3, b = 4 },
                })
                pool:close()
                return results
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(results, vec![3.0, 7.0]);
    }

    #[test]
    fn job_errors_surface_and_worker_survives() {
        let lua = lua_with_thread();
        let (caught, message, next): (bool, String, f64) = lua
            .load(
                r#"
                local pool = thread.pool(1)
                local bad = pool:submit("error('boom-marker')")
                local ok, err = pcall(function() bad:join() end)
                local good = pool:submit("return 7")
                local value = good:join()
                pool:close()
                return ok, tostring(err), value
                "#,
            )
            .eval()
            .unwrap();
        assert!(!caught);
        assert!(
            message.contains("boom-marker"),
            "unexpected message: {message}"
        );
        assert_eq!(next, 7.0);
    }

    #[test]
    fn map_errors_surface() {
        let lua = lua_with_thread();
        let (caught, message): (bool, String) = lua
            .load(
                r#"
                local pool = thread.pool(2)
                local ok, err = pcall(function()
                    pool:map("if (...) == 2 then error('map-boom') end return ...", { 1, 2, 3 })
                end)
                pool:close()
                return ok, tostring(err)
                "#,
            )
            .eval()
            .unwrap();
        assert!(!caught);
        assert!(
            message.contains("map-boom"),
            "unexpected message: {message}"
        );
    }

    #[test]
    fn shared_atomic_is_shared_between_workers() {
        let name = unique("atomic");
        let lua = lua_with_thread();
        let total: f64 = lua
            .load(format!(
                r#"
                local counter = thread.shared_atomic("{name}", 0)
                local pool = thread.pool(4)
                pool:map([[
                    local n = ...
                    local counter = thread.shared_atomic("{name}")
                    for _ = 1, n do counter:add(1) end
                    return counter:load()
                ]], {{ 100, 100, 100, 100 }})
                pool:close()
                return counter:load()
                "#
            ))
            .eval()
            .unwrap();
        assert_eq!(total, 400.0);
    }

    #[test]
    fn channel_between_parent_and_worker() {
        let name = unique("channel");
        let lua = lua_with_thread();
        let answer: f64 = lua
            .load(format!(
                r#"
                local channel = thread.channel("{name}")
                local pool = thread.pool(1)
                local job = pool:submit([[
                    local channel = thread.channel("{name}")
                    channel:send({{ answer = 42 }})
                    return true
                ]])
                job:join()
                local message = channel:receive(1)
                pool:close()
                return message.answer
                "#
            ))
            .eval()
            .unwrap();
        assert_eq!(answer, 42.0);
    }

    #[test]
    fn parallel_source_runs_in_order() {
        let lua = lua_with_thread();
        let results: Vec<f64> = lua
            .load(r#"return thread.parallel("return (...) * 10", 4)"#)
            .eval()
            .unwrap();
        assert_eq!(results, vec![10.0, 20.0, 30.0, 40.0]);
    }

    #[test]
    fn parallel_function_runs_in_calling_vm() {
        let lua = lua_with_thread();
        let results: Vec<f64> = lua
            .load(r#"return thread.parallel(function(index) return index * 5 end, 3)"#)
            .eval()
            .unwrap();
        assert_eq!(results, vec![5.0, 10.0, 15.0]);
    }

    #[test]
    fn closed_pool_rejects_submit() {
        let lua = lua_with_thread();
        let accepted: bool = lua
            .load(
                r"
                local pool = thread.pool(1)
                pool:close()
                return pcall(function() pool:submit('return 1') end)
                ",
            )
            .eval()
            .unwrap();
        assert!(!accepted);
    }

    #[test]
    fn functions_cannot_cross_the_vm_boundary() {
        let lua = lua_with_thread();
        let accepted: bool = lua
            .load(
                r"
                local pool = thread.pool(1)
                local ok = pcall(function() pool:submit('return 1', function() end) end)
                pool:close()
                return ok
                ",
            )
            .eval()
            .unwrap();
        assert!(!accepted);
    }

    #[test]
    fn invalid_pool_sizes_are_rejected() {
        let lua = lua_with_thread();
        assert!(lua.load("return thread.pool(0)").exec().is_err());
        assert!(lua.load("return thread.pool(1.5)").exec().is_err());
        assert!(lua.load("return thread.pool(100000)").exec().is_err());
    }

    #[test]
    fn map_preserves_order_with_eight_workers() {
        let lua = lua_with_thread();
        let results: Vec<f64> = lua
            .load(
                r#"
                local pool = thread.pool(8)
                local list = {}
                for i = 1, 200 do list[i] = i end
                local results = pool:map("return (...) * 2", list)
                pool:close()
                return results
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(results.len(), 200);
        for (index, value) in results.iter().enumerate() {
            assert_eq!(*value, ((index + 1) * 2) as f64, "item {}", index + 1);
        }
    }

    #[test]
    fn close_drains_queued_jobs_and_keeps_results() {
        let lua = lua_with_thread();
        let (sum, rejected): (f64, bool) = lua
            .load(
                r#"
                local pool = thread.pool(2)
                local jobs = {}
                for i = 1, 50 do
                    jobs[i] = pool:submit("return (...) * 2", i)
                end
                pool:close()          -- drains the queue and joins the workers
                pool:close()          -- idempotent
                pool:join()           -- every result is already complete
                local sum = 0
                for i = 1, #jobs do sum = sum + jobs[i]:join() end
                local rejected = not pcall(function() pool:submit("return 1") end)
                return sum, rejected
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(sum, 2550.0); // 2 * (1 + ... + 50)
        assert!(rejected);
    }

    #[test]
    fn dropping_the_pool_keeps_running_jobs_alive() {
        let lua = lua_with_thread();
        let value: f64 = lua
            .load(
                r#"
                local pool = thread.pool(2)
                local job = pool:submit("return 5")
                pool = nil
                collectgarbage()
                collectgarbage()
                return job:join()
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(value, 5.0);
    }

    #[test]
    fn shared_atomic_cas_race_is_lossless() {
        let name = unique("cas-race");
        let lua = lua_with_thread();
        // 8 workers x 1250 CAS increments = 10000, none may be lost.
        let total: f64 = lua
            .load(format!(
                r#"
                local counter = thread.shared_atomic("{name}", 0)
                local pool = thread.pool(8)
                pool:map([[
                    local counter = thread.shared_atomic("{name}")
                    for _ = 1, 1250 do
                        repeat
                            local value = counter:load()
                        until counter:cas(value, value + 1)
                    end
                    return true
                ]], {{ 1, 2, 3, 4, 5, 6, 7, 8 }})
                pool:close()
                return counter:load()
                "#
            ))
            .eval()
            .unwrap();
        assert_eq!(total, 10_000.0);
    }

    #[test]
    fn channel_feeds_many_workers() {
        let name = unique("channel-many");
        let lua = lua_with_thread();
        let (count, total): (f64, f64) = lua
            .load(format!(
                r#"
                local channel = thread.channel("{name}")
                local pool = thread.pool(4)
                pool:map([[
                    local channel = thread.channel("{name}")
                    for _ = 1, 100 do channel:send(1) end
                    return true
                ]], {{ 1, 2, 3, 4 }})
                pool:close()
                local count, total = 0, 0
                for _ = 1, 400 do
                    local value = channel:receive(5)
                    if value == nil then break end
                    count = count + 1
                    total = total + value
                end
                return count, total
                "#,
            ))
            .eval()
            .unwrap();
        assert_eq!(count, 400.0);
        assert_eq!(total, 400.0);
    }

    #[test]
    fn parallel_count_is_not_a_pool_size() {
        let lua = lua_with_thread();
        let results: Vec<f64> = lua
            .load(r#"return thread.parallel("return (...)", 100)"#)
            .eval()
            .unwrap();
        assert_eq!(results.len(), 100);
        assert_eq!(results[99], 100.0);
        assert!(
            lua.load("return thread.parallel('return 1', 0)")
                .exec()
                .is_err()
        );
        assert!(
            lua.load("return thread.parallel('return 1', 1.5)")
                .exec()
                .is_err()
        );
    }

    #[test]
    fn completed_jobs_are_released_before_pool_join() {
        let pool = create_pool(Some(2.0)).unwrap();
        let source: Arc<[u8]> = Arc::from(b"return 1".as_slice());
        let job = pool
            .submit_inner(Arc::clone(&source), WireValue::Number(1.0), true)
            .unwrap();
        job.wait();
        drop(job);
        // The worker drops its handle right after completing the item, and the
        // tracking entry is weak: the result is freed even though Pool:join
        // has not run yet.
        let mut released = false;
        for _ in 0..200 {
            if lock(&pool.inner.pending)[0].strong_count() == 0 {
                released = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(released, "job result was still retained by the pool");
        pool.close();
    }

    #[test]
    fn concurrent_closes_are_serialized() {
        let pool = create_pool(Some(2.0)).unwrap();
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let pool = pool.clone();
                std::thread::spawn(move || pool.close())
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        assert!(lock(&pool.inner.sender).is_none());
        assert!(lock(&pool.inner.workers).is_empty());
    }
}
