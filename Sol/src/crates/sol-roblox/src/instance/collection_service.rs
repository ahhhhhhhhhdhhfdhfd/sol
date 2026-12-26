/*!
    `CollectionService` emulation.

    Tag storage lives on each tagged instance (the same pool backing the
    per-instance `AddTag` / `GetTags` / `HasTag` / `RemoveTag` methods), so
    service-level and instance-level operations always agree. The tag pool is
    process-wide, like the engine's: `GetTagged`, `GetAllTags`, the tag-pool
    events and the per-tag signals walk every registered dom, so instances
    that live in another document - or at a dom root, not yet parented into a
    DataModel tree - are still part of it. Doms are visited in ascending id
    (creation) order for deterministic results.
*/

use mlua::prelude::*;
use rbx_dom_weak::{Instance as DomInstance, types::Ref as DomRef};

use crate::shared::classes::add_class_restricted_method;

use super::{Instance, base, dom_registry, instance_to_lua, instances_to_lua, signals};

pub(crate) const CLASS_NAME: &str = "CollectionService";

pub fn add_methods<M: LuaUserDataMethods<Instance>>(methods: &mut M) {
    methods.add_method("AddTag", cs_add_tag);
    methods.add_method("RemoveTag", cs_remove_tag);
    methods.add_method("HasTag", cs_has_tag);
    methods.add_method("GetTags", cs_get_tags);
    add_class_restricted_method(methods, CLASS_NAME, "GetTagged", cs_get_tagged);
    add_class_restricted_method(methods, CLASS_NAME, "GetCollection", cs_get_collection);
    add_class_restricted_method(
        methods,
        CLASS_NAME,
        "GetAllTags",
        |lua, this, _args: LuaMultiValue| cs_get_all_tags(lua, this),
    );
    add_class_restricted_method(
        methods,
        CLASS_NAME,
        "GetInstanceAddedSignal",
        cs_get_instance_added_signal,
    );
    add_class_restricted_method(
        methods,
        CLASS_NAME,
        "GetInstanceRemovedSignal",
        cs_get_instance_removed_signal,
    );
}

fn instance_value(lua: &Lua, inst: Instance) -> LuaValue {
    instance_to_lua(lua, inst).unwrap_or(LuaValue::Nil)
}

fn string_value(lua: &Lua, value: &str) -> LuaValue {
    lua.create_string(value)
        .map(LuaValue::String)
        .unwrap_or(LuaValue::Nil)
}

fn has_tag_property(inst: &DomInstance, tag: &str) -> bool {
    match inst.properties.get(&rbx_dom_weak::ustr("Tags")) {
        Some(rbx_dom_weak::types::Variant::Tags(tags)) => tags.iter().any(|value| value == tag),
        _ => false,
    }
}

/// The canonical userdata of a destroyed instance. Its tag list lives in the
/// destroy-time snapshot keyed by that userdata, not in the dom.
fn snapshot_userdata(lua: &Lua, inst: Instance) -> Option<LuaAnyUserData> {
    match instance_to_lua(lua, inst) {
        Ok(LuaValue::UserData(userdata)) => Some(userdata),
        _ => None,
    }
}

/// Tags of a destroyed instance, from its snapshot (empty when the snapshot
/// has already been collected with the userdata).
pub(crate) fn destroyed_get_tags(lua: &Lua, inst: &Instance) -> Vec<String> {
    let Some(userdata) = snapshot_userdata(lua, *inst) else {
        return Vec::new();
    };
    super::destroyed::with_state(lua, &userdata, |state| state.tags.clone()).unwrap_or_default()
}

/// Whether a destroyed instance's snapshot carries `tag`.
pub(crate) fn destroyed_has_tag(lua: &Lua, inst: &Instance, tag: &str) -> bool {
    let Some(userdata) = snapshot_userdata(lua, *inst) else {
        return false;
    };
    super::destroyed::with_state(lua, &userdata, |state| {
        state.tags.iter().any(|held| held == tag)
    })
    .unwrap_or(false)
}

/// Adds `tag` to a destroyed instance's snapshot. Returns whether the tag was
/// newly added (false when it was already there or the snapshot is gone).
fn destroyed_add_tag(lua: &Lua, inst: &Instance, tag: &str) -> bool {
    let Some(userdata) = snapshot_userdata(lua, *inst) else {
        return false;
    };
    super::destroyed::with_state(lua, &userdata, |state| {
        if state.tags.iter().any(|held| held == tag) {
            false
        } else {
            state.tags.push(tag.to_string());
            true
        }
    })
    .unwrap_or(false)
}

/// Removes `tag` from a destroyed instance's snapshot. Returns whether it was
/// present (and therefore removed).
fn destroyed_remove_tag(lua: &Lua, inst: &Instance, tag: &str) -> bool {
    let Some(userdata) = snapshot_userdata(lua, *inst) else {
        return false;
    };
    super::destroyed::with_state(lua, &userdata, |state| {
        let before = state.tags.len();
        state.tags.retain(|held| held != tag);
        state.tags.len() != before
    })
    .unwrap_or(false)
}

/**
    Walks every instance of every registered dom, in a deterministic order:
    doms by ascending id (their creation order), each dom depth-first preorder
    from the dom root (excluding the root itself).

    Preorder - a parent before its children, siblings in child-list order - is
    the engine's descendant order and the closest available approximation of
    creation order: `rbx_dom_weak` referents are random, so no true creation
    timestamp exists to sort by.

    The visitor runs against the borrowed dom while its registry lock is held,
    so it must not call back into any Instance method - it gets the raw
    [`DomInstance`](rbx_dom_weak::Instance) instead. Returning `true` stops
    the walk early.

    The engine keeps one process-wide tag pool, so pool queries and tag
    signals are not scoped to a single document. Ascending ids keep the result
    stable even though the registry stores doms in a `HashMap` whose iteration
    order is unspecified.
*/
fn walk_pool(mut visit: impl FnMut(dom_registry::DomId, DomRef, &DomInstance) -> bool) {
    for dom_id in dom_registry::dom_ids() {
        let stopped = dom_registry::with(dom_id, |dom| {
            let mut stack: Vec<DomRef> = Vec::new();
            if let Some(root) = dom.get_by_ref(dom.root_ref()) {
                stack.extend(root.children().iter().rev().copied());
            }
            while let Some(referent) = stack.pop() {
                let Some(inst) = dom.get_by_ref(referent) else {
                    continue;
                };
                if visit(dom_id, referent, inst) {
                    return true;
                }
                stack.extend(inst.children().iter().rev().copied());
            }
            false
        })
        .unwrap_or(false);
        if stopped {
            return;
        }
    }
}

/// Every `CollectionService` in the pool, plus whether `tag` is held anywhere.
/// One walk answers both questions, so a tag change needs a single pass.
fn scan_pool(tag: &str) -> (Vec<Instance>, bool) {
    let mut services = Vec::new();
    let mut present = false;
    walk_pool(|dom_id, referent, inst| {
        if inst.class.as_str() == CLASS_NAME {
            services.push(Instance::from_dom_instance(dom_id, referent, inst));
        }
        if !present && has_tag_property(inst, tag) {
            present = true;
        }
        false
    });
    (services, present)
}

fn pool_tagged(tag: &str) -> Vec<Instance> {
    let mut out = Vec::new();
    walk_pool(|dom_id, referent, inst| {
        if has_tag_property(inst, tag) {
            out.push(Instance::from_dom_instance(dom_id, referent, inst));
        }
        false
    });
    out
}

fn pool_all_tags() -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut tags: Vec<String> = Vec::new();
    walk_pool(|_, _, inst| {
        if let Some(rbx_dom_weak::types::Variant::Tags(list)) =
            inst.properties.get(&rbx_dom_weak::ustr("Tags"))
        {
            for tag in list.iter() {
                let tag = tag.to_string();
                if seen.insert(tag.clone()) {
                    tags.push(tag);
                }
            }
        }
        false
    });
    tags
}

/**
    Per-Lua-state record of the pool-level tag events already delivered.

    `TagAdded` fires when a tag enters the process-wide pool and `TagRemoved`
    when the last holder leaves it, so a tag's state is a single bit: `true`
    while the pool contains it, `false` once `TagRemoved` was delivered.
    Destroying a subtree removes every node before any signal runs, so a
    multi-node cascade would otherwise report `TagRemoved` once per node -
    the bit collapses that to the single engine event. It is kept in the Lua
    registry (not in Rust statics) because the pool is shared between
    documents but the events are delivered per Lua state.
*/
const POOL_TAG_STATE_KEY: &str = "__sol_roblox_cs_pool_tags";

fn pool_tag_state(lua: &Lua) -> Option<LuaTable> {
    if let Ok(table) = lua.named_registry_value::<LuaTable>(POOL_TAG_STATE_KEY) {
        return Some(table);
    }
    let table = lua.create_table().ok()?;
    lua.set_named_registry_value(POOL_TAG_STATE_KEY, &table)
        .ok()?;
    Some(table)
}

fn pool_tag_present(lua: &Lua, tag: &str) -> Option<bool> {
    let state = pool_tag_state(lua)?;
    match state.get::<LuaValue>(tag) {
        Ok(LuaValue::Boolean(present)) => Some(present),
        _ => None,
    }
}

fn set_pool_tag_present(lua: &Lua, tag: &str, present: bool) {
    if let Some(state) = pool_tag_state(lua) {
        let _ = state.set(tag, present);
    }
}

fn notify_tag_added(
    lua: &Lua,
    target: &Instance,
    tag: &str,
    pool_was_empty: bool,
    services: &[Instance],
) {
    let value = instance_value(lua, *target);
    let tag_value = string_value(lua, tag);
    for service in services {
        signals::fire(
            lua,
            *service,
            "event:ItemAdded",
            std::slice::from_ref(&value),
        );
        signals::fire_with_prefix(
            lua,
            *service,
            "cs_added:",
            tag,
            std::slice::from_ref(&value),
        );
        if pool_was_empty {
            signals::fire(
                lua,
                *service,
                "event:TagAdded",
                std::slice::from_ref(&tag_value),
            );
        }
    }
}

fn notify_tag_removed(
    lua: &Lua,
    target: &Instance,
    tag: &str,
    pool_now_empty: bool,
    services: &[Instance],
) {
    // ItemRemoved stays per instance, but TagRemoved is a pool-level event:
    // only the first report of the tag leaving the pool is delivered.
    let report_tag_removed = if pool_now_empty {
        let already_reported = pool_tag_present(lua, tag) == Some(false);
        set_pool_tag_present(lua, tag, false);
        !already_reported
    } else {
        set_pool_tag_present(lua, tag, true);
        false
    };
    let value = instance_value(lua, *target);
    let tag_value = string_value(lua, tag);
    for service in services {
        signals::fire(
            lua,
            *service,
            "event:ItemRemoved",
            std::slice::from_ref(&value),
        );
        signals::fire_with_prefix(
            lua,
            *service,
            "cs_removed:",
            tag,
            std::slice::from_ref(&value),
        );
        if report_tag_removed {
            signals::fire(
                lua,
                *service,
                "event:TagRemoved",
                std::slice::from_ref(&tag_value),
            );
        }
    }
}

/**
    Adds `tag` to `target` if it does not already carry it, firing the
    CollectionService tag signals on any change.
*/
pub(crate) fn add_tagged(lua: &Lua, target: &Instance, tag: &str) {
    // A destroyed instance still accepts tags: they live in its snapshot,
    // while the tag-pool events keep firing on the CollectionService.
    if target.is_destroyed() {
        if destroyed_has_tag(lua, target, tag) {
            return;
        }
        // The pool is scanned once: services for the event fan-out, and
        // whether a live instance already holds the tag (deciding TagAdded).
        // Tags held only by other destroyed snapshots count too.
        let (services, live_present) = scan_pool(tag);
        let was_present = live_present || super::destroyed::count_with_tag(lua, tag) > 0;
        if !destroyed_add_tag(lua, target, tag) {
            return;
        }
        set_pool_tag_present(lua, tag, true);
        notify_tag_added(lua, target, tag, !was_present, &services);
        return;
    }
    if target.has_tag(tag) {
        return;
    }
    // The pool is scanned once: services for the event fan-out, and whether
    // the tag was already held (deciding TagAdded).
    let (services, live_present) = scan_pool(tag);
    let was_present = live_present || super::destroyed::count_with_tag(lua, tag) > 0;
    target.add_tag(tag);
    set_pool_tag_present(lua, tag, true);
    notify_tag_added(lua, target, tag, !was_present, &services);
}

/**
    Removes `tag` from `target` if present, firing the CollectionService
    tag signals on any change.
*/
pub(crate) fn remove_tagged(lua: &Lua, target: &Instance, tag: &str) {
    if target.is_destroyed() {
        if !destroyed_has_tag(lua, target, tag) {
            return;
        }
        let (services, live_present) = scan_pool(tag);
        if !destroyed_remove_tag(lua, target, tag) {
            return;
        }
        let present = live_present || super::destroyed::count_with_tag(lua, tag) > 0;
        notify_tag_removed(lua, target, tag, !present, &services);
        return;
    }
    if !target.has_tag(tag) {
        return;
    }
    target.remove_tag(tag);
    let (services, live_present) = scan_pool(tag);
    let present = live_present || super::destroyed::count_with_tag(lua, tag) > 0;
    notify_tag_removed(lua, target, tag, !present, &services);
}

/**
    Fires the tag-removed signals for an instance that has already been
    destroyed (its tags are reported from the pre-destroy snapshot).
*/
pub(crate) fn notify_tag_removed_after_destroy(lua: &Lua, target: &Instance, tag: &str) {
    let (services, present) = scan_pool(tag);
    notify_tag_removed(lua, target, tag, !present, &services);
}

/**
    Accepts both call forms used by scripts and tests:

    - method form on an instance: `part:AddTag("tag")`
    - service form: `CollectionService:AddTag(part, "tag")`

    Returns the target instance and the tag string, validating both.
*/
fn target_and_tag(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<(Instance, String)> {
    let vals = args.into_vec();
    let (target, tag_val) = match vals.first() {
        Some(LuaValue::UserData(_)) => {
            let target = *LuaUserDataRef::<Instance>::from_lua(
                vals.first().cloned().unwrap_or(LuaValue::Nil),
                lua,
            )?;
            let tag = vals.get(1).cloned().unwrap_or(LuaValue::Nil);
            (target, tag)
        }
        _ => (*this, vals.first().cloned().unwrap_or(LuaValue::Nil)),
    };
    let tag = base::cast_string_arg(&tag_val)?;
    Ok((target, tag))
}

fn cs_add_tag(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let (target, tag) = target_and_tag(lua, this, args)?;
    add_tagged(lua, &target, &tag);
    Ok(())
}

fn cs_remove_tag(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let (target, tag) = target_and_tag(lua, this, args)?;
    remove_tagged(lua, &target, &tag);
    Ok(())
}

fn cs_has_tag(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<bool> {
    let (target, tag) = target_and_tag(lua, this, args)?;
    if target.is_destroyed() {
        return Ok(destroyed_has_tag(lua, &target, &tag));
    }
    Ok(target.has_tag(&tag))
}

fn cs_get_tags(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<Vec<String>> {
    let vals = args.into_vec();
    let target = match vals.first() {
        Some(LuaValue::UserData(_)) => *LuaUserDataRef::<Instance>::from_lua(
            vals.first().cloned().unwrap_or(LuaValue::Nil),
            lua,
        )?,
        _ => *this,
    };
    if target.is_destroyed() {
        return Ok(destroyed_get_tags(lua, &target));
    }
    Ok(target.get_tags())
}

fn cs_get_tagged(lua: &Lua, this: &Instance, tag: String) -> LuaResult<LuaValue> {
    base::ensure_not_destroyed(this)?;
    instances_to_lua(lua, pool_tagged(&tag))
}

fn pool_of_class(class_name: &str) -> Vec<Instance> {
    let mut out = Vec::new();
    walk_pool(|dom_id, referent, inst| {
        if inst.class.as_str() == class_name {
            out.push(Instance::from_dom_instance(dom_id, referent, inst));
        }
        false
    });
    out
}

/// `GetCollection(class)` - the deprecated class query behind the old
/// collection classes. CollectionService.yaml documents it as "all instances
/// of a given class which are in the DataModel", not a tag lookup.
fn cs_get_collection(lua: &Lua, this: &Instance, class_name: String) -> LuaResult<LuaValue> {
    base::ensure_not_destroyed(this)?;
    instances_to_lua(lua, pool_of_class(&class_name))
}

fn cs_get_all_tags(_lua: &Lua, this: &Instance) -> LuaResult<Vec<String>> {
    base::ensure_not_destroyed(this)?;
    Ok(pool_all_tags())
}

fn cs_get_instance_added_signal(lua: &Lua, this: &Instance, tag: LuaValue) -> LuaResult<LuaValue> {
    base::ensure_not_destroyed(this)?;
    let tag = base::cast_string_arg(&tag)?;
    signals::get_signal(lua, *this, &format!("cs_added:{tag}"), "ItemAdded")
}

fn cs_get_instance_removed_signal(
    lua: &Lua,
    this: &Instance,
    tag: LuaValue,
) -> LuaResult<LuaValue> {
    base::ensure_not_destroyed(this)?;
    let tag = base::cast_string_arg(&tag)?;
    signals::get_signal(lua, *this, &format!("cs_removed:{tag}"), "ItemRemoved")
}
