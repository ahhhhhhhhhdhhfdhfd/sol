/*!
    State kept for destroyed instances.

    `Instance:Destroy()` only detaches an instance - `Parent` becomes nil and
    locked, connections are disconnected and children are destroyed the same
    way - but the object itself stays a normal, addressable instance whose
    properties and attributes remain readable and writable. The engine keeps
    the object alive; Sol drops the dom entry, so the state a destroyed
    instance still needs - stored properties, attributes and CollectionService
    tags - is captured at destroy time into one Rust-owned snapshot per node.

    The snapshots live in a per-Lua table keyed by the canonical instance
    userdata with weak keys: a snapshot stays alive exactly as long as the
    script can still reach the destroyed instance, and is collected with it.
*/

use std::collections::BTreeMap;

use mlua::prelude::*;
use rbx_dom_weak::{
    UstrMap,
    types::{Ref as DomRef, Variant as DomValue},
    ustr,
};

use super::{Instance, dom_registry::DomId};

const DESTROYED_STATE_REGISTRY_KEY: &str = "__sol_destroyed_instance_state";
const DESTROYED_CLASS_REGISTRY_KEY: &str = "__sol_destroyed_instance_class";

/// `dom:ref` -> class name for every destroyed instance. The dom no longer
/// knows the class once the entry is gone, but a live attribute or stored
/// property can still hold a reference to a destroyed instance.
fn class_cache(lua: &Lua) -> Option<LuaTable> {
    if let Ok(table) = lua.named_registry_value::<LuaTable>(DESTROYED_CLASS_REGISTRY_KEY) {
        return Some(table);
    }
    let table = lua.create_table().ok()?;
    lua.set_named_registry_value(DESTROYED_CLASS_REGISTRY_KEY, &table)
        .ok()?;
    Some(table)
}

fn remember_class(lua: &Lua, inst: &Instance) {
    if let Some(classes) = class_cache(lua) {
        let _ = classes.set(
            format!("{}:{}", inst.dom_id, inst.dom_ref),
            inst.get_class_name(),
        );
    }
}

/// Resolves a dom referent to an `Instance`, the way `Instance::new_opt` does,
/// but also answers for referents that have been destroyed. Destroyed
/// instances are absent from the dom, so the class name captured at destroy
/// time stands in for the dom lookup. (The property snapshot itself is keyed
/// by the canonical userdata; if nothing kept that userdata alive, the
/// recreated object reads as a default instance.)
pub(crate) fn instance_from_ref(lua: &Lua, dom_id: DomId, dom_ref: DomRef) -> Option<Instance> {
    if let Some(inst) = Instance::new_opt(dom_id, dom_ref) {
        return Some(inst);
    }
    let classes = class_cache(lua)?;
    let name: String = classes.raw_get(format!("{dom_id}:{dom_ref}")).ok()?;
    Some(Instance {
        dom_id,
        dom_ref,
        class_name: ustr(&name),
    })
}

/// Everything a destroyed instance keeps after its dom entry is gone.
#[derive(Debug, Default)]
pub(crate) struct DestroyedState {
    /// Stored (explicitly set) properties, cloned from the dom node at
    /// destroy time and updated by writes made after the destroy.
    pub(crate) properties: UstrMap<DomValue>,
    pub(crate) attributes: BTreeMap<String, DomValue>,
    /// CollectionService tags carried at destroy time and any added or
    /// removed through the instance afterwards.
    pub(crate) tags: Vec<String>,
}

impl LuaUserData for DestroyedState {}

fn state_cache(lua: &Lua) -> Option<LuaTable> {
    if let Ok(table) = lua.named_registry_value::<LuaTable>(DESTROYED_STATE_REGISTRY_KEY) {
        return Some(table);
    }
    let table = lua.create_table().ok()?;
    let meta = lua.create_table().ok()?;
    meta.set("__mode", "k").ok()?;
    table.set_metatable(Some(meta)).ok()?;
    lua.set_named_registry_value(DESTROYED_STATE_REGISTRY_KEY, &table)
        .ok()?;
    Some(table)
}

/// Stores `state` for the destroyed instance behind its canonical userdata.
pub(crate) fn install_state(lua: &Lua, userdata: &LuaAnyUserData, state: DestroyedState) {
    let Some(cache) = state_cache(lua) else {
        return;
    };
    let _ = cache.raw_set(userdata.clone(), state);
}

/// Runs `f` over the state of a destroyed instance, or returns `None` when no
/// snapshot exists for it (the instance was never seen by `Destroy`).
pub(crate) fn with_state<R>(
    lua: &Lua,
    userdata: &LuaAnyUserData,
    f: impl FnOnce(&mut DestroyedState) -> R,
) -> Option<R> {
    let cache = state_cache(lua)?;
    let state: LuaAnyUserData = cache.raw_get(userdata.clone()).ok()?;
    let mut state = state.borrow_mut::<DestroyedState>().ok()?;
    Some(f(&mut state))
}

/// Number of surviving destroyed-instance snapshots that carry `tag`.
///
/// Destroyed instances are absent from the dom walk CollectionService uses
/// for its pool queries, so the pool-level `TagAdded` / `TagRemoved`
/// bookkeeping asks here as well: a tag held only by reachable destroyed
/// instances is still in the pool.
pub(crate) fn count_with_tag(lua: &Lua, tag: &str) -> usize {
    let Some(cache) = state_cache(lua) else {
        return 0;
    };
    let mut count = 0;
    for pair in cache.pairs::<LuaValue, LuaValue>() {
        let Ok((_, LuaValue::UserData(state_ud))) = pair else {
            continue;
        };
        if let Ok(state) = state_ud.borrow::<DestroyedState>()
            && state.tags.iter().any(|held| held == tag)
        {
            count += 1;
        }
    }
    count
}

/// Captures the dom-backed state of `inst` right before it is destroyed.
pub(crate) fn capture(lua: &Lua, inst: Instance) {
    // One dom read for liveness and the stored properties; the node vanishes
    // from the dom once `Destroy` runs, so this must happen first.
    let stored = super::dom_registry::with(inst.dom_id, |dom| {
        dom.get_by_ref(inst.dom_ref)
            .map(|node| node.properties.clone())
    })
    .flatten();
    let Some(properties) = stored else {
        return;
    };
    remember_class(lua, &inst);
    let Ok(LuaValue::UserData(userdata)) = super::instance_to_lua(lua, inst) else {
        return;
    };
    install_state(
        lua,
        &userdata,
        DestroyedState {
            properties,
            attributes: inst.get_attributes(),
            tags: inst.get_tags(),
        },
    );
}
