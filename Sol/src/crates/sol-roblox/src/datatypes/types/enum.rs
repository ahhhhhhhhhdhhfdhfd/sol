use core::fmt;
use std::{collections::HashMap, sync::OnceLock};

use mlua::prelude::*;
use rbx_reflection::EnumDescriptor;

use super::{super::*, enum_item_to_lua, enum_value_to_lua, opt_enum_item_to_lua, EnumItem};

/*
    Enum overlay data, sourced from a real-client ApiDump
    (container\core\io\apidump.json, 664 families) diffed against the
    bundled rbx_reflection_database (DB 0.741.19):

    - OVERLAY_FAMILIES: families present in ApiDump but missing from the DB.
    - OVERLAY_EXTRA_ITEMS: members present in ApiDump but missing from a DB family.
    - LEGACY_ALIASES: ApiDump `LegacyNames` per item. Name access and FromName
      resolve an alias to the canonical item (canonical Name is returned),
      matching e.g. Enum.KeyCode.Unknown.Name == "None".
    - DB_NAME_RENAMES: DB items stored under a legacy name; canonicalized here
      (Enum.DomainType.EXPERIENCE in the DB is Enum.DomainType.Experience).

    The reference exports are enums.json and ApiDump.json, and the exposed
    family/item set is their union: families only in enums.json (FileMode,
    FileSystemWalkMode, ...) are overlaid like ApiDump ones, and families only
    in the bundled DB (newer than both exports) are excluded below.
*/
pub(crate) const OVERLAY_FAMILIES: &[(&str, &[(&str, u32)])] = &[
    (
        "AudioSortType",
        &[
            ("Relevance", 1),
            ("MostUsed", 2),
            ("Trending", 3),
            ("RecentlyCreated", 4),
            ("ShortestToLongest", 5),
            ("LongestToShortest", 6),
        ],
    ),
    ("AvatarEffectType", &[("None", 0), ("Spawn", 1)]),
    (
        "AvatarSettingsTouchAndQueryDetectionMode",
        &[("UseParts", 0), ("UseCollider", 1), ("UseHitbox", 2)],
    ),
    (
        "CameraRotateCursorLock",
        &[("Never", 0), ("FpsOnly", 1), ("BothModes", 2)],
    ),
    ("CatalogTimedOptionFilter", &[("All", 1), ("TimedOptionOnly", 2)]),
    (
        "ExperienceRatingResult",
        &[
            ("Completed", 1),
            ("Dismissed", 2),
            ("NotAllowed", 3),
            ("Failed", 4),
        ],
    ),
    ("FeatureChannelEncoding", &[("Float32", 0), ("Float16", 1)]),
    (
        "FeatureMatchingSource",
        &[("Input", 0), ("Continuity", 1), ("Ignore", 2)],
    ),
    (
        "FeatureNormalization",
        &[("None", 0), ("StandardScore", 1), ("UnitL2", 2)],
    ),
    (
        "FeatureSelectionMode",
        &[("Nearest", 0), ("WeightedRandom", 1)],
    ),
    ("FileMode", &[("Binary", 0), ("Text", 1)]),
    ("FileSystemWalkMode", &[("NonRecursive", 0), ("Recursive", 1)]),
    (
        "FollowTwistBoneAxisMode",
        &[("Local", 0), ("Follower", 1), ("StartToEndBone", 2)],
    ),
    (
        "GameDownloadPhase",
        &[
            ("FetchingManifest", 0),
            ("CheckingGuards", 1),
            ("Downloading", 2),
        ],
    ),
    (
        "GameDownloadResult",
        &[
            ("Success", 0),
            ("ManifestUnavailable", 1),
            ("NotEnoughSpace", 2),
            ("NotOnWiFi", 3),
            ("NetworkMetered", 4),
            ("LowPowerMode", 5),
            ("Moderated", 6),
            ("NetworkError", 7),
            ("Cancelled", 8),
        ],
    ),
    (
        "GameDownloadStartResult",
        &[
            ("Started", 0),
            ("AlreadyDownloading", 1),
            ("GameDownloadInProgress", 2),
            ("NotOnWiFi", 3),
            ("NetworkMetered", 4),
            ("LowPowerMode", 5),
        ],
    ),
    (
        "GuiNavigationDirection",
        &[
            ("None", 0),
            ("Up", 1),
            ("Down", 2),
            ("Left", 3),
            ("Right", 4),
            ("Forward", 5),
            ("Backward", 6),
        ],
    ),
    ("HandRigDescriptionSide", &[("None", 0), ("Left", 1), ("Right", 2)]),
    ("Language", &[("Default", 0)]),
    ("LightAttenuationMode", &[("Legacy", 0), ("Realistic", 1)]),
    (
        "MetadataFieldType",
        &[
            ("UInt8", 0),
            ("UInt16", 1),
            ("UInt32", 2),
            ("Float32", 3),
            ("Int32", 4),
            ("Int64", 5),
            ("UInt64", 6),
            ("Float64", 7),
            ("Buffer", 8),
            ("Vector3", 9),
            ("CFrame", 10),
            ("ContentId", 11),
            ("TagMask32", 12),
            ("Vector2", 13),
        ],
    ),
    (
        "MoverConstraintRootBehaviorMode",
        &[("Default", 0), ("Disabled", 1), ("Enabled", 2)],
    ),
    (
        "OrthographicMode",
        &[
            ("Vertical", 0),
            ("Horizontal", 1),
            ("Diagonal", 2),
            ("MaxAxis", 3),
        ],
    ),
    (
        "ParticleEmitter2DEmissionMode",
        &[("Point", 0), ("BoundingBox", 1)],
    ),
    ("PlayerDeviceTrustDecision", &[("Accept", 0), ("Reject", 1)]),
    (
        "PlayerDeviceTrustLevel",
        &[
            ("Pending", 0),
            ("Unknown", 1),
            ("None", 2),
            ("Standard", 3),
            ("Full", 4),
        ],
    ),
    ("ProjectionType", &[("Perspective", 0), ("Orthographic", 1)]),
    (
        "ReplicationMode",
        &[("Automatic", 0), ("Low", 1), ("Medium", 2), ("High", 3)],
    ),
    (
        "RobuxTransferEligibility",
        &[
            ("Unknown", 0),
            ("Eligible", 1),
            ("SenderNotEligible", 2),
            ("ReceiverNotEligible", 3),
        ],
    ),
    (
        "SerializationFormat",
        &[("Binary", 0), ("Json", 1), ("Luau", 2)],
    ),
    (
        "SolidPrimitiveType",
        &[("Capsule", 5), ("Cone", 6), ("RoundedBox", 7)],
    ),
    ("TagReplicability", &[]),
    (
        "TestCaseStatus",
        &[("Pass", 0), ("Fail", 1), ("TimedOut", 2), ("Skipped", 3)],
    ),
    (
        "TestRunStatus",
        &[("Pass", 0), ("Fail", 1), ("NoTests", 2), ("Skipped", 3)],
    ),
    (
        "UIBlurStrength",
        &[("Light", 0), ("Medium", 1), ("Heavy", 2)],
    ),
    ("VRPresentationMode", &[("Stereo", 0), ("Flat", 1)]),
];

/// Families in the bundled database that neither reference export contains
/// (enums.json and ApiDump.json): they are newer than the reference client,
/// so they are not exposed through the Enum API.
const EXCLUDED_FAMILIES: &[&str] = &[
    "AnimatedImagePlaybackState",
    "ProjectServiceOperationResult",
];

/// Whether a database family is newer than both reference exports.
pub(crate) fn family_is_excluded(name: &str) -> bool {
    EXCLUDED_FAMILIES.contains(&name)
}

pub(crate) const OVERLAY_EXTRA_ITEMS: &[(&str, &[(&str, u32)])] = &[
    ("AnimationNodeType", &[("CompositeNode", 15)]),
    ("AnimationValueNodeType", &[("FeatureMatching", 2)]),
    (
        "AppShellActionType",
        &[("TapCampaignPageTab", 12), ("CampaignPageLoaded", 13)],
    ),
    (
        "AssetType",
        &[
            ("VoxelFragment", 91),
            ("AnimatedImage", 95),
            ("ComputeFunction", 96),
            ("SpawnEffect", 97),
        ],
    ),
    ("AvatarAssetType", &[("SpawnEffect", 97)]),
    ("DomainType", &[("Group", 2)]),
    ("EasingStyle", &[("Bezier", 11), ("Spring", 12)]),
    ("EngineFolder", &[("ClientSettings", 3)]),
    ("FriendsCallingEndReason", &[("NoReason", 7)]),
    (
        "ImageCombineType",
        &[
            ("Darken", 8),
            ("Lighten", 9),
            ("Screen", 10),
            ("Overlay", 11),
            ("SoftLight", 12),
            ("HardLight", 13),
            ("Difference", 14),
        ],
    ),
    ("PartType", &[("Capsule", 5)]),
    ("PioneerSource", &[("RobloxPioneerTest", 3)]),
];

pub(crate) const LEGACY_ALIASES: &[(&str, &str, &str)] = &[
    ("AccessoryType", "TeeShirt", "TShirt"),
    ("AssetType", "TeeShirt", "TShirt"),
    ("AssetType", "TeeShirtAccessory", "TShirtAccessory"),
    ("AvatarAssetType", "TeeShirtAccessory", "TShirtAccessory"),
    ("Axis", "Back", "Z"),
    ("Axis", "Bottom", "Y"),
    ("Axis", "Front", "Z"),
    ("Axis", "Left", "X"),
    ("Axis", "Right", "X"),
    ("Axis", "Top", "Y"),
    ("BinType", "Laser", "Script"),
    ("BinType", "Rocket", "Script"),
    ("BinType", "Slingshot", "Script"),
    ("CatalogSortType", "RecentlyUpdated", "RecentlyCreated"),
    ("CollisionFidelity", "Scalable", "Tunable"),
    (
        "ConnectionError",
        "DisconnectNoResponse",
        "DisconnectRaknetErrors",
    ),
    ("ContextActionPriority", "Default", "Medium"),
    ("ControlMode", "Mouse Lock Switch", "MouseLockSwitch"),
    ("DeveloperMemoryTag", "PhysicsParts", "BaseParts"),
    ("DomainType", "EXPERIENCE", "Experience"),
    ("DomainType", "OAUTH", "OAuth"),
    ("ExplosionType", "CratersAndDebris", "Craters"),
    ("ExternalEditorMode", "CustomEditor", "UserSelectedEditor"),
    ("FluidForces", "Enabled", "Experimental"),
    ("Font", "GothamSemibold", "GothamMedium"),
    ("Font", "Montserrat", "Gotham"),
    ("Font", "MontserratBlack", "GothamBlack"),
    ("Font", "MontserratBold", "GothamBold"),
    ("Font", "MontserratMedium", "GothamMedium"),
    ("FormFactor", "Block", "Brick"),
    ("InputType", "Action1", "NoInput"),
    ("InputType", "Action2", "NoInput"),
    ("InputType", "Action3", "NoInput"),
    ("InputType", "Action4", "NoInput"),
    ("InputType", "Action5", "NoInput"),
    ("InputType", "LeftTread", "NoInput"),
    ("InputType", "RightTread", "NoInput"),
    ("InputType", "Steer", "NoInput"),
    ("InputType", "Throtle", "NoInput"),
    ("InputType", "Throttle", "NoInput"),
    ("InputType", "UpDown", "NoInput"),
    ("KeyCode", "Touch", "TouchPosition"),
    ("KeyCode", "Unknown", "None"),
    ("Material", "Aluminum", "Foil"),
    ("Material", "Corroded Metal", "CorrodedMetal"),
    ("ModelLevelOfDetail", "Deactivated", "Disabled"),
    ("QualityLevel", "Level  1", "Level01"),
    ("QualityLevel", "Level  2", "Level02"),
    ("QualityLevel", "Level  3", "Level03"),
    ("QualityLevel", "Level  4", "Level04"),
    ("QualityLevel", "Level  5", "Level05"),
    ("QualityLevel", "Level  6", "Level06"),
    ("QualityLevel", "Level  7", "Level07"),
    ("QualityLevel", "Level  8", "Level08"),
    ("QualityLevel", "Level  9", "Level09"),
    ("QualityLevel", "Level 10", "Level10"),
    ("QualityLevel", "Level 11", "Level11"),
    ("QualityLevel", "Level 12", "Level12"),
    ("QualityLevel", "Level 13", "Level13"),
    ("QualityLevel", "Level 14", "Level14"),
    ("QualityLevel", "Level 15", "Level15"),
    ("QualityLevel", "Level 16", "Level16"),
    ("QualityLevel", "Level 17", "Level17"),
    ("QualityLevel", "Level 18", "Level18"),
    ("QualityLevel", "Level 19", "Level19"),
    ("QualityLevel", "Level 20", "Level20"),
    ("QualityLevel", "Level 21", "Level21"),
    ("RaycastFilterType", "Blacklist", "Exclude"),
    ("RaycastFilterType", "Whitelist", "Include"),
    ("SlimTintMode", "LOD", "LevelOfDetail"),
    ("SlimTintMode", "Zone", "DataModelState"),
    ("Style", "Alternating Supports", "AlternatingSupports"),
    ("Style", "Bridge Style Supports", "BridgeStyleSupports"),
    ("Style", "No Supports", "NoSupports"),
    ("SurfaceType", "Bumps", "Glue"),
    ("SurfaceType", "Spawn", "Smooth"),
    ("SurfaceType", "Unjoinable", "Smooth"),
    ("ThreadPoolConfig", "PartialThread", "Auto"),
];

const DB_NAME_RENAMES: &[(&str, &str, &str)] = &[
    ("DomainType", "EXPERIENCE", "Experience"),
    ("DomainType", "OAUTH", "OAuth"),
];

/**
    Formats a lua index key the way Roblox member errors do: strings as-is,
    numbers in plain decimal form (no trailing `.0` for integers).
*/
pub(crate) fn lua_key_to_string(key: &LuaValue) -> String {
    match key {
        LuaValue::String(s) => s.to_string_lossy(),
        LuaValue::Integer(i) => i.to_string(),
        LuaValue::Number(n) => {
            if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
                (*n as i64).to_string()
            } else {
                n.to_string()
            }
        }
        LuaValue::Boolean(b) => b.to_string(),
        other => other.type_name().to_string(),
    }
}

/// Truncates a Lua number toward zero into a `u32`, the rule shared by
/// `FromValue` and numeric enum indexing (`Enum.Family[value]`).
///
/// Negative, NaN, infinite and out-of-range values give `None`; `-0.5`
/// truncates to `0`, matching Luau's integer conversion.
fn lua_number_to_u32(value: &LuaValue) -> Option<u32> {
    match value {
        LuaValue::Integer(i) => u32::try_from(*i).ok(),
        LuaValue::Number(n) if n.is_finite() => {
            let truncated = n.trunc();
            if truncated < 0.0 || truncated > f64::from(u32::MAX) {
                None
            } else {
                Some(truncated as u32)
            }
        }
        _ => None,
    }
}

fn overlay_descriptors() -> &'static HashMap<&'static str, &'static EnumDescriptor<'static>> {
    static CACHE: OnceLock<HashMap<&'static str, &'static EnumDescriptor<'static>>> =
        OnceLock::new();
    CACHE.get_or_init(|| {
        let mut map = HashMap::with_capacity(OVERLAY_FAMILIES.len());
        for &(name, items) in OVERLAY_FAMILIES {
            let mut desc = EnumDescriptor::new(name);
            for &(item_name, value) in items {
                desc.items.insert(item_name, value);
            }
            let leaked: &'static EnumDescriptor<'static> = Box::leak(Box::new(desc));
            map.insert(name, leaked);
        }
        map
    })
}

fn extra_items_for(family: &str) -> &'static [(&'static str, u32)] {
    OVERLAY_EXTRA_ITEMS
        .iter()
        .find(|(fam, _)| *fam == family)
        .map(|(_, items)| *items)
        .unwrap_or(&[])
}

fn canonical_db_name<'a>(family: &str, db_name: &'a str) -> &'a str {
    DB_NAME_RENAMES
        .iter()
        .find(|(fam, db, _)| *fam == family && *db == db_name)
        .map(|(_, _, canonical)| *canonical)
        .unwrap_or(db_name)
}

fn alias_target(family: &str, name: &str) -> Option<&'static str> {
    LEGACY_ALIASES
        .iter()
        .find(|(fam, alias, _)| *fam == family && *alias == name)
        .map(|(_, _, canonical)| *canonical)
}

fn sort_items(items: &mut [(String, u32)]) {
    items.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
}

/// Canonical item list for one family: database items under their ApiDump
/// names, plus overlay members the database is missing, sorted by
/// (value, name) so results match ApiDump/GetEnumItems order.
fn compute_canonical_items(desc: &EnumDescriptor<'_>) -> Vec<(String, u32)> {
    let mut items: Vec<(String, u32)> = desc
        .items
        .iter()
        .map(|(name, value)| (canonical_db_name(desc.name, name).to_string(), *value))
        .collect();
    for &(name, value) in extra_items_for(desc.name) {
        // The database is authoritative: never add an overlay member that
        // would duplicate a name or a value already present.
        let name_taken = items.iter().any(|(n, _)| n == name);
        let value_taken = items.iter().any(|(_, v)| *v == value);
        if !name_taken && !value_taken {
            items.push((name.to_string(), value));
        }
    }
    sort_items(&mut items);
    items
}

/// One enum family's canonical items plus O(1) lookup indexes, built once
/// the first time the family is used.
///
/// `items` keeps the ApiDump/GetEnumItems order (sorted by value, then name),
/// while `by_name`/`by_value` turn item lookup into hash probes instead of a
/// linear scan over a freshly cloned item list.
#[derive(Debug)]
struct FamilyIndex {
    /// Stable numeric id, used to key the EnumItem userdata intern table.
    id: u32,
    /// Canonical items sorted by (value, name) - the GetEnumItems order.
    items: Vec<(String, u32)>,
    /// Canonical name or legacy alias -> position in `items`. An alias
    /// shadows a same-named item and maps to `None` when its target does not
    /// exist.
    by_name: HashMap<String, Option<usize>>,
    /// Item value -> position of the first matching item in `items`.
    by_value: HashMap<u32, usize>,
}

impl FamilyIndex {
    fn new(id: u32, family: &str, items: Vec<(String, u32)>) -> Self {
        let mut by_name: HashMap<String, Option<usize>> =
            HashMap::with_capacity(items.len() + LEGACY_ALIASES.len());
        let mut by_value: HashMap<u32, usize> = HashMap::with_capacity(items.len());
        for (position, (name, value)) in items.iter().enumerate() {
            // First entry wins, matching the old linear scan over the
            // (value, name)-sorted list.
            by_name.entry(name.clone()).or_insert(Some(position));
            by_value.entry(*value).or_insert(position);
        }
        // Aliases resolve before the canonical name and only one level
        // deep, exactly like the old alias_target() + find() pair; a
        // dangling alias resolves to nothing.
        for &(alias_family, alias, target) in LEGACY_ALIASES {
            if alias_family == family {
                let position = items.iter().position(|(name, _)| name.as_str() == target);
                by_name.insert(alias.to_string(), position);
            }
        }
        Self {
            id,
            items,
            by_name,
            by_value,
        }
    }

    /// Item value for a canonical name or legacy alias, without building an
    /// `EnumItem` (no name clone).
    fn value_of_name(&self, name: &str) -> Option<u32> {
        match self.by_name.get(name)? {
            Some(position) => Some(self.items[*position].1),
            None => None,
        }
    }

    /// Canonical item name for a value, without cloning it.
    fn name_of_value(&self, value: u32) -> Option<&str> {
        self.by_value
            .get(&value)
            .map(|position| self.items[*position].0.as_str())
    }

    fn item_by_name(&self, parent: &Enum, name: &str) -> Option<EnumItem> {
        let position = (*self.by_name.get(name)?)?;
        let (canonical, value) = &self.items[position];
        Some(EnumItem {
            parent: parent.clone(),
            name: canonical.clone(),
            value: *value,
        })
    }

    fn item_by_value(&self, parent: &Enum, value: u32) -> Option<EnumItem> {
        let (name, value) = &self.items[*self.by_value.get(&value)?];
        Some(EnumItem {
            parent: parent.clone(),
            name: name.clone(),
            value: *value,
        })
    }
}

/// All families (database + overlay) indexed once, keyed by family name.
fn family_indices() -> &'static HashMap<&'static str, FamilyIndex> {
    static CACHE: OnceLock<HashMap<&'static str, FamilyIndex>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let db = rbx_reflection_database::get().unwrap();
        let mut items_by_family: HashMap<&'static str, Vec<(String, u32)>> =
            HashMap::with_capacity(db.enums.len() + OVERLAY_FAMILIES.len());
        for (&name, desc) in &db.enums {
            items_by_family.insert(name, compute_canonical_items(desc));
        }
        for &(name, items) in OVERLAY_FAMILIES {
            items_by_family.entry(name).or_insert_with(|| {
                let mut items: Vec<(String, u32)> =
                    items.iter().map(|(n, v)| ((*n).to_string(), *v)).collect();
                sort_items(&mut items);
                items
            });
        }
        // Ids are assigned in name order so they are stable across runs.
        let mut names: Vec<&'static str> = items_by_family.keys().copied().collect();
        names.sort_unstable();
        let mut map: HashMap<&'static str, FamilyIndex> = HashMap::with_capacity(names.len());
        for (id, name) in names.into_iter().enumerate() {
            let items = items_by_family.remove(name).unwrap_or_default();
            map.insert(name, FamilyIndex::new(id as u32, name, items));
        }
        map
    })
}

/**
    An implementation of the [Enum](https://create.roblox.com/docs/reference/engine/datatypes/Enum) Roblox datatype.

    This implements all documented properties, methods & constructors of the Enum class as of November 2026.
*/
#[derive(Debug, Clone)]
pub struct Enum {
    pub(crate) desc: &'static EnumDescriptor<'static>,
    /// Lookup tables for this family, when it came from the database/overlay.
    index: Option<&'static FamilyIndex>,
}

impl Enum {
    pub(crate) fn from_name(name: impl AsRef<str>) -> Option<Self> {
        let name = name.as_ref();
        if family_is_excluded(name) {
            return None;
        }
        let db = rbx_reflection_database::get().unwrap();
        if let Some(desc) = db.enums.get(name) {
            return Some(Enum::from(desc));
        }
        Self::overlay_descriptor(name).map(Enum::from)
    }

    pub(crate) fn overlay_descriptor(name: &str) -> Option<&'static EnumDescriptor<'static>> {
        overlay_descriptors().get(name).copied()
    }

    pub(crate) fn overlay_family_names() -> impl Iterator<Item = &'static str> {
        OVERLAY_FAMILIES.iter().map(|(name, _)| *name)
    }

    fn alias_target(&self, name: &str) -> Option<&'static str> {
        alias_target(self.desc.name, name)
    }

    /// Numeric family id for the userdata intern key, when indexed.
    pub(crate) fn intern_id(&self) -> Option<u32> {
        self.index.map(|index| index.id)
    }

    /**
        All canonical items of this enum: DB items with legacy-stored names
        renamed to their canonical ApiDump names, plus overlay extra members.
        Sorted by value, matching ApiDump/GetEnumItems order.
    */
    #[must_use]
    pub(crate) fn canonical_items(&self) -> Vec<(String, u32)> {
        match self.index {
            Some(index) => index.items.clone(),
            // Descriptor that did not come from the database or overlay
            // (only possible for hand-built descriptors) - compute directly.
            None => compute_canonical_items(self.desc),
        }
    }

    /**
        Resolves an item by canonical or legacy-alias name.

        Matching is exact and case-sensitive, like Roblox.
    */
    pub(crate) fn item_by_name(&self, name: &str) -> Option<EnumItem> {
        match self.index {
            Some(index) => index.item_by_name(self, name),
            None => {
                let target = self.alias_target(name).unwrap_or(name);
                compute_canonical_items(self.desc)
                    .into_iter()
                    .find(|(item_name, _)| item_name == target)
                    .map(|(name, value)| EnumItem {
                        parent: self.clone(),
                        name,
                        value,
                    })
            }
        }
    }

    /**
        Resolves an item by numeric value, returning the canonical name.

        The list is sorted by (value, name), so the first match is stable even
        if a family ever contains the same value under more than one name.
    */
    pub(crate) fn item_by_value(&self, value: u32) -> Option<EnumItem> {
        match self.index {
            Some(index) => index.item_by_value(self, value),
            None => compute_canonical_items(self.desc)
                .into_iter()
                .find(|(_, item_value)| *item_value == value)
                .map(|(name, value)| EnumItem {
                    parent: self.clone(),
                    name,
                    value,
                }),
        }
    }

    /**
        Numeric value for a canonical name or legacy alias, without building
        an `EnumItem` - the allocation-free path behind name indexing,
        `FromName` and `FromValue`.
    */
    pub(crate) fn value_of_name(&self, name: &str) -> Option<u32> {
        match self.index {
            Some(index) => index.value_of_name(name),
            None => {
                let target = self.alias_target(name).unwrap_or(name);
                compute_canonical_items(self.desc)
                    .into_iter()
                    .find(|(item_name, _)| item_name == target)
                    .map(|(_, value)| value)
            }
        }
    }

    /**
        Whether the canonical item with this value is named `name`.

        This is the query-selector comparison: it only accepts the canonical
        (listed) names, not the hidden legacy aliases, and allocates nothing.
    */
    pub(crate) fn value_matches_name(&self, value: u32, name: &str) -> bool {
        match self.index {
            Some(index) => index.name_of_value(value) == Some(name),
            None => compute_canonical_items(self.desc)
                .into_iter()
                .any(|(item_name, item_value)| item_value == value && item_name == name),
        }
    }
}

impl LuaUserData for Enum {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        // Methods
        methods.add_method("GetEnumItems", |lua, this, ()| {
            let items = this
                .canonical_items()
                .into_iter()
                .map(|(name, value)| EnumItem {
                    parent: this.clone(),
                    name,
                    value,
                });
            items
                .map(|item| enum_item_to_lua(lua, item))
                .collect::<LuaResult<Vec<_>>>()
        });
        methods.add_method("FromName", |lua, this, name: String| {
            if let Some(value) = this.value_of_name(&name)
                && let Some(existing) = enum_value_to_lua(lua, this, value)?
            {
                return Ok(existing);
            }
            opt_enum_item_to_lua(lua, this.item_by_name(&name))
        });
        methods.add_method("FromValue", |lua, this, value: LuaValue| {
            // Roblox semantics: the argument must be a number. Non-number types
            // are an argument error; numbers are truncated toward zero and a
            // value with no matching item (including out-of-range magnitudes
            // such as math.huge) yields nil rather than an error.
            if !matches!(value, LuaValue::Integer(_) | LuaValue::Number(_)) {
                return Err(LuaError::RuntimeError(format!(
                    "invalid argument #2 to 'FromValue' (number expected, got {})",
                    value.type_name()
                )));
            }
            let resolved = lua_number_to_u32(&value);
            if let Some(v) = resolved
                && let Some(existing) = enum_value_to_lua(lua, this, v)?
            {
                return Ok(existing);
            }
            opt_enum_item_to_lua(lua, resolved.and_then(|v| this.item_by_value(v)))
        });
        methods.add_meta_method(LuaMetaMethod::Index, |lua, this, key: LuaValue| {
            // String keys are item names; numeric keys are item values
            // (Enum.KeyCode[97] == Enum.KeyCode.A), truncated toward zero
            // exactly like FromValue.
            let resolved: Option<u32> = match &key {
                // Valid UTF-8 keys (all real item names) borrow the Lua
                // string directly instead of allocating a copy.
                LuaValue::String(s) => match s.to_str() {
                    Ok(name) => this.value_of_name(&name),
                    Err(_) => this.value_of_name(&s.to_string_lossy()),
                },
                _ => lua_number_to_u32(&key),
            };
            if let Some(value) = resolved
                && let Some(existing) = enum_value_to_lua(lua, this, value)?
            {
                return Ok(existing);
            }
            let item = resolved.and_then(|value| this.item_by_value(value));
            match item {
                Some(item) => enum_item_to_lua(lua, item),
                None => Err(LuaError::RuntimeError(format!(
                    "{} is not a valid member of \"{}\"",
                    lua_key_to_string(&key),
                    this
                ))),
            }
        });
        methods.add_meta_method(
            LuaMetaMethod::NewIndex,
            |_, _this, (key, _value): (LuaValue, LuaValue)| {
                Err::<LuaValue, LuaError>(LuaError::RuntimeError(format!(
                    "{} is not a valid member of Enum",
                    lua_key_to_string(&key)
                )))
            },
        );
        // Metamethods
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl fmt::Display for Enum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Enum.{}", self.desc.name)
    }
}

impl PartialEq for Enum {
    fn eq(&self, other: &Self) -> bool {
        self.desc.name == other.desc.name
    }
}

impl From<&'static EnumDescriptor<'static>> for Enum {
    fn from(value: &'static EnumDescriptor<'static>) -> Self {
        Self {
            desc: value,
            index: family_indices().get(value.name),
        }
    }
}

/*
    Userdata interning

    Enums are interned in the same way as enum items and instances, so that
    two reads of the same enum give the *same* userdata - matching Roblox,
    and making enums work correctly as table keys and with rawequal.
*/
const ENUM_CACHE_KEY: &str = "__sol_roblox_enum_cache";

/**
    Converts an enum into its canonical lua userdata, creating and caching
    it the first time and returning the same userdata on subsequent calls.

    # Errors

    Errors if creating the userdata or accessing the interning cache fails.
*/
pub(crate) fn enum_to_lua(lua: &Lua, r#enum: Enum) -> LuaResult<LuaValue> {
    let cache = interning_cache(lua, ENUM_CACHE_KEY)?;
    // Indexed families key by their stable numeric id, which needs no Lua
    // string creation or hashing; hand-built descriptors fall back to the
    // family name (unique in this cache).
    let key: LuaValue = match r#enum.intern_id() {
        Some(id) => LuaValue::Integer(i64::from(id)),
        None => LuaValue::String(lua.create_string(r#enum.desc.name)?),
    };
    if let Ok(LuaValue::UserData(existing)) = cache.get::<LuaValue>(key.clone()) {
        return Ok(LuaValue::UserData(existing));
    }
    let userdata = lua.create_userdata(r#enum)?;
    cache.set(key, &userdata)?;
    Ok(LuaValue::UserData(userdata))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn family(name: &str) -> Enum {
        Enum::from_name(name).unwrap_or_else(|| panic!("missing enum family {name}"))
    }

    #[test]
    fn overlay_data_is_consistent_with_the_database() {
        let db = rbx_reflection_database::get().unwrap();
        for &(name, items) in OVERLAY_FAMILIES {
            assert!(!db.enums.contains_key(name), "{name} is also in the database");
            // TagReplicability is a real family with no declared items.
            assert!(
                !items.is_empty() || name == "TagReplicability",
                "{name} has no items"
            );
            assert!(
                Enum::overlay_descriptor(name).is_some(),
                "{name} has no descriptor"
            );
        }
        for &(family_name, extras) in OVERLAY_EXTRA_ITEMS {
            let desc = db
                .enums
                .get(family_name)
                .unwrap_or_else(|| panic!("{family_name} is not in the database"));
            for &(name, value) in extras {
                let mut conflicting = desc.items.iter().filter_map(|(db_name, db_value)| {
                    let canonical = canonical_db_name(family_name, *db_name);
                    (canonical == name || *db_value == value).then_some(canonical)
                });
                assert!(
                    conflicting.next().is_none(),
                    "{family_name}.{name} ({value}) conflicts with the database"
                );
            }
        }
        for &(family_name, alias, target) in LEGACY_ALIASES {
            let desc = match db.enums.get(family_name) {
                Some(desc) => desc,
                None => {
                    assert!(
                        Enum::overlay_descriptor(family_name).is_some(),
                        "{family_name}"
                    );
                    continue;
                }
            };
            assert!(
                desc.items
                    .keys()
                    .any(|db_name| canonical_db_name(family_name, *db_name) == target),
                "{family_name}.{alias} points at missing {target}"
            );
        }
        for &name in EXCLUDED_FAMILIES {
            assert!(db.enums.contains_key(name), "{name} is not in the database");
        }
    }

    #[test]
    fn canonical_items_match_the_database() {
        let db = rbx_reflection_database::get().unwrap();
        for desc in db.enums.values() {
            check_family_items(Enum::from(desc));
        }
        // Overlay families must be just as well-formed as database ones.
        for family_name in Enum::overlay_family_names() {
            check_family_items(family(family_name));
        }
    }

    fn check_family_items(e: Enum) {
        let family_name = e.desc.name;
        let items = e.canonical_items();

        if let Some(desc) = rbx_reflection_database::get().unwrap().enums.get(family_name) {
            for (db_name, db_value) in &desc.items {
                let canonical = canonical_db_name(family_name, db_name);
                assert!(
                    items.iter().any(|(n, v)| n == canonical && v == db_value),
                    "{family_name}.{db_name} missing from GetEnumItems"
                );
            }
        }

        // Sorted by value, and every value/name resolves back to the
        // same canonical item on every call.
        assert!(
            items.windows(2).all(|w| w[0].1 <= w[1].1),
            "{family_name} items are not sorted by value"
        );
        let mut names: Vec<_> = items.iter().map(|(n, _)| n).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), items.len(), "{family_name} has duplicate names");
        let mut values: Vec<_> = items.iter().map(|(_, v)| v).collect();
        values.sort();
        values.dedup();
        assert_eq!(values.len(), items.len(), "{family_name} has duplicate values");
        for (name, value) in &items {
            let by_name = e.item_by_name(name).expect(name);
            assert_eq!((&by_name.name, by_name.value), (name, *value));
            let by_value = e.item_by_value(*value).expect(name);
            let first_with_value = items.iter().find(|(_, v)| v == value).unwrap();
            assert_eq!(&by_value.name, &first_with_value.0);
        }
    }

    #[test]
    fn legacy_aliases_resolve_to_canonical_items() {
        let keycode = family("KeyCode");
        assert_eq!(keycode.item_by_name("Unknown").unwrap().name, "None");
        assert_eq!(keycode.item_by_name("Touch").unwrap().name, "TouchPosition");
        assert!(
            !keycode
                .canonical_items()
                .iter()
                .any(|(n, _)| n == "Unknown" || n == "Touch")
        );

        // ApiDump names that share a value slot with the runtime name resolve
        // to the runtime item instead of being listed twice.
        assert_eq!(
            family("CollisionFidelity").item_by_name("Scalable").unwrap().name,
            "Tunable"
        );
        assert_eq!(
            family("SlimTintMode").item_by_name("LOD").unwrap().name,
            "LevelOfDetail"
        );
        assert_eq!(
            family("SlimTintMode").item_by_name("Zone").unwrap().name,
            "DataModelState"
        );

        assert_eq!(family("Material").item_by_name("Aluminum").unwrap().name, "Foil");

        let domain = family("DomainType");
        assert_eq!(domain.item_by_name("EXPERIENCE").unwrap().name, "Experience");
        assert_eq!(domain.item_by_name("Experience").unwrap().value, 1);
        assert!(!domain.canonical_items().iter().any(|(n, _)| n == "EXPERIENCE"));
    }

    #[test]
    fn name_lookup_is_exact_and_case_sensitive() {
        let material = family("Material");
        assert!(material.item_by_name("Plastic").is_some());
        assert!(material.item_by_name("plastic").is_none());
        assert!(material.item_by_name("PLASTIC").is_none());
        assert!(material.item_by_name("").is_none());
    }

    #[test]
    fn overlay_families_and_items_resolve() {
        assert_eq!(family("OrthographicMode").item_by_name("MaxAxis").unwrap().value, 3);
        assert!(family("OrthographicMode").item_by_name("Perspective").is_none());
        assert_eq!(family("EasingStyle").item_by_name("Bezier").unwrap().value, 11);
        assert_eq!(family("DomainType").item_by_name("Group").unwrap().value, 2);
    }

    #[test]
    fn reference_exports_define_the_family_set() {
        assert_eq!(family("FileMode").item_by_name("Text").unwrap().value, 1);
        assert_eq!(
            family("HandRigDescriptionSide").item_by_name("Right").unwrap().value,
            2
        );
        assert_eq!(
            family("SolidPrimitiveType").item_by_name("Cone").unwrap().value,
            6
        );
        assert!(family("TagReplicability").canonical_items().is_empty());
        assert!(Enum::from_name("AnimatedImagePlaybackState").is_none());
        assert!(Enum::from_name("ProjectServiceOperationResult").is_none());
    }

    #[test]
    fn missing_values_are_none() {
        let material = family("Material");
        assert!(material.item_by_value(u32::MAX).is_none());
        assert!(family("Material").item_by_name("NotAnItem").is_none());
    }

    #[test]
    fn numeric_lookup_truncates_toward_zero() {
        assert_eq!(lua_number_to_u32(&LuaValue::Integer(97)), Some(97));
        assert_eq!(lua_number_to_u32(&LuaValue::Integer(-1)), None);
        assert_eq!(lua_number_to_u32(&LuaValue::Number(2.9)), Some(2));
        assert_eq!(lua_number_to_u32(&LuaValue::Number(-0.5)), Some(0));
        assert_eq!(lua_number_to_u32(&LuaValue::Number(f64::NAN)), None);
        assert_eq!(lua_number_to_u32(&LuaValue::Number(f64::INFINITY)), None);
        assert_eq!(lua_number_to_u32(&LuaValue::Nil), None);
    }

    #[test]
    fn name_and_value_indexes_agree() {
        // The string index, numeric index, FromName and FromValue all read the
        // same FamilyIndex maps: every listed item resolves identically.
        for desc in rbx_reflection_database::get().unwrap().enums.values() {
            let e = Enum::from(desc);
            for (name, value) in e.canonical_items() {
                assert_eq!(e.value_of_name(&name), Some(value), "{}.{name}", e.desc.name);
                assert!(e.value_matches_name(value, &name), "{}.{name}", e.desc.name);
                assert_eq!(e.item_by_name(&name).unwrap().value, value);
                assert_eq!(e.item_by_value(value).unwrap().name, name);
            }
        }
        // Aliases resolve for name lookup but are not canonical names.
        let material = family("Material");
        let foil = material.item_by_name("Foil").unwrap();
        assert_eq!(material.value_of_name("Aluminum"), Some(foil.value));
        assert!(material.value_matches_name(foil.value, "Foil"));
        assert!(!material.value_matches_name(foil.value, "Aluminum"));
    }

    #[test]
    fn api_dump_families_and_items_are_overlaid() {
        assert_eq!(family("Language").item_by_name("Default").unwrap().value, 0);
        assert_eq!(
            family("AnimationNodeType")
                .item_by_name("CompositeNode")
                .unwrap()
                .value,
            15
        );
        assert!(
            family("AvatarSettingsHitAndTouchDetectionMode")
                .item_by_name("UseHitbox")
                .is_none()
        );
    }
}
