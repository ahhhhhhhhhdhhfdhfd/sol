use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};

use mlua::{AppDataRef, prelude::*};
use thiserror::Error;

use super::Instance;
use crate::shared::instance::{class_exists, class_name_chain};

/// Members registered for one namespace: methods, getters or setters.
///
/// Both maps live under one lock so a lookup never observes a half-updated
/// registry, and so the resolution cache is invalidated atomically with the
/// insert that invalidates it.
#[derive(Debug, Default)]
struct MemberMap {
    /// Class name -> member name -> registry key.
    entries: HashMap<String, HashMap<String, LuaRegistryKey>>,
    /// Class name -> member name -> name of the class in the chain that owns
    /// the member.
    ///
    /// Class chains and registry contents are both effectively immutable
    /// between registrations (a custom class can not be re-registered and a
    /// member can not be replaced), so a resolved hit is valid until the next
    /// insert. This turns every repeat lookup from a chain walk with a hash
    /// lookup per level into a single hash lookup. Misses are not cached:
    /// a class that does not exist yet may appear later.
    resolved: HashMap<String, HashMap<String, String>>,
}

impl MemberMap {
    /// Locks the map, recovering from poisoning.
    ///
    /// A panic in one thread's callback must not brick every later lookup:
    /// each operation is atomic under the lock, so the map is still
    /// structurally sound after the panic.
    fn lock(map: &Mutex<Self>) -> MutexGuard<'_, Self> {
        match map.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Inserts a member, returning `false` if the exact class already has it.
    fn insert(&mut self, class_name: &str, member_name: &str, key: LuaRegistryKey) -> bool {
        let class_members = self.entries.entry(class_name.to_string()).or_default();
        if class_members.contains_key(member_name) {
            return false;
        }
        class_members.insert(member_name.to_string(), key);
        // A new member can only shorten chains that previously resolved to a
        // superclass (or to nothing), so every cached answer is suspect.
        self.resolved.clear();
        true
    }

    /// Finds the registry key for a member, nearest class in the chain first.
    fn find(&mut self, class_name: &str, member_name: &str) -> Option<&LuaRegistryKey> {
        if let Some(owner) = self
            .resolved
            .get(class_name)
            .and_then(|members| members.get(member_name))
        {
            return self.entries.get(owner.as_str())?.get(member_name);
        }
        // The exact class is the common case for registered members; check
        // it before materializing the whole superclass chain.
        let owner = if self
            .entries
            .get(class_name)
            .is_some_and(|members| members.contains_key(member_name))
        {
            Some(class_name.to_string())
        } else {
            class_name_chain(class_name).into_iter().find(|candidate| {
                self.entries
                    .get(candidate.as_str())
                    .is_some_and(|members| members.contains_key(member_name))
            })
        };
        // Only hits are cached: a miss for a class that is not registered yet
        // could resolve differently once it is.
        if let Some(owner) = &owner {
            self.resolved
                .entry(class_name.to_string())
                .or_default()
                .insert(member_name.to_string(), owner.clone());
        }
        let owner = owner?;
        self.entries.get(owner.as_str())?.get(member_name)
    }
}

#[derive(Debug, Clone, Error)]
pub enum InstanceRegistryError {
    #[error("class name '{0}' is not valid")]
    InvalidClassName(String),
    #[error("class '{class_name}' already registered method '{method_name}'")]
    MethodAlreadyExists {
        class_name: String,
        method_name: String,
    },
    #[error("class '{class_name}' already registered property '{property_name}'")]
    PropertyAlreadyExists {
        class_name: String,
        property_name: String,
    },
}

#[derive(Debug, Clone)]
pub struct InstanceRegistry {
    getters: Arc<Mutex<MemberMap>>,
    setters: Arc<Mutex<MemberMap>>,
    methods: Arc<Mutex<MemberMap>>,
}

impl InstanceRegistry {
    // NOTE: We lazily create the instance registry instead
    // of always creating it together with the roblox builtin
    // since it is less commonly used and it simplifies some app
    // data borrowing relationship problems we'd otherwise have
    //
    // A Lua state is not usable from two threads at once, so the
    // check-then-set below can not race with another insert; the maps
    // themselves are still Mutex-guarded because a registry value can be
    // shared with another state through `Clone`.
    fn get_or_create(lua: &Lua) -> AppDataRef<'_, Self> {
        if lua.app_data_ref::<Self>().is_none() {
            lua.set_app_data(Self {
                getters: Arc::new(Mutex::new(MemberMap::default())),
                setters: Arc::new(Mutex::new(MemberMap::default())),
                methods: Arc::new(Mutex::new(MemberMap::default())),
            });
        }
        lua.app_data_ref::<Self>()
            .expect("Missing InstanceRegistry in app data")
    }

    /**
        Inserts a method into the instance registry.

        # Errors

        - If the class name is not a known class.
        - If the method already exists in the registry.
    */
    pub fn insert_method(
        lua: &Lua,
        class_name: &str,
        method_name: &str,
        method: LuaFunction,
    ) -> Result<(), InstanceRegistryError> {
        let registry = Self::get_or_create(lua);
        let mut methods = MemberMap::lock(&registry.methods);

        if !class_exists(class_name) {
            return Err(InstanceRegistryError::InvalidClassName(
                class_name.to_string(),
            ));
        }
        // Create the registry value only after the duplicate check so a
        // rejected insert does not leak a key.
        if methods
            .entries
            .get(class_name)
            .is_some_and(|members| members.contains_key(method_name))
        {
            return Err(InstanceRegistryError::MethodAlreadyExists {
                class_name: class_name.to_string(),
                method_name: method_name.to_string(),
            });
        }
        let key = lua
            .create_registry_value(method)
            .expect("Failed to store method in lua registry");
        methods.insert(class_name, method_name, key);

        Ok(())
    }

    /**
        Inserts a property getter into the instance registry.

        # Errors

        - If the class name is not a known class.
        - If the property already exists in the registry.
    */
    pub fn insert_property_getter(
        lua: &Lua,
        class_name: &str,
        property_name: &str,
        property_getter: LuaFunction,
    ) -> Result<(), InstanceRegistryError> {
        let registry = Self::get_or_create(lua);
        let mut getters = MemberMap::lock(&registry.getters);

        if !class_exists(class_name) {
            return Err(InstanceRegistryError::InvalidClassName(
                class_name.to_string(),
            ));
        }
        if getters
            .entries
            .get(class_name)
            .is_some_and(|members| members.contains_key(property_name))
        {
            return Err(InstanceRegistryError::PropertyAlreadyExists {
                class_name: class_name.to_string(),
                property_name: property_name.to_string(),
            });
        }
        let key = lua
            .create_registry_value(property_getter)
            .expect("Failed to store getter in lua registry");
        getters.insert(class_name, property_name, key);

        Ok(())
    }

    /**
        Inserts a property setter into the instance registry.

        # Errors

        - If the class name is not a known class.
        - If the property already exists in the registry.
    */
    pub fn insert_property_setter(
        lua: &Lua,
        class_name: &str,
        property_name: &str,
        property_setter: LuaFunction,
    ) -> Result<(), InstanceRegistryError> {
        let registry = Self::get_or_create(lua);
        let mut setters = MemberMap::lock(&registry.setters);

        if !class_exists(class_name) {
            return Err(InstanceRegistryError::InvalidClassName(
                class_name.to_string(),
            ));
        }
        if setters
            .entries
            .get(class_name)
            .is_some_and(|members| members.contains_key(property_name))
        {
            return Err(InstanceRegistryError::PropertyAlreadyExists {
                class_name: class_name.to_string(),
                property_name: property_name.to_string(),
            });
        }
        let key = lua
            .create_registry_value(property_setter)
            .expect("Failed to store setter in lua registry");
        setters.insert(class_name, property_name, key);

        Ok(())
    }

    /**
        Finds a method in the instance registry.

        Returns `None` if the method is not found.
    */
    #[must_use]
    pub fn find_method(lua: &Lua, instance: &Instance, method_name: &str) -> Option<LuaFunction> {
        let registry = Self::get_or_create(lua);
        let mut methods = MemberMap::lock(&registry.methods);
        let key = methods.find(instance.class_name.as_str(), method_name)?;
        // A key registered from a LuaFunction stays a LuaFunction; treat an
        // unexpected registry error as "not found" instead of panicking.
        lua.registry_value::<LuaFunction>(key).ok()
    }

    /**
        Finds a property getter in the instance registry.

        Returns `None` if the property getter is not found.
    */
    #[must_use]
    pub fn find_property_getter(
        lua: &Lua,
        instance: &Instance,
        property_name: &str,
    ) -> Option<LuaFunction> {
        let registry = Self::get_or_create(lua);
        let mut getters = MemberMap::lock(&registry.getters);
        let key = getters.find(instance.class_name.as_str(), property_name)?;
        lua.registry_value::<LuaFunction>(key).ok()
    }

    /**
        Finds a property setter in the instance registry.

        Returns `None` if the property setter is not found.
    */
    #[must_use]
    pub fn find_property_setter(
        lua: &Lua,
        instance: &Instance,
        property_name: &str,
    ) -> Option<LuaFunction> {
        let registry = Self::get_or_create(lua);
        let mut setters = MemberMap::lock(&registry.setters);
        let key = setters.find(instance.class_name.as_str(), property_name)?;
        lua.registry_value::<LuaFunction>(key).ok()
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::*;

    #[test]
    fn poisoned_member_map_still_locks() {
        let map = Mutex::new(MemberMap::default());
        let poisoned = catch_unwind(AssertUnwindSafe(|| {
            let _guard = map.lock().unwrap();
            panic!("poison the registry");
        }));
        assert!(poisoned.is_err());
        assert!(map.is_poisoned());

        // A poisoned lock must still be usable: the map is structurally
        // sound because every operation is atomic under it.
        let mut guard = MemberMap::lock(&map);
        assert!(guard.find("Part", "NotAMember").is_none());
        assert!(guard.entries.is_empty());
    }
}
