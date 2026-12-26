#![allow(dead_code)]

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock, RwLock},
};

use rbx_dom_weak::types::{Variant as DomValue, VariantType as DomType};
use rbx_reflection::{ClassTag, DataType, PropertyKind, PropertyMigration, PropertySerialization};
use thiserror::Error;

/**
    A class defined at runtime that the reflection database does not know about.

    These are registered through [`register_custom_class`] and let consumers
    implement classes and services (such as `FileSystemService`) that only exist
    in specific Roblox builds, in the same vein as `implementMethod` /
    `implementProperty`.
*/
#[derive(Debug, Clone)]
struct CustomClass {
    superclass: String,
    is_service: bool,
}

fn custom_classes() -> &'static RwLock<HashMap<String, CustomClass>> {
    static CUSTOM_CLASSES: LazyLock<RwLock<HashMap<String, CustomClass>>> =
        LazyLock::new(|| RwLock::new(HashMap::new()));
    &CUSTOM_CLASSES
}

/**
    Error that may occur when registering a custom class through
    [`register_custom_class`].
*/
#[derive(Debug, Clone, Error)]
pub enum CustomClassError {
    #[error("class '{0}' already exists and cannot be redefined")]
    AlreadyExists(String),
    #[error("superclass '{0}' is not a valid class name")]
    InvalidSuperclass(String),
}

/**
    Registers a custom class that the reflection database does not know about.

    The `superclass` must be a valid class name - either a built-in class known
    to the reflection database, or another custom class registered beforehand.

    # Errors

    - If a class with the given name already exists (built-in or custom).
    - If the given superclass is not a valid class name.

    # Panics

    - If the custom class registry lock has been poisoned.
*/
pub fn register_custom_class(
    class_name: &str,
    superclass: &str,
    is_service: bool,
) -> Result<(), CustomClassError> {
    if class_exists(class_name) {
        return Err(CustomClassError::AlreadyExists(class_name.to_string()));
    }
    if !class_exists(superclass) {
        return Err(CustomClassError::InvalidSuperclass(superclass.to_string()));
    }

    custom_classes().write().unwrap().insert(
        class_name.to_string(),
        CustomClass {
            superclass: superclass.to_string(),
            is_service,
        },
    );
    // A newly registered class can complete chains and property lookups
    // that were cached as unknown before it existed, so every derived cache
    // is dropped.
    ancestry_cache().write().unwrap().clear();
    property_info_cache().write().unwrap().clear();
    service_cache().write().unwrap().clear();

    Ok(())
}

/**
    Resolves the immediate superclass of a class, consulting both the built-in
    reflection database and the custom class registry.

    Returns `None` if the class is unknown or is a root class (such as
    `Instance`) with no superclass.
*/
fn superclass_of(class_name: &str) -> Option<String> {
    let db = rbx_reflection_database::get().unwrap();
    if let Some(class) = db.classes.get(class_name) {
        return class.superclass.as_ref().map(ToString::to_string);
    }
    custom_classes()
        .read()
        .unwrap()
        .get(class_name)
        .map(|c| c.superclass.clone())
}

#[derive(Debug, Clone, Default)]
pub(crate) struct PropertyInfo {
    pub enum_name: Option<Cow<'static, str>>,
    pub enum_default: Option<u32>,
    pub value_type: Option<DomType>,
    pub value_default: Option<&'static DomValue>,
    pub migration: Option<&'static PropertyMigration<'static>>,
}

/// Every property name the reflection database declares as an alias of
/// another property, across all classes. Built once from the static database.
fn alias_names() -> &'static HashSet<&'static str> {
    static ALIAS_NAMES: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
        let db = rbx_reflection_database::get().unwrap();
        let mut names = HashSet::new();
        for class in db.classes.values() {
            for (name, prop) in &class.properties {
                if matches!(prop.kind, PropertyKind::Alias { .. }) {
                    names.insert(*name);
                }
            }
        }
        names
    });
    &ALIAS_NAMES
}

/**
    Follows `PropertyKind::Alias` links - deprecated lowercase names such as
    `size` for `Size` or `maxHealth` for `MaxHealth` - to the canonical
    property the engine stores. Returns `None` when the name is not an alias.

    The chain is bounded: the database has single-hop aliases, and a malformed
    cyclic one must not recurse forever.
*/
#[must_use]
pub(crate) fn resolve_property_alias(
    instance_class: &str,
    property_name: &str,
) -> Option<&'static str> {
    // Property access calls this first, and almost every name is canonical.
    // One set lookup rejects those before the class-chain walk and the
    // per-call allocation below.
    if !alias_names().contains(property_name) {
        return None;
    }
    let db = rbx_reflection_database::get().unwrap();
    let mut current = property_name;
    let mut resolved: Option<&'static str> = None;
    let mut seen = HashSet::from([property_name]);
    for _ in 0..8 {
        let alias = walk_class_chain(instance_class, |class_name| {
            let prop = db.classes.get(class_name)?.properties.get(current)?;
            match &prop.kind {
                PropertyKind::Alias { alias_for } => Some(*alias_for),
                _ => None,
            }
        });
        let Some(alias) = alias else { break };
        // A cycle would make the caller's forwarding recurse forever:
        // treat the chain as unresolved instead.
        if !seen.insert(alias) {
            return None;
        }
        resolved = Some(alias);
        current = alias;
    }
    resolved
}

/**
    Finds the info of a property of the given class.

    This will also check superclasses if the property
    was not directly found for the given class.

    Returns `None` if the class or property does not exist.
*/
pub(crate) fn find_property_info(
    instance_class: impl AsRef<str>,
    property_name: impl AsRef<str>,
) -> Option<PropertyInfo> {
    let instance_class = instance_class.as_ref();
    let property_name = property_name.as_ref();

    // Attributes and tags are *technically* properties but we don't
    // want to treat them as such when looking up property info, any
    // reading or modification of these should always be explicit
    if matches!(property_name, "Attributes" | "Tags") {
        return None;
    }

    // Resolved info never changes (a custom class can not be re-registered),
    // so repeat lookups - the common case for property access in a tight
    // loop - are one hash lookup instead of a hierarchy walk.
    if let Some(cached) = property_info_cache()
        .read()
        .unwrap()
        .get(instance_class)
        .and_then(|properties| properties.get(property_name))
    {
        return cached.clone();
    }

    let computed = compute_property_info(instance_class, property_name);
    property_info_cache()
        .write()
        .unwrap()
        .entry(instance_class.to_string())
        .or_default()
        .insert(property_name.to_string(), computed.clone());
    computed
}

type PropertyInfoCache = RwLock<HashMap<String, HashMap<String, Option<PropertyInfo>>>>;

fn property_info_cache() -> &'static PropertyInfoCache {
    static CACHE: LazyLock<PropertyInfoCache> = LazyLock::new(|| RwLock::new(HashMap::new()));
    &CACHE
}

/// Walks `instance_class` and its superclasses, returning the first result
/// `probe` produces. Built-in links are followed without allocating; only a
/// custom class (absent from the reflection database) falls back to the
/// owned chain.
fn walk_class_chain<T>(instance_class: &str, mut probe: impl FnMut(&str) -> Option<T>) -> Option<T> {
    let db = rbx_reflection_database::get().unwrap();
    let mut current = instance_class;
    loop {
        if let Some(found) = probe(current) {
            return Some(found);
        }
        match db.classes.get(current) {
            Some(class) => current = class.superclass.as_deref()?,
            None => {
                // Custom class: the rest of the chain is owned, which is
                // fine because this path is rare.
                let mut chain = class_name_chain(current).into_iter();
                chain.next(); // `current` itself was already probed
                return chain.find_map(|class_name| probe(&class_name));
            }
        }
    }
}

fn compute_property_info(instance_class: &str, property_name: &str) -> Option<PropertyInfo> {
    let db = rbx_reflection_database::get().unwrap();

    // Walk the (custom-aware) class hierarchy looking for the property
    // definition. Custom classes carry no reflection properties, so links in
    // the chain that are not present in the reflection database are skipped,
    // while still allowing inherited properties from a built-in superclass.
    let mut class_info = walk_class_chain(instance_class, |class_name| {
        let prop_definition = db.classes.get(class_name)?.properties.get(property_name)?;
        /*
            We found a property, create a property info containing name/type

            Note that we might have found the property in the
            base class but the default value can be part of
            some separate class, it will be checked below
        */
        let mut info = match &prop_definition.data_type {
            DataType::Enum(enum_name) => PropertyInfo {
                enum_name: Some(Cow::Borrowed(enum_name)),
                ..Default::default()
            },
            DataType::Value(value_type) => PropertyInfo {
                value_type: Some(*value_type),
                ..Default::default()
            },
            _ => PropertyInfo::default(),
        };
        if let PropertyKind::Canonical {
            serialization: PropertySerialization::Migrate(migration),
        } = &prop_definition.kind
        {
            info.migration = Some(migration);
        }
        Some(info)
    });

    if let Some(class_info) = class_info.as_mut() {
        let default = walk_class_chain(instance_class, |class_name| {
            db.classes
                .get(class_name)?
                .default_properties
                .get(property_name)
        });
        if let Some(default) = default {
            // We found a default value, map it to a more useful value for us
            if class_info.enum_name.is_some() {
                class_info.enum_default = match default {
                    DomValue::Enum(enum_default) => Some(enum_default.to_u32()),
                    _ => None,
                };
            } else if class_info.value_type.is_some() {
                class_info.value_default = Some(default);
            }
        }
    }

    class_info
}

/**
    Checks if an instance class exists in the reflection database, or has been
    registered as a custom class through [`register_custom_class`].
*/
pub fn class_exists(class_name: impl AsRef<str>) -> bool {
    let class_name = class_name.as_ref();
    let db = rbx_reflection_database::get().unwrap();
    db.classes.contains_key(class_name) || custom_classes().read().unwrap().contains_key(class_name)
}

/**
    Checks whether a class may be constructed through `Instance.new`.

    The engine refuses every class tagged `NotCreatable` - services and
    singletons included: they are only reachable through `GetService`.
    Classes registered through [`register_custom_class`] are creatable.
*/
#[must_use]
pub fn class_is_creatable(class_name: impl AsRef<str>) -> bool {
    let class_name = class_name.as_ref();
    let db = rbx_reflection_database::get().unwrap();
    match db.classes.get(class_name) {
        Some(descriptor) => !descriptor
            .tags
            .contains(&rbx_reflection::ClassTag::NotCreatable),
        None => true,
    }
}

/**
    Gets the class name chain for a given class name.

    The chain starts with the given class name and ends with the root class,
    consulting both the reflection database and any registered custom classes.

    If the class name is not known at all the chain will contain just the given
    class name.
*/
#[must_use]
pub fn class_name_chain(class_name: &str) -> Vec<String> {
    let mut list = vec![class_name.to_string()];
    let mut current = class_name.to_string();
    while let Some(sup) = superclass_of(&current) {
        list.push(sup.clone());
        current = sup;
    }
    list
}

/**
    Resolved ancestry of a class: the class itself plus all of its
    superclasses, up to the root.

    Cached in [`ancestry_cache`] because `class_is_a` sits on hot paths
    (`Instance.new`, `IsA`, property access, query selectors); walking the
    hierarchy with a hash map lookup per level on every call was the cost this
    removes.
*/
type Ancestry = Arc<HashSet<String>>;

fn ancestry_cache() -> &'static RwLock<HashMap<String, Option<Ancestry>>> {
    static CACHE: LazyLock<RwLock<HashMap<String, Option<Ancestry>>>> =
        LazyLock::new(|| RwLock::new(HashMap::new()));
    &CACHE
}

/// Answers `class_is_a(class_name, target)` from the cache, when the ancestry
/// of `class_name` has been resolved before.
fn cached_is_a(class_name: &str, target: &str) -> Option<Option<bool>> {
    let cache = ancestry_cache().read().unwrap();
    cache.get(class_name).map(|cached| match cached {
        Some(ancestry) => Some(ancestry.contains(target)),
        // Unknown class: `Instance` is the universal base, everything else
        // would be a guess and gets the honest `None` instead.
        None if target == "Instance" => Some(true),
        None => None,
    })
}

fn compute_ancestry(class_name: &str) -> Option<Ancestry> {
    let mut ancestry = HashSet::new();
    let mut current = Some(class_name.to_string());
    while let Some(name) = current {
        // A repeated class means a malformed (cyclic) custom hierarchy.
        if !ancestry.insert(name.clone()) {
            return None;
        }
        current = superclass_of(&name);
        // Unknown classes have no superclass to walk, so the chain is
        // incomplete and no ancestry claim can be made for it.
        if current.is_none() && !class_exists(&name) {
            return None;
        }
    }
    Some(Arc::new(ancestry))
}

/**
    Checks if an instance class matches a given class or superclass, similar to
    [Instance::IsA](https://create.roblox.com/docs/reference/engine/classes/Instance#IsA)
    from the Roblox standard library.

    Note that this function may return `None` if it encounters a class or superclass
    that does not exist in the currently known class reflection database.
*/
pub fn class_is_a(instance_class: impl AsRef<str>, class_name: impl AsRef<str>) -> Option<bool> {
    let instance_class = instance_class.as_ref();
    let class_name = class_name.as_ref();

    if instance_class == class_name {
        return Some(true);
    }

    // One read lock on a hit: the cached ancestry is tested in place instead
    // of being cloned out of the map first.
    if let Some(result) = cached_is_a(instance_class, class_name) {
        return result;
    }

    let computed = compute_ancestry(instance_class);
    let result = match &computed {
        Some(ancestry) => Some(ancestry.contains(class_name)),
        None if class_name == "Instance" => Some(true),
        None => None,
    };
    // Unknown classes are cached as `None` too: registering the class clears
    // the cache, and until then every lookup would recompute the same miss.
    ancestry_cache()
        .write()
        .unwrap()
        .insert(instance_class.to_string(), computed);
    result
}

/**
    Checks if an instance class is a service.

    This is separate from [`class_is_a`] since services do not share a
    common base class, and are instead determined through reflection tags.

    Note that this function may return `None` if it encounters a class or superclass
    that does not exist in the currently known class reflection database.
*/
pub fn class_is_a_service(instance_class: impl AsRef<str>) -> Option<bool> {
    let instance_class = instance_class.as_ref();
    if let Some(cached) = service_cache().read().unwrap().get(instance_class) {
        return *cached;
    }
    let computed = compute_is_a_service(instance_class);
    service_cache()
        .write()
        .unwrap()
        .insert(instance_class.to_string(), computed);
    computed
}

fn service_cache() -> &'static RwLock<HashMap<String, Option<bool>>> {
    static CACHE: LazyLock<RwLock<HashMap<String, Option<bool>>>> =
        LazyLock::new(|| RwLock::new(HashMap::new()));
    &CACHE
}

fn compute_is_a_service(instance_class: &str) -> Option<bool> {
    let mut current = instance_class.to_string();

    let db = rbx_reflection_database::get().unwrap();

    loop {
        // A custom class may be flagged as a service directly, otherwise we
        // keep walking up its superclass chain like any built-in class
        if let Some(custom) = custom_classes().read().unwrap().get(&current).cloned() {
            if custom.is_service {
                return Some(true);
            }
            current = custom.superclass;
            continue;
        }

        let class_descriptor = db.classes.get(current.as_str())?;
        if class_descriptor.tags.contains(&ClassTag::Service) {
            return Some(true);
        } else if let Some(sup) = &class_descriptor.superclass {
            current = sup.to_string();
        } else {
            break;
        }
    }

    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_a_class_valid() {
        assert_eq!(class_is_a("Part", "Part"), Some(true));
        assert_eq!(class_is_a("Part", "BasePart"), Some(true));
        assert_eq!(class_is_a("Part", "PVInstance"), Some(true));
        assert_eq!(class_is_a("Part", "Instance"), Some(true));

        assert_eq!(class_is_a("Workspace", "Workspace"), Some(true));
        assert_eq!(class_is_a("Workspace", "Model"), Some(true));
        assert_eq!(class_is_a("Workspace", "Instance"), Some(true));
    }

    #[test]
    fn is_a_class_invalid() {
        assert_eq!(class_is_a("Part", "part"), Some(false));
        assert_eq!(class_is_a("Part", "Base-Part"), Some(false));
        assert_eq!(class_is_a("Part", "Model"), Some(false));
        assert_eq!(class_is_a("Part", "Paart"), Some(false));

        assert_eq!(class_is_a("Workspace", "Service"), Some(false));
        assert_eq!(class_is_a("Workspace", "."), Some(false));
        assert_eq!(class_is_a("Workspace", ""), Some(false));
    }

    #[test]
    fn is_a_class_object_root() {
        // `Object` is the root above `Instance`, not a subclass of it.
        assert_eq!(class_is_a("Part", "Object"), Some(true));
        assert_eq!(class_is_a("Instance", "Object"), Some(true));
        assert_eq!(class_is_a("Object", "Object"), Some(true));
        assert_eq!(class_is_a("Object", "Instance"), Some(false));
        assert_eq!(class_is_a("Object", "Part"), Some(false));
        // Unknown classes stay unknown below the universal base.
        assert_eq!(class_is_a("NotAClass", "Instance"), Some(true));
        assert_eq!(class_is_a("NotAClass", "Object"), None);
    }

    #[test]
    fn is_a_class_special_hierarchies() {
        // Pseudo-classes that are not leaves of the tree.
        assert_eq!(class_is_a("Script", "LuaSourceContainer"), Some(true));
        assert_eq!(class_is_a("ModuleScript", "LuaSourceContainer"), Some(true));
        assert_eq!(class_is_a("ModuleScript", "BaseScript"), Some(false));
        assert_eq!(class_is_a("Workspace", "WorldRoot"), Some(true));
        assert_eq!(class_is_a("Workspace", "Model"), Some(true));
        assert_eq!(class_is_a("DataModel", "ServiceProvider"), Some(true));
        assert_eq!(class_is_a("MeshPart", "BasePart"), Some(true));
        assert_eq!(class_is_a("MeshPart", "Part"), Some(false));
    }

    #[test]
    fn is_a_service_valid() {
        assert_eq!(class_is_a_service("Workspace"), Some(true));
        assert_eq!(class_is_a_service("PhysicsService"), Some(true));
        assert_eq!(class_is_a_service("ReplicatedFirst"), Some(true));
        assert_eq!(class_is_a_service("CSGDictionaryService"), Some(true));
    }

    #[test]
    fn is_a_service_invalid() {
        assert_eq!(class_is_a_service("Camera"), Some(false));
        assert_eq!(class_is_a_service("Terrain"), Some(false));
        assert_eq!(class_is_a_service("Work-space"), None);
        assert_eq!(class_is_a_service("CSG Dictionary Service"), None);
    }

    // NOTE: The custom class registry is process-global, so each test below
    // uses unique class names to stay independent of the others.

    #[test]
    fn custom_class_register_and_exists() {
        assert!(!class_exists("CustomReg"));
        register_custom_class("CustomReg", "Instance", false).unwrap();

        assert!(class_exists("CustomReg"));
        assert_eq!(class_is_a("CustomReg", "CustomReg"), Some(true));
        assert_eq!(class_is_a("CustomReg", "Instance"), Some(true));
        assert_eq!(class_is_a("CustomReg", "Part"), Some(false));
        assert_eq!(class_is_a_service("CustomReg"), Some(false));

        // Inherited (Instance) properties should still resolve, while
        // unknown ones should not
        assert!(find_property_info("CustomReg", "Archivable").is_some());
        assert!(find_property_info("CustomReg", "DefinitelyNotAProperty").is_none());
    }

    #[test]
    fn custom_service_is_service() {
        register_custom_class("CustomSvc", "Instance", true).unwrap();

        assert!(class_exists("CustomSvc"));
        assert_eq!(class_is_a_service("CustomSvc"), Some(true));
        assert_eq!(class_is_a("CustomSvc", "Instance"), Some(true));
    }

    #[test]
    fn custom_class_register_errors() {
        // A built-in class can not be redefined
        assert!(matches!(
            register_custom_class("Part", "Instance", false),
            Err(CustomClassError::AlreadyExists(_))
        ));

        // A custom class can not be registered twice
        register_custom_class("CustomDup", "Instance", false).unwrap();
        assert!(matches!(
            register_custom_class("CustomDup", "Instance", false),
            Err(CustomClassError::AlreadyExists(_))
        ));

        // The superclass must be a valid class name
        assert!(matches!(
            register_custom_class("CustomBadSuper", "NotARealClass", false),
            Err(CustomClassError::InvalidSuperclass(_))
        ));
    }

    #[test]
    fn custom_class_inheritance() {
        register_custom_class("CustomBase", "Instance", false).unwrap();
        register_custom_class("CustomDerived", "CustomBase", false).unwrap();

        assert_eq!(class_is_a("CustomDerived", "CustomBase"), Some(true));
        assert_eq!(class_is_a("CustomDerived", "Instance"), Some(true));
        assert_eq!(class_is_a("CustomDerived", "Part"), Some(false));

        // The chain should begin with the custom classes and then continue up
        // the built-in hierarchy (which roots above `Instance`)
        let chain = class_name_chain("CustomDerived");
        assert_eq!(&chain[..3], &["CustomDerived", "CustomBase", "Instance"]);
    }

    #[test]
    fn class_name_chain_unknown_is_singleton() {
        // Unknown classes must not panic - they yield a single-element chain
        assert_eq!(
            class_name_chain("TotallyUnknownClass"),
            vec!["TotallyUnknownClass"]
        );
    }
}
