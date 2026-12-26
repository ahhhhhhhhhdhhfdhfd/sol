/*!
    Minimal `RBXScriptSignal` / `RBXScriptConnection` emulation for instances.

    Signals are interned per `(dom, referent, kind)` pair so repeated access
    (`part.ChildAdded`, `part.ChildAdded`) yields the same userdata, matching
    engine identity. The interning index lives in Rust app data (keyed by the
    borrowed parts, so lookups allocate nothing); handler state lives in a
    per-Lua registry table keyed by signal id, and the signal/connection
    userdata themselves only carry ids.

    Firing is synchronous (matching the engine's `setParent` and property
    setter paths), except when the DataModel's `Workspace.SignalBehavior`
    asks for deferral, in which case delivery is scheduled via `task.defer`
    when available.
*/

use std::{collections::HashMap, sync::Mutex};

use mlua::{AppDataRef, prelude::*};
use rbx_dom_weak::types::{Ref as DomRef, Variant as DomValue};

use super::{Instance, dom_registry::DomId, instance_error_display};

const REGISTRY_KEY: &str = "__sol_instance_signals";

#[derive(Debug, Clone)]
pub(crate) struct RbxSignal {
    id: u64,
    name: String,
}

#[derive(Debug, Clone)]
pub(crate) struct RbxConnection {
    signal_id: u64,
    conn_id: u64,
}

/// Rust-side index of the interned signal ids.
///
/// The Lua registry stores signal state by numeric id; this index maps the
/// `(dom, referent, kind)` identity to that id. It is keyed by the borrowed
/// parts, so existence checks (every fire) allocate nothing; signals are
/// interned forever and never removed, so an entry can only ever be added.
#[derive(Default)]
struct SignalIndex {
    by_key: Mutex<HashMap<(DomId, DomRef), HashMap<Box<str>, u64>>>,
}

fn signal_index(lua: &Lua) -> AppDataRef<'_, SignalIndex> {
    // One app-data lookup on the common path: every signal fire and
    // existence check goes through here.
    if let Some(index) = lua.app_data_ref::<SignalIndex>() {
        return index;
    }
    lua.set_app_data(SignalIndex::default());
    lua.app_data_ref::<SignalIndex>()
        .expect("Missing SignalIndex in app data")
}

fn lock_index(
    index: &Mutex<HashMap<(DomId, DomRef), HashMap<Box<str>, u64>>>,
) -> std::sync::MutexGuard<'_, HashMap<(DomId, DomRef), HashMap<Box<str>, u64>>> {
    match index.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// The id of an already interned signal, without allocating its key.
fn signal_id(lua: &Lua, target: &Instance, kind: &str) -> Option<u64> {
    let index = signal_index(lua);
    lock_index(&index.by_key)
        .get(&(target.dom_id, target.dom_ref))
        .and_then(|kinds| kinds.get(kind).copied())
}

/// Whether this exact signal was ever interned. No handler or waiter can
/// exist for a signal that was never accessed, so callers use this to skip
/// building and scheduling a fire entirely.
pub(crate) fn has_signal(lua: &Lua, target: &Instance, kind: &str) -> bool {
    signal_id(lua, target, kind).is_some()
}

/// `has_signal` for a `prop:<name>` signal, without allocating the kind.
pub(crate) fn has_property_signal(lua: &Lua, target: &Instance, prop_name: &str) -> bool {
    with_prefixed_kind("prop:", prop_name, |kind| {
        signal_id(lua, target, kind).is_some()
    })
}

fn intern_signal_id(lua: &Lua, target: &Instance, kind: &str, id: u64) {
    let index = signal_index(lua);
    lock_index(&index.by_key)
        .entry((target.dom_id, target.dom_ref))
        .or_default()
        .insert(kind.into(), id);
}

fn registry(lua: &Lua) -> LuaResult<LuaTable> {
    if let Ok(table) = lua.named_registry_value::<LuaTable>(REGISTRY_KEY) {
        return Ok(table);
    }

    let table = lua.create_table()?;
    table.set("signals", lua.create_table()?)?;

    // Weak-valued intern cache: signal userdata -> id, so a dropped signal
    // userdata can be collected while its handler state (keyed by id in the
    // strong `signals` table) survives for existing connections.
    let userdata = lua.create_table()?;
    let meta = lua.create_table()?;
    meta.set("__mode", "v")?;
    userdata.set_metatable(Some(meta))?;
    table.set("userdata", userdata)?;

    table.set("next_signal", 0)?;
    table.set("next_conn", 0)?;

    lua.set_named_registry_value(REGISTRY_KEY, &table)?;
    Ok(table)
}

fn next_id(reg: &LuaTable, field: &str) -> LuaResult<u64> {
    let current: u64 = reg.get(field).unwrap_or(0);
    reg.set(field, current + 1)?;
    Ok(current + 1)
}

fn instance_key(target: &Instance) -> String {
    format!("{}:{}", target.dom_id, target.dom_ref)
}

/// Builds `prefix .. suffix` in a stack buffer and runs `f` on it, so the
/// common short kinds allocate nothing. Long names fall back to `format!`.
fn with_prefixed_kind<R>(prefix: &str, suffix: &str, f: impl FnOnce(&str) -> R) -> R {
    const BUFFER: usize = 128;
    let mut buffer = [0u8; BUFFER];
    let end = prefix.len() + suffix.len();
    if end <= buffer.len() {
        buffer[..prefix.len()].copy_from_slice(prefix.as_bytes());
        buffer[prefix.len()..end].copy_from_slice(suffix.as_bytes());
        if let Ok(kind) = std::str::from_utf8(&buffer[..end]) {
            return f(kind);
        }
    }
    f(&format!("{prefix}{suffix}"))
}

fn state_table(reg: &LuaTable, id: u64) -> LuaResult<LuaTable> {
    reg.get::<LuaTable>("signals")?.get(id)
}

pub(crate) fn get_signal(
    lua: &Lua,
    target: Instance,
    kind: &str,
    display_name: &str,
) -> LuaResult<LuaValue> {
    let reg = registry(lua)?;
    let userdata: LuaTable = reg.get("userdata")?;

    // Fast path: already interned, so no key string is built at all.
    if let Some(id) = signal_id(lua, &target, kind) {
        if let Ok(LuaValue::UserData(ud)) = userdata.get::<LuaValue>(id) {
            return Ok(LuaValue::UserData(ud));
        }
        // The userdata was collected; the handler state under this id lives on.
        let signal = lua.create_userdata(RbxSignal {
            id,
            name: display_name.to_string(),
        })?;
        userdata.set(id, &signal)?;
        return Ok(LuaValue::UserData(signal));
    }

    let id = next_id(&reg, "next_signal")?;
    let state = lua.create_table()?;
    state.set("handlers", lua.create_table()?)?;
    state.set("order", lua.create_table()?)?;
    state.set("live", 0)?;
    state.set("waiters", lua.create_table()?)?;
    reg.get::<LuaTable>("signals")?.set(id, &state)?;
    intern_signal_id(lua, &target, kind, id);

    let signal = lua.create_userdata(RbxSignal {
        id,
        name: display_name.to_string(),
    })?;
    userdata.set(id, &signal)?;
    Ok(LuaValue::UserData(signal))
}

pub(crate) fn event_signal(
    lua: &Lua,
    target: Instance,
    prop_name: &str,
) -> Option<LuaResult<LuaValue>> {
    let kind = match prop_name {
        "ChildAdded" | "childAdded" => Some("event:ChildAdded"),
        "ChildRemoved" => Some("event:ChildRemoved"),
        "DescendantAdded" => Some("event:DescendantAdded"),
        "DescendantRemoving" => Some("event:DescendantRemoving"),
        "AncestryChanged" => Some("event:AncestryChanged"),
        "Destroying" => Some("event:Destroying"),
        "AttributeChanged" => Some("event:AttributeChanged"),
        "Changed" => Some("event:Changed"),
        "ItemAdded" if target.is_a("CollectionService") => Some("event:ItemAdded"),
        "ItemRemoved" if target.is_a("CollectionService") => Some("event:ItemRemoved"),
        "TagAdded" if target.is_a("CollectionService") => Some("event:TagAdded"),
        "TagRemoved" if target.is_a("CollectionService") => Some("event:TagRemoved"),
        // BindableEvent.Event is answered before the destroyed-instance gate,
        // like every other event, so it keeps working after Destroy.
        "Event" if target.is_a("BindableEvent") => Some("event:Event"),
        // Remote events expose both sides of the boundary; in a single
        // process both exist, and the matching Fire* below delivers to the
        // in-process side to simulate the round-trip.
        "OnServerEvent" if is_remote_event(&target) => Some("event:OnServerEvent"),
        "OnClientEvent" if is_remote_event(&target) => Some("event:OnClientEvent"),
        _ => None,
    }?;
    let display = if prop_name == "childAdded" {
        "ChildAdded"
    } else {
        prop_name
    };
    Some(get_signal(lua, target, kind, display))
}

fn connect(lua: &Lua, signal: &RbxSignal, handler: LuaFunction, once: bool) -> LuaResult<LuaValue> {
    let reg = registry(lua)?;
    let conn_id = next_id(&reg, "next_conn")?;
    let state = state_table(&reg, signal.id)?;
    let handlers: LuaTable = state.get("handlers")?;

    // Entry layout is positional: [1] the handler, [2] the once flag. A
    // connection is live exactly while its entry is present in `handlers`,
    // so disconnecting (and Once firing) simply removes it.
    let entry = lua.create_table_with_capacity(2, 0)?;
    entry.push(handler)?;
    entry.push(once)?;
    handlers.set(conn_id, &entry)?;

    let order: LuaTable = state.get("order")?;
    order.push(conn_id)?;
    let live: i64 = state.get("live").unwrap_or(0);
    state.set("live", live + 1)?;
    let order_len = order.raw_len();
    if order_len > 64 && order_len > 2 * (live as usize + 1) {
        // Dead ids accumulate in `order` as connections are dropped; rebuild
        // it from the live entries once they dominate. A fire in progress
        // keeps a reference to the old table and is unaffected.
        let mut ids = Vec::with_capacity(handlers.raw_len());
        for pair in handlers.pairs::<u64, LuaTable>() {
            if let Ok((id, _)) = pair {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        let fresh = lua.create_table_with_capacity(ids.len(), 0)?;
        for id in ids {
            fresh.push(id)?;
        }
        state.set("order", &fresh)?;
    }

    let connection = lua.create_userdata(RbxConnection {
        signal_id: signal.id,
        conn_id,
    })?;
    Ok(LuaValue::UserData(connection))
}

fn expect_handler(handler: LuaValue) -> LuaResult<LuaFunction> {
    match handler {
        LuaValue::Function(handler) => Ok(handler),
        _ => Err(LuaError::RuntimeError(
            "Attempt to connect failed: Passed value is not a function".to_string(),
        )),
    }
}

/*
    `Wait` is served as a field holding a Lua function, not as a Rust
    method: a synchronous callback cannot suspend the calling thread, but
    Lua code can yield through the task library between polls. The
    connection is an ordinary Connect that records the fired arguments
    and disconnects itself, so the loop returns them exactly - arity and
    nil holes preserved. The function is cached per Lua state so that
    `sig1.Wait == sig2.Wait`, matching the engine's shared method table.
*/
const WAIT_IMPL_LUA: &str = r#"
return function(signal)
    local taskLib = task
    if taskLib == nil then
        local ok, required = pcall(require, "@sol/task")
        taskLib = ok and required or nil
    end
    if taskLib == nil or taskLib.wait == nil then
        error("signal:Wait requires the task library")
    end
    local result
    local connection
    connection = signal:Connect(function(...)
        connection:Disconnect()
        result = table.pack(...)
    end)
    while result == nil do
        taskLib.wait()
    end
    return table.unpack(result, 1, result.n)
end
"#;

fn wait_function(lua: &Lua) -> LuaResult<LuaFunction> {
    let reg = registry(lua)?;
    if let Ok(wait_fn) = reg.get::<LuaFunction>("wait_fn") {
        return Ok(wait_fn);
    }
    let wait_fn: LuaFunction = lua.load(WAIT_IMPL_LUA).set_name("signal.wait").eval()?;
    reg.set("wait_fn", &wait_fn)?;
    Ok(wait_fn)
}

fn task_function(lua: &Lua, name: &str) -> Option<LuaFunction> {
    if let Ok(task) = lua.globals().get::<LuaTable>("task")
        && let Ok(func) = task.get::<LuaFunction>(name)
    {
        return Some(func);
    }
    // Sol does not inject `task` into plain scripts, but the library is
    // loadable on demand; embedders without either stay synchronous.
    let require = lua.globals().get::<LuaFunction>("require").ok()?;
    let task: LuaTable = require.call("@sol/task").ok()?;
    task.get::<LuaFunction>(name).ok()
}

fn entry_connected(lua: &Lua, signal_id: u64, conn_id: u64) -> bool {
    let Ok(reg) = registry(lua) else {
        return false;
    };
    let Ok(state) = state_table(&reg, signal_id) else {
        return false;
    };
    let Ok(handlers) = state.get::<LuaTable>("handlers") else {
        return false;
    };
    handlers.contains_key(conn_id).unwrap_or(false)
}

/// Marks one connection dead: its entry is removed, so the next fire does
/// not even visit it, and `Connected` reads false.
fn disconnect_entry(lua: &Lua, signal_id: u64, conn_id: u64) {
    let Ok(reg) = registry(lua) else {
        return;
    };
    let Ok(state) = state_table(&reg, signal_id) else {
        return;
    };
    let Ok(handlers) = state.get::<LuaTable>("handlers") else {
        return;
    };
    // Disconnect is idempotent: an already-dead connection must not
    // decrement the live count a second time.
    if !handlers.contains_key(conn_id).unwrap_or(false) {
        return;
    }
    let _ = handlers.set(conn_id, LuaValue::Nil);
    let live: i64 = state.get("live").unwrap_or(0);
    let live = (live - 1).max(0);
    let _ = state.set("live", live);
    if live == 0
        && let Ok(fresh) = lua.create_table()
    {
        let _ = state.set("order", &fresh);
    }
}

fn signal_behavior_mode(target: &Instance) -> u32 {
    // A destroyed instance has lost its dom entry: find_ancestor / find_child
    // expect a live one and would panic. It also has no DataModel ancestry
    // left, so it resolves to Immediate like any other detached instance.
    if target.is_destroyed() {
        return 0;
    }
    // One dom borrow for the whole resolution: the ancestry walk, the
    // Workspace lookup and the property reads all run against the same
    // `&WeakDom` instead of taking the registry lock four times.
    target.with_dom(|dom| {
        let Some(this) = dom.get_by_ref(target.dom_ref) else {
            return 0;
        };
        let mut data_model_ref = (this.class.as_str() == "DataModel").then_some(target.dom_ref);
        if data_model_ref.is_none() {
            let mut ancestor_ref = this.parent();
            while ancestor_ref != dom.root_ref() {
                let Some(ancestor) = dom.get_by_ref(ancestor_ref) else {
                    break;
                };
                if ancestor.class.as_str() == "DataModel" {
                    data_model_ref = Some(ancestor_ref);
                    break;
                }
                ancestor_ref = ancestor.parent();
            }
        }
        let Some(data_model_ref) = data_model_ref else {
            return 0;
        };
        let Some(data_model) = dom.get_by_ref(data_model_ref) else {
            return 0;
        };
        let Some(workspace) = data_model.children().iter().find_map(|child_ref| {
            dom.get_by_ref(*child_ref)
                .filter(|child| child.class.as_str() == "Workspace")
        }) else {
            return 0;
        };
        for prop in ["SignalBehavior", "SignalBehaviorAlias"] {
            // Enum values arrive as `Enum` from place files and as `EnumItem`
            // when assigned from Lua, so both shapes are read.
            let mode = match workspace.properties.get(&rbx_dom_weak::ustr(prop)) {
                Some(DomValue::Enum(value)) => value.to_u32(),
                Some(DomValue::EnumItem(value)) => value.value,
                _ => continue,
            };
            if mode != 0 {
                return mode;
            }
        }
        0
    })
}

fn is_ancestry_kind(kind: &str) -> bool {
    matches!(
        kind,
        "event:ChildAdded"
            | "event:ChildRemoved"
            | "event:DescendantAdded"
            | "event:DescendantRemoving"
            | "event:AncestryChanged"
            | "event:Destroying"
    )
}

fn should_defer(target: &Instance, kind: &str) -> bool {
    match signal_behavior_mode(target) {
        // Enum.SignalBehavior::Deferred
        2 => true,
        // Enum.SignalBehavior::AncestryDeferred
        3 => is_ancestry_kind(kind),
        _ => false,
    }
}

fn defer_fire(lua: &Lua, id: u64, args: &[LuaValue]) -> bool {
    let Some(defer_fn) = task_function(lua, "defer") else {
        return false;
    };
    let args = args.to_vec();
    let scheduled = lua.create_function(move |lua: &Lua, (): ()| {
        fire_now(lua, id, &args);
        Ok(())
    });
    match scheduled {
        Ok(f) => defer_fn.call::<()>(f).is_ok(),
        Err(_) => false,
    }
}

/// Calls one handler with the fired arguments, avoiding the `Vec` that
/// `LuaMultiValue::from_vec` would allocate for the common 0/1-argument fires.
fn call_handler(handler: &LuaFunction, args: &[LuaValue]) {
    let _ = match args {
        [] => handler.call::<()>(()),
        [single] => handler.call::<()>(single.clone()),
        many => handler.call::<()>(LuaMultiValue::from_vec(many.to_vec())),
    };
}

fn resume_waiter(thread: &LuaThread, args: &[LuaValue]) {
    let _ = match args {
        [] => thread.resume::<LuaMultiValue>(LuaMultiValue::new()),
        [single] => thread.resume::<LuaMultiValue>(single.clone()),
        many => thread.resume::<LuaMultiValue>(LuaMultiValue::from_vec(many.to_vec())),
    };
}

fn fire_now(lua: &Lua, id: u64, args: &[LuaValue]) {
    let Ok(reg) = registry(lua) else {
        return;
    };
    let Ok(state) = state_table(&reg, id) else {
        return;
    };

    // Handlers run in connection order: `order` is append-only per signal
    // (dead ids are skipped and compacted on later connects), so no
    // collect-and-sort allocation per fire. The length is snapshotted so a
    // handler that connects another one does not run it in this same fire.
    if let Ok(handlers) = state.get::<LuaTable>("handlers")
        && let Ok(order) = state.get::<LuaTable>("order")
    {
        let len = order.raw_len();
        for index in 1..=len {
            let Ok(conn_id) = order.get::<u64>(index) else {
                continue;
            };
            let Ok(entry) = handlers.get::<LuaTable>(conn_id) else {
                continue;
            };
            if entry.get::<bool>(2).unwrap_or(false) {
                // Once: disconnect before the handler runs, like the engine.
                let _ = handlers.set(conn_id, LuaValue::Nil);
                let live: i64 = state.get("live").unwrap_or(0);
                let _ = state.set("live", (live - 1).max(0));
            }
            if let Ok(handler) = entry.get::<LuaFunction>(1) {
                call_handler(&handler, args);
            }
        }
    }

    // Resume any threads parked in Wait(). Nothing parks there today (Wait
    // polls through the task library), so an empty table is left untouched.
    if let Ok(waiters) = state.get::<LuaTable>("waiters")
        && waiters.raw_len() > 0
    {
        let mut threads = Vec::new();
        for pair in waiters.pairs::<i64, LuaThread>() {
            if let Ok((_, thread)) = pair {
                threads.push(thread);
            }
        }
        if let Ok(fresh) = lua.create_table() {
            let _ = state.set("waiters", &fresh);
        }
        for thread in threads {
            resume_waiter(&thread, args);
        }
    }
}

pub(crate) fn fire(lua: &Lua, target: Instance, kind: &str, args: &[LuaValue]) {
    // Nobody ever interned a signal for this target and kind: firing is a
    // no-op (no handlers, no waiters), so skip the deferral check - which
    // walks the dom ancestry - entirely.
    let Some(id) = signal_id(lua, &target, kind) else {
        return;
    };
    fire_interned(lua, &target, kind, id, args);
}

/// Fires an already-interned signal id. `kind` only selects deferral behavior.
fn fire_interned(lua: &Lua, target: &Instance, kind: &str, id: u64, args: &[LuaValue]) {
    if should_defer(target, kind) && defer_fire(lua, id, args) {
        return;
    }
    fire_now(lua, id, args);
}

/// Fires `prefix .. suffix` (a tag-scoped signal kind such as
/// `cs_added:MyTag`) without allocating the kind for the common short names.
pub(crate) fn fire_with_prefix(
    lua: &Lua,
    target: Instance,
    prefix: &str,
    suffix: &str,
    args: &[LuaValue],
) {
    with_prefixed_kind(prefix, suffix, |kind| fire(lua, target, kind, args));
}

pub(crate) fn fire_property_changed(lua: &Lua, target: Instance, prop_name: &str) {
    fire_property_changed_with(lua, &target, prop_name, || match lua.create_string(prop_name) {
        Ok(name) => LuaValue::String(name),
        Err(_) => LuaValue::Nil,
    });
}

/// Fires the `prop:<name>` signal and `Changed` for one property write.
///
/// Both signal ids are found under a single index lock: most writes have no
/// listener for either, and then this costs one lock and one pair lookup with
/// nothing allocated. `changed_arg` builds the `Changed` argument and only
/// runs when something listens to `Changed`.
pub(crate) fn fire_property_changed_with(
    lua: &Lua,
    target: &Instance,
    prop_name: &str,
    changed_arg: impl FnOnce() -> LuaValue,
) {
    let (prop_id, changed_id) = with_prefixed_kind("prop:", prop_name, |kind| {
        let index = signal_index(lua);
        let by_key = lock_index(&index.by_key);
        match by_key.get(&(target.dom_id, target.dom_ref)) {
            Some(kinds) => (
                kinds.get(kind).copied(),
                kinds.get("event:Changed").copied(),
            ),
            None => (None, None),
        }
    });
    if prop_id.is_none() && changed_id.is_none() {
        return;
    }
    // Neither a property signal nor Changed is an ancestry event, so one
    // deferral decision covers both.
    let defer = should_defer(target, "event:Changed");
    let fire_one = |id: u64, args: &[LuaValue]| {
        if !(defer && defer_fire(lua, id, args)) {
            fire_now(lua, id, args);
        }
    };
    if let Some(id) = prop_id {
        fire_one(id, &[]);
    }
    if let Some(id) = changed_id {
        fire_one(id, &[changed_arg()]);
    }
}

pub(crate) fn disconnect_instance(lua: &Lua, target: Instance) {
    // Nothing was ever interned for this instance: no signals, no handlers.
    let index = signal_index(lua);
    let ids: Vec<u64> = {
        let by_key = lock_index(&index.by_key);
        match by_key.get(&(target.dom_id, target.dom_ref)) {
            Some(kinds) => kinds.values().copied().collect(),
            None => return,
        }
    };
    let Ok(reg) = registry(lua) else {
        return;
    };
    for id in ids {
        let Ok(state) = state_table(&reg, id) else {
            continue;
        };
        // Connections read their entry: dropping the tables disconnects all
        // of them at once, and the engine invalidates them on Destroy.
        if let Ok(fresh) = lua.create_table() {
            let _ = state.set("handlers", &fresh);
        }
        if let Ok(fresh) = lua.create_table() {
            let _ = state.set("order", &fresh);
        }
        let _ = state.set("live", 0);
        if let Ok(fresh) = lua.create_table() {
            let _ = state.set("waiters", &fresh);
        }
    }
}

/* ------------------------------------------------------------------ */
/* BindableEvent / BindableFunction / RemoteEvent / RemoteFunction     */
/* ------------------------------------------------------------------ */

const BINDABLE_EVENT_CLASS: &str = "BindableEvent";
const BINDABLE_FUNCTION_CLASS: &str = "BindableFunction";
const REMOTE_EVENT_CLASS: &str = "RemoteEvent";
const UNRELIABLE_REMOTE_EVENT_CLASS: &str = "UnreliableRemoteEvent";
const REMOTE_FUNCTION_CLASS: &str = "RemoteFunction";
const CALLBACK_REGISTRY_KEY: &str = "__sol_bindable_callbacks";

fn is_remote_event(target: &Instance) -> bool {
    target.is_a(REMOTE_EVENT_CLASS) || target.is_a(UNRELIABLE_REMOTE_EVENT_CLASS)
}

/*
    The implicit player argument of OnServerEvent / OnServerInvoke.

    Sol is one process, so there is no client to identify; the engine's
    first argument is simulated with the DataModel's Players.LocalPlayer,
    or nil when the place has none (or the instance is not in a DataModel).
    The argument slot is always present, so handlers written for Roblox
    (`function(player, ...)`) keep their positional contract.

    The DataModel, the Players service and the LocalPlayer ref are resolved
    in one dom borrow instead of three separate lookups.
*/
fn local_player_of(lua: &Lua, target: &Instance) -> LuaResult<LuaValue> {
    if target.is_destroyed() {
        return Ok(LuaValue::Nil);
    }
    let local_player = target.with_dom(|dom| {
        let Some(this) = dom.get_by_ref(target.dom_ref) else {
            return None;
        };
        let mut data_model_ref = (this.class.as_str() == "DataModel").then_some(target.dom_ref);
        if data_model_ref.is_none() {
            let mut ancestor_ref = this.parent();
            while ancestor_ref != dom.root_ref() {
                let Some(ancestor) = dom.get_by_ref(ancestor_ref) else {
                    break;
                };
                if ancestor.class.as_str() == "DataModel" {
                    data_model_ref = Some(ancestor_ref);
                    break;
                }
                ancestor_ref = ancestor.parent();
            }
        }
        let data_model = dom.get_by_ref(data_model_ref?)?;
        let players = data_model.children().iter().find_map(|child_ref| {
            dom.get_by_ref(*child_ref)
                .filter(|child| child.class.as_str() == "Players")
        })?;
        match players.properties.get(&rbx_dom_weak::ustr("LocalPlayer")) {
            Some(DomValue::Ref(referent)) => Some(*referent),
            _ => None,
        }
    });
    match local_player {
        Some(referent) => {
            super::opt_instance_to_lua(lua, Instance::new_opt(target.dom_id, referent))
        }
        None => Ok(LuaValue::Nil),
    }
}

fn expect_player_argument(member: &str, value: LuaValue) -> LuaResult<Instance> {
    let not_a_player =
        || LuaError::RuntimeError(format!("{member}: player argument must be a Player object"));
    match value {
        LuaValue::Nil => Err(LuaError::RuntimeError(
            "Argument 1 missing or nil".to_string(),
        )),
        LuaValue::UserData(userdata) => match userdata.borrow::<Instance>() {
            Ok(inst) if inst.is_a("Player") => Ok(*inst),
            _ => Err(not_a_player()),
        },
        _ => Err(not_a_player()),
    }
}

/// `OnInvoke` is a callback property, not a dom property: functions cannot
/// live in the dom, so callbacks are kept per instance in the registry.
fn callback_registry(lua: &Lua) -> LuaResult<LuaTable> {
    if let Ok(table) = lua.named_registry_value::<LuaTable>(CALLBACK_REGISTRY_KEY) {
        return Ok(table);
    }
    let table = lua.create_table()?;
    lua.set_named_registry_value(CALLBACK_REGISTRY_KEY, &table)?;
    Ok(table)
}

fn lua_type_name(value: &LuaValue) -> &'static str {
    match value {
        LuaValue::Nil => "nil",
        LuaValue::Boolean(_) => "boolean",
        LuaValue::Number(_) | LuaValue::Integer(_) => "number",
        LuaValue::String(_) => "string",
        LuaValue::Table(_) => "table",
        LuaValue::Function(_) => "function",
        LuaValue::Thread(_) => "thread",
        LuaValue::UserData(_) => "userdata",
        _ => "value",
    }
}

fn not_a_member(target: &Instance, member: &str) -> LuaError {
    LuaError::RuntimeError(format!(
        "{member} is not a valid member of {}",
        instance_error_display(target)
    ))
}

/*
    `BindableFunction:Invoke`, `RemoteFunction:InvokeServer` and
    `RemoteFunction:InvokeClient` are served as fields holding Lua closures
    rather than as Rust methods. The callback has to run in a pure Lua frame:
    when it errors, the error value must reach the caller's pcall unchanged -
    a string stays a string, a table stays the same table. An error crossing
    a Rust callback boundary is re-wrapped by mlua into an error userdata,
    which loses both the type and the identity.

    The closure is interned per member (not per instance), matching the
    engine, where every method lives on the shared class metatable:
    `bf1.Invoke == bf2.Invoke`. It dispatches on `self` through `keyOf`, so a
    call with another instance as self reaches that instance's callback, and
    a self of the wrong class fails like a member lookup. `resolver` supplies
    the implicit player argument for OnServerInvoke (see `local_player_of`).
*/
const INVOKE_FACTORY_LUA: &str = r#"
return function(callbacks, resolveKey, member, callbackName, mode, resolvePlayer, isPlayer, className)
    return function(self, ...)
        local key = resolveKey(self, className)
        if key == nil then
            error(member .. " is not a valid member of " .. self.ClassName .. ' "' .. self.Name .. '"', 0)
        end
        if mode == "client" then
            local player = ...
            if player == nil then
                error("Argument 1 missing or nil", 0)
            end
            if not isPlayer(player) then
                error(member .. ": player argument must be a Player object", 0)
            end
        end
        local record = callbacks[key]
        local callback = record ~= nil and record[callbackName] or nil
        if callback == nil then
            -- Real Roblox yields until a callback is assigned. A silent
            -- infinite yield would hang every script here, so Sol raises
            -- instead; this is a documented simulation, not engine behavior.
            error(member .. ": no callback registered", 0)
        end
        if mode == "server" then
            return callback(resolvePlayer(self), ...)
        elseif mode == "client" then
            return callback(select(2, ...))
        end
        return callback(...)
    end
end
"#;

fn invoke_factory(lua: &Lua) -> LuaResult<LuaFunction> {
    let reg = registry(lua)?;
    if let Ok(factory) = reg.get::<LuaFunction>("invoke_factory") {
        return Ok(factory);
    }
    let factory: LuaFunction = lua
        .load(INVOKE_FACTORY_LUA)
        .set_name("bindable.invoke")
        .eval()?;
    reg.set("invoke_factory", &factory)?;
    Ok(factory)
}

/// Resolves `(self, className)` to the `(dom_id, dom_ref)` registry key, or
/// nil when self is not an instance of that class. Runs as one Rust call so
/// the shared invoke closure can dispatch on `self` and reject a wrong self
/// with the engine's member-lookup error.
fn key_resolver(lua: &Lua) -> LuaResult<LuaFunction> {
    let reg = registry(lua)?;
    if let Ok(function) = reg.get::<LuaFunction>("key_resolver") {
        return Ok(function);
    }
    let function = lua.create_function(|_, (value, class): (LuaValue, String)| {
        if let LuaValue::UserData(userdata) = value
            && let Ok(instance) = userdata.borrow::<Instance>()
            && instance.is_a(&class)
        {
            return Ok(Some(instance_key(&instance)));
        }
        Ok(None)
    })?;
    reg.set("key_resolver", &function)?;
    Ok(function)
}

fn invoke_function(
    lua: &Lua,
    this: &Instance,
    member: &str,
    callback_name: &str,
    mode: &str,
) -> LuaResult<LuaValue> {
    let reg = registry(lua)?;
    // One closure per member, shared by every instance of the class, so
    // identity matches the engine and the cache can stay strong (bounded by
    // the handful of invoke members).
    let cache: LuaTable = match reg.get::<LuaTable>("invoke_functions") {
        Ok(cache) => cache,
        Err(_) => {
            let cache = lua.create_table()?;
            reg.set("invoke_functions", &cache)?;
            cache
        }
    };
    if let Ok(LuaValue::Function(invoke)) = cache.get::<LuaValue>(member) {
        return Ok(LuaValue::Function(invoke));
    }
    let class_name = if this.is_a(BINDABLE_FUNCTION_CLASS) {
        BINDABLE_FUNCTION_CLASS
    } else {
        REMOTE_FUNCTION_CLASS
    };
    let resolver = if mode == "server" {
        LuaValue::Function(player_resolver(lua)?)
    } else {
        LuaValue::Nil
    };
    let invoke: LuaFunction = invoke_factory(lua)?.call((
        callback_registry(lua)?,
        key_resolver(lua)?,
        member,
        callback_name,
        mode,
        resolver,
        player_checker(lua)?,
        class_name,
    ))?;
    cache.set(member, &invoke)?;
    Ok(LuaValue::Function(invoke))
}

/// Resolves the implicit player argument at call time (LocalPlayer may be
/// assigned after the invoke closure was created).
fn player_resolver(lua: &Lua) -> LuaResult<LuaFunction> {
    let reg = registry(lua)?;
    if let Ok(resolver) = reg.get::<LuaFunction>("player_resolver") {
        return Ok(resolver);
    }
    let resolver = lua.create_function(|lua: &Lua, this: LuaValue| {
        let LuaValue::UserData(userdata) = this else {
            return Ok(LuaValue::Nil);
        };
        let instance = match userdata.borrow::<Instance>() {
            Ok(instance) => *instance,
            Err(_) => return Ok(LuaValue::Nil),
        };
        local_player_of(lua, &instance)
    })?;
    reg.set("player_resolver", &resolver)?;
    Ok(resolver)
}

/// Type test used by InvokeClient's argument validation, which runs in the
/// Lua closure so the engine-style error stays a plain string.
fn player_checker(lua: &Lua) -> LuaResult<LuaFunction> {
    let reg = registry(lua)?;
    if let Ok(checker) = reg.get::<LuaFunction>("player_checker") {
        return Ok(checker);
    }
    let checker = lua.create_function(|_: &Lua, value: LuaValue| {
        if let LuaValue::UserData(userdata) = value
            && let Ok(instance) = userdata.borrow::<Instance>()
        {
            return Ok(instance.is_a("Player"));
        }
        Ok(false)
    })?;
    reg.set("player_checker", &checker)?;
    Ok(checker)
}

fn callback_record(lua: &Lua, this: &Instance) -> LuaResult<LuaTable> {
    let registry = callback_registry(lua)?;
    let key = instance_key(this);
    match registry.get::<LuaTable>(key.as_str()) {
        Ok(record) => Ok(record),
        Err(_) => {
            let record = lua.create_table()?;
            registry.set(key.as_str(), &record)?;
            Ok(record)
        }
    }
}

/// Callback members can only be assigned, never read, in the engine.
fn callback_member_get(
    lua: &Lua,
    this: &Instance,
    member: &str,
    class_name: &str,
) -> LuaResult<LuaValue> {
    if this.is_a(class_name) {
        Err(LuaError::RuntimeError(format!(
            "{member} is a callback member of {class_name}; you can only set the callback value, get is not available"
        )))
    } else {
        super::humanoid::generic_property_get(lua, this, member)
    }
}

fn callback_member_set(
    lua: &Lua,
    this: &Instance,
    member: &str,
    class_name: &str,
    value: LuaValue,
) -> LuaResult<()> {
    if !this.is_a(class_name) {
        return super::humanoid::generic_property_set(lua, this, member, value);
    }
    match value {
        LuaValue::Function(callback) => callback_record(lua, this)?.set(member, callback),
        LuaValue::Nil => callback_record(lua, this)?.set(member, LuaValue::Nil),
        other => Err(LuaError::RuntimeError(format!(
            "invalid argument #3 (function expected, got {})",
            lua_type_name(&other)
        ))),
    }
}

/// Event members are read-only properties: assigning one (even nil) errors.
fn read_only_member_set(
    lua: &Lua,
    this: &Instance,
    member: &str,
    is_owning_class: bool,
    value: LuaValue,
) -> LuaResult<()> {
    if is_owning_class {
        Err(LuaError::RuntimeError(format!(
            "Unable to assign property {member}. Property is read only"
        )))
    } else {
        super::humanoid::generic_property_set(lua, this, member, value)
    }
}

/// Fields for the bindable and remote classes. Wired from
/// `humanoid::add_fields` because that is the one class module the Instance
/// userdata registers.
pub(crate) fn add_bindable_fields<F: LuaUserDataFields<Instance>>(fields: &mut F) {
    fields.add_field_method_get("OnInvoke", |lua, this: &Instance| {
        callback_member_get(lua, this, "OnInvoke", BINDABLE_FUNCTION_CLASS)
    });
    fields.add_field_method_set("OnInvoke", |lua, this: &mut Instance, value: LuaValue| {
        callback_member_set(lua, this, "OnInvoke", BINDABLE_FUNCTION_CLASS, value)
    });
    fields.add_field_method_get("OnServerInvoke", |lua, this: &Instance| {
        callback_member_get(lua, this, "OnServerInvoke", REMOTE_FUNCTION_CLASS)
    });
    fields.add_field_method_set(
        "OnServerInvoke",
        |lua, this: &mut Instance, value: LuaValue| {
            callback_member_set(lua, this, "OnServerInvoke", REMOTE_FUNCTION_CLASS, value)
        },
    );
    fields.add_field_method_get("OnClientInvoke", |lua, this: &Instance| {
        callback_member_get(lua, this, "OnClientInvoke", REMOTE_FUNCTION_CLASS)
    });
    fields.add_field_method_set(
        "OnClientInvoke",
        |lua, this: &mut Instance, value: LuaValue| {
            callback_member_set(lua, this, "OnClientInvoke", REMOTE_FUNCTION_CLASS, value)
        },
    );
    fields.add_field_method_get("Invoke", |lua, this: &Instance| {
        if this.is_a(BINDABLE_FUNCTION_CLASS) {
            invoke_function(lua, this, "Invoke", "OnInvoke", "none")
        } else {
            super::humanoid::generic_property_get(lua, this, "Invoke")
        }
    });
    fields.add_field_method_set("Event", |lua, this: &mut Instance, value: LuaValue| {
        let owning = this.is_a(BINDABLE_EVENT_CLASS);
        read_only_member_set(lua, this, "Event", owning, value)
    });
    fields.add_field_method_set(
        "OnServerEvent",
        |lua, this: &mut Instance, value: LuaValue| {
            let owning = is_remote_event(this);
            read_only_member_set(lua, this, "OnServerEvent", owning, value)
        },
    );
    fields.add_field_method_set(
        "OnClientEvent",
        |lua, this: &mut Instance, value: LuaValue| {
            let owning = is_remote_event(this);
            read_only_member_set(lua, this, "OnClientEvent", owning, value)
        },
    );
    fields.add_field_method_get("InvokeServer", |lua, this: &Instance| {
        if this.is_a(REMOTE_FUNCTION_CLASS) {
            invoke_function(lua, this, "InvokeServer", "OnServerInvoke", "server")
        } else {
            super::humanoid::generic_property_get(lua, this, "InvokeServer")
        }
    });
    fields.add_field_method_get("InvokeClient", |lua, this: &Instance| {
        if this.is_a(REMOTE_FUNCTION_CLASS) {
            invoke_function(lua, this, "InvokeClient", "OnClientInvoke", "client")
        } else {
            super::humanoid::generic_property_get(lua, this, "InvokeClient")
        }
    });
}

/// Methods for the bindable and remote classes, wired from
/// `humanoid::add_methods`.
pub(crate) fn add_bindable_methods<M: LuaUserDataMethods<Instance>>(methods: &mut M) {
    methods.add_method("Fire", |lua, this: &Instance, args: LuaMultiValue| {
        if !this.is_a(BINDABLE_EVENT_CLASS) {
            return Err(not_a_member(this, "Fire"));
        }
        // Nobody ever accessed Event: the fire is a guaranteed no-op.
        if !has_signal(lua, this, "event:Event") {
            return Ok(());
        }
        fire(lua, *this, "event:Event", &args.into_vec());
        Ok(())
    });
    // RemoteEvent / UnreliableRemoteEvent. There is no client to send to in a
    // single process, so each Fire* delivers to the matching in-process
    // signal instead: FireServer -> OnServerEvent (with the implicit player
    // argument) and FireClient / FireAllClients -> OnClientEvent.
    methods.add_method("FireServer", |lua, this: &Instance, args: LuaMultiValue| {
        if !is_remote_event(this) {
            return Err(not_a_member(this, "FireServer"));
        }
        // No listener: skip resolving the player and building the arg list.
        if !has_signal(lua, this, "event:OnServerEvent") {
            return Ok(());
        }
        let player = local_player_of(lua, this)?;
        if args.is_empty() {
            fire(lua, *this, "event:OnServerEvent", &[player]);
        } else {
            let mut values = Vec::with_capacity(args.len() + 1);
            values.push(player);
            values.extend(args.into_vec());
            fire(lua, *this, "event:OnServerEvent", &values);
        }
        Ok(())
    });
    methods.add_method(
        "FireClient",
        |lua, this: &Instance, (player, args): (LuaValue, LuaMultiValue)| {
            if !is_remote_event(this) {
                return Err(not_a_member(this, "FireClient"));
            }
            // The player argument is validated even with no listeners.
            expect_player_argument("FireClient", player)?;
            if !has_signal(lua, this, "event:OnClientEvent") {
                return Ok(());
            }
            fire(lua, *this, "event:OnClientEvent", &args.into_vec());
            Ok(())
        },
    );
    methods.add_method(
        "FireAllClients",
        |lua, this: &Instance, args: LuaMultiValue| {
            if !is_remote_event(this) {
                return Err(not_a_member(this, "FireAllClients"));
            }
            if !has_signal(lua, this, "event:OnClientEvent") {
                return Ok(());
            }
            fire(lua, *this, "event:OnClientEvent", &args.into_vec());
            Ok(())
        },
    );
}

impl LuaUserData for RbxSignal {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "RBXScriptSignal");
        // `Wait` is a field, not a method: it must be a Lua function so it
        // can suspend the caller between polls. See `WAIT_IMPL_LUA`.
        fields.add_field_method_get("Wait", |lua, _| wait_function(lua));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::ToString, |_, this, ()| {
            Ok(format!("Signal {}", this.name))
        });
        methods.add_method("Connect", |lua, this, handler: LuaValue| {
            connect(lua, this, expect_handler(handler)?, false)
        });
        methods.add_method("Once", |lua, this, handler: LuaValue| {
            connect(lua, this, expect_handler(handler)?, true)
        });
        methods.add_method("ConnectParallel", |lua, this, handler: LuaValue| {
            // Sol has no parallel Luau phase: every caller is script code,
            // so this connects like the engine does inside scripts. The
            // engine only rejects it outside scripts, such as the command bar.
            connect(lua, this, expect_handler(handler)?, false)
        });
    }
}

impl LuaUserData for RbxConnection {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "RBXScriptConnection");
        fields.add_field_method_get("Connected", |lua, this| {
            Ok(entry_connected(lua, this.signal_id, this.conn_id))
        });
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::ToString, |_, _, ()| {
            Ok("RBXScriptConnection".to_string())
        });
        methods.add_method("Disconnect", |lua, this, ()| {
            disconnect_entry(lua, this.signal_id, this.conn_id);
            Ok(())
        });
    }
}
