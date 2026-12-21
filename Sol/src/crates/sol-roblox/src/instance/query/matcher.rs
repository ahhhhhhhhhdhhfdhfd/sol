/*!
    Matcher for the `QueryDescendants` selector grammar.

    A complex selector is matched against a candidate instance right-to-left:
    the rightmost compound (the "subject") must match the candidate itself, then
    the remaining compounds are matched against the candidate's ancestor chain,
    up to but never past the current scope (the query root, or a `:has` subject).
*/

use rbx_dom_weak::types::{Variant as DomValue, VariantType as DomType};

use crate::datatypes::extension::{DomValueExt, DomValueQueryExt};
use crate::instance::Instance;
use crate::shared::instance::find_property_info;

use super::QueryError;
use super::ast::{Combinator, ComplexPart, ComplexSelector, CompoundSelector, SimpleSelector};

/**
    Compares a stored [`DomValue`] against a selector value literal.

    A selector value is always a raw string (quotes only widen the allowed
    character set); the comparison coerces it to the stored value's runtime
    type, matching Roblox: a numeric value parses the literal as a number, a
    boolean accepts only `true`/`false`, strings compare exactly
    (case-sensitive).

    Returns `Err(type_name)` if the stored value is of a type that cannot be
    compared (e.g. `Color3`, `Vector3`), so the caller can raise the appropriate
    "not supported for comparison" error.
*/
#[allow(clippy::float_cmp)]
fn compare_value(stored: &DomValue, literal: &str) -> Result<bool, String> {
    // NOTE: Numeric comparison is intentionally exact (not within an epsilon).
    // Roblox compares the parsed literal against the stored value exactly,
    // meaning `[X = 4]` must not match a value of `4.0001`.
    Ok(match stored {
        DomValue::Bool(b) => match literal {
            "true" => *b,
            "false" => !*b,
            _ => false,
        },
        DomValue::String(s) => s == literal,
        DomValue::BinaryString(s) => AsRef::<[u8]>::as_ref(s) == literal.as_bytes(),
        DomValue::SharedString(s) => s.data() == literal.as_bytes(),
        DomValue::ContentId(s) => AsRef::<str>::as_ref(s) == literal,
        DomValue::Content(c) => c.as_uri() == Some(literal),
        // EnumItem attribute values compare against the item's name.
        DomValue::EnumItem(item) => enum_value_matches(&item.ty, item.value, literal),
        other => match other.as_f64() {
            Some(number) => literal.parse::<f64>().is_ok_and(|value| number == value),
            None => return Err(comparison_type_name(other.ty())),
        },
    })
}

/**
    The type name the engine uses in "not supported for comparison" errors.

    rbx-dom's variant names are Rust-side identifiers; the engine reports its
    own reflection type names, and references are the one confirmed to differ:
    rbx-dom says `Ref`, the engine error says `RefType`.
*/
fn comparison_type_name(ty: DomType) -> String {
    match ty {
        DomType::Ref => "RefType".to_string(),
        other => other.variant_name().unwrap_or("unknown").to_string(),
    }
}

/**
    Resolves whether an enum value (by its numeric representation) corresponds to
    the given enum item name, using the reflection database.
*/
fn enum_value_matches(enum_name: &str, value: u32, literal: &str) -> bool {
    // Compare against the canonical item list, the same one `EnumItem` uses:
    // the bundled database stores some items under legacy names, and some
    // families only exist in the overlay, so a raw database lookup misses
    // both (`[Material = Foil]`, `[$Mode = MaxAxis]`).
    //
    // `value_matches_name` is the allocation-free form: one value lookup and
    // one name compare. Cloning the family's item list per candidate was the
    // whole cost of enum property scans.
    let Some(enum_type) = crate::datatypes::types::Enum::from_name(enum_name) else {
        return false;
    };
    enum_type.value_matches_name(value, literal)
}

fn match_property(node: Instance, name: &str, literal: &str) -> Result<bool, QueryError> {
    // `Name` and `ClassName` live outside the dom property map, so they
    // need direct comparison instead of the stored-value path below.
    if name == "Name" {
        return Ok(node.with_dom(|dom| {
            dom.get_by_ref(node.dom_ref)
                .is_some_and(|instance| instance.name.as_str() == literal)
        }));
    }
    if name == "ClassName" {
        return Ok(node.get_class_name() == literal);
    }

    let Some(info) = find_property_info(node.get_class_name(), name) else {
        // The property does not exist on this class - no match, no error.
        return Ok(false);
    };

    // Enum properties are compared against the enum item name (Roblox supports
    // these even though they are not a plain primitive).
    if let Some(enum_name) = &info.enum_name {
        // Read only the numeric value: `get_property` would clone the whole
        // dom value - including an EnumItem's family name string - once per
        // candidate.
        let stored = node.with_dom(|dom| {
            match dom
                .get_by_ref(node.dom_ref)?
                .properties
                .get(&rbx_dom_weak::ustr(name))?
            {
                DomValue::Enum(enum_value) => Some(enum_value.to_u32()),
                // Values written from Lua are stored as EnumItem, not Enum.
                DomValue::EnumItem(item) => Some(item.value),
                _ => None,
            }
        });
        let effective = stored.or(info.enum_default);
        return Ok(effective.is_some_and(|value| enum_value_matches(enum_name, value, literal)));
    }

    // Otherwise use the effective value (the explicitly stored value, falling
    // back to the class default - Roblox compares against the live/effective
    // value, so e.g. `[CanCollide = true]` matches an unmodified Part).
    let effective = node
        .get_property(name)
        .or_else(|| info.value_default.cloned());
    let Some(stored) = effective else {
        // No stored or default value, but the property still has a declared
        // type. The engine refuses to compare unsupported ones even when the
        // value is nil (`>>ObjectValue[Value = nil]` errors with "Property
        // Value of type RefType is not supported for comparison").
        if info.value_type == Some(DomType::Ref) {
            return Err(QueryError::UnsupportedPropertyType {
                name: name.to_string(),
                ty: "RefType".to_string(),
            });
        }
        return Ok(false);
    };

    compare_value(&stored, literal).map_err(|ty| QueryError::UnsupportedPropertyType {
        name: name.to_string(),
        // The engine names the property's declared type; rbx-dom may hold a
        // serialized variant instead (BasePart.Color is Color3uint8 on disk
        // but Color3 in the engine).
        ty: info.value_type.map(comparison_type_name).unwrap_or(ty),
    })
}

fn match_attribute(node: Instance, name: &str, literal: &str) -> Result<bool, QueryError> {
    let Some(stored) = node.get_attribute(name) else {
        return Ok(false);
    };
    compare_value(&stored, literal).map_err(|ty| QueryError::UnsupportedAttributeType {
        name: name.to_string(),
        ty,
    })
}

fn matches_simple(
    node: Instance,
    simple: &SimpleSelector,
    scope: Instance,
) -> Result<bool, QueryError> {
    match simple {
        SimpleSelector::Type(class_name) => Ok(node.is_a(class_name)),
        SimpleSelector::Tag(tag) => Ok(node.has_tag(tag)),
        // Read the name in place instead of `get_name()`, which clones it:
        // a #Name selector runs this once per candidate.
        SimpleSelector::Name(name) => Ok(node.with_dom(|dom| {
            dom.get_by_ref(node.dom_ref)
                .is_some_and(|instance| instance.name.as_str() == name.as_str())
        })),
        SimpleSelector::Property { name, value } => match_property(node, name, value),
        SimpleSelector::AttributeExists { name } => Ok(node.get_attribute(name).is_some()),
        SimpleSelector::Attribute { name, value } => match_attribute(node, name, value),
        SimpleSelector::Not(list) => {
            // Matches iff the node matches NONE of the inner selectors, in the
            // current scope.
            for complex in &list.0 {
                if matches_complex(node, complex, scope)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        SimpleSelector::Has(list) => {
            // Matches iff some descendant of the node matches one of the inner
            // selectors, evaluated relative to the node (the new scope).
            for candidate in node.get_descendants_preorder() {
                for complex in &list.0 {
                    if matches_complex(candidate, complex, node)? {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        }
        SimpleSelector::InRadius { radius, list } => {
            // Matches iff some instance in the current scope matching the
            // inner selector list is within `radius` studs of the node - a
            // join, so the inner list is matched against the whole scope and
            // not relative to the node.
            let Some(origin) = instance_position(node) else {
                // Without a position there is no distance to be within.
                return Ok(false);
            };
            let radius_sq = radius * radius;
            for candidate in scope.get_descendants_preorder() {
                let mut matched = false;
                for complex in &list.0 {
                    if matches_complex(candidate, complex, scope)? {
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    continue;
                }
                if let Some(other) = instance_position(candidate) {
                    let dx = f64::from(origin[0] - other[0]);
                    let dy = f64::from(origin[1] - other[1]);
                    let dz = f64::from(origin[2] - other[2]);
                    if dx * dx + dy * dy + dz * dz <= radius_sq {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        }
    }
}

/**
    Resolves the position an instance reports for itself, ignoring any
    bounding box over its descendants.

    A stored `CFrame` / `Position` / `WorldPosition` wins. When nothing is
    stored the instance still has a position if its class declares a `CFrame`
    default - an untouched `Part` sits at the identity `CFrame`, the origin,
    even though the dom holds no entry for it (writing a property equal to
    its default stores nothing).
*/
fn direct_position(instance: Instance) -> Option<[f32; 3]> {
    if let Some(DomValue::CFrame(cf)) = instance.get_property("CFrame") {
        let p = cf.position;
        return Some([p.x, p.y, p.z]);
    }
    if let Some(DomValue::Vector3(p)) = instance.get_property("Position") {
        return Some([p.x, p.y, p.z]);
    }
    if let Some(DomValue::Vector3(p)) = instance.get_property("WorldPosition") {
        return Some([p.x, p.y, p.z]);
    }
    if let Some(info) = find_property_info(instance.get_class_name(), "CFrame")
        && let Some(DomValue::CFrame(cf)) = info.value_default
    {
        let p = cf.position;
        return Some([p.x, p.y, p.z]);
    }
    None
}

/**
    Resolves the world position of an instance, used by `:in-radius`.

    Parts (and anything else with a `CFrame`) report their own position. A
    container - `Model`, `Folder`, `WorldModel` - has no position of its own,
    so it reports the center of the bounding box around its descendants,
    the same point `Model:GetBoundingBox()` is centered on. Instances with no
    position at all are not within any radius.
*/
fn instance_position(node: Instance) -> Option<[f32; 3]> {
    if let Some(position) = direct_position(node) {
        return Some(position);
    }

    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    let mut any = false;
    for descendant in node.get_descendants_preorder() {
        let Some(position) = direct_position(descendant) else {
            continue;
        };
        for (axis, value) in position.into_iter().enumerate() {
            min[axis] = min[axis].min(value);
            max[axis] = max[axis].max(value);
        }
        any = true;
    }
    if any {
        Some([
            (min[0] + max[0]) / 2.0,
            (min[1] + max[1]) / 2.0,
            (min[2] + max[2]) / 2.0,
        ])
    } else {
        None
    }
}

fn matches_compound(
    node: Instance,
    compound: &CompoundSelector,
    scope: Instance,
) -> Result<bool, QueryError> {
    for simple in &compound.0 {
        if !matches_simple(node, simple, scope)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn matches_complex(
    node: Instance,
    complex: &ComplexSelector,
    scope: Instance,
) -> Result<bool, QueryError> {
    let parts = &complex.parts;
    let last = parts.len() - 1;

    // The rightmost compound (the "subject") must match the candidate itself.
    if !matches_compound(node, &parts[last].compound, scope)? {
        return Ok(false);
    }

    match_left(node, parts, last, complex.leading, scope)
}

/**
    Walks the ancestor chain leftward, matching `parts[idx]` (already matched at
    `node`) back to `parts[0]`, then enforces the leading combinator.
*/
fn match_left(
    node: Instance,
    parts: &[ComplexPart],
    idx: usize,
    leading: Combinator,
    scope: Instance,
) -> Result<bool, QueryError> {
    if idx == 0 {
        return Ok(enforce_leading(node, leading, scope));
    }

    let combinator = parts[idx].combinator;
    let target = &parts[idx - 1].compound;

    match combinator {
        Combinator::Child => {
            // The parent must be a strict descendant of the scope (the scope
            // itself is never an eligible intermediate match).
            if let Some(parent) = node.get_parent()
                && parent != scope
                && matches_compound(parent, target, scope)?
            {
                return match_left(parent, parts, idx - 1, leading, scope);
            }
            Ok(false)
        }
        Combinator::Descendant => {
            // Try every ancestor up to (but not including) the scope, with
            // backtracking - a nearer ancestor matching `target` may fail
            // further left while a farther one succeeds.
            let mut ancestor = node.get_parent();
            while let Some(current) = ancestor {
                if current == scope {
                    break;
                }
                if matches_compound(current, target, scope)?
                    && match_left(current, parts, idx - 1, leading, scope)?
                {
                    return Ok(true);
                }
                ancestor = current.get_parent();
            }
            Ok(false)
        }
    }
}

/**
    Enforces the leading combinator of a complex selector against the scope.
    The node here is whatever matched the leftmost compound.
*/
fn enforce_leading(node: Instance, leading: Combinator, scope: Instance) -> bool {
    match leading {
        // The leftmost match must be a direct child of the scope.
        Combinator::Child => node.get_parent() == Some(scope),
        // Already guaranteed to be a strict descendant of the scope by
        // construction (the candidate set and ancestor walks never escape it).
        Combinator::Descendant => true,
    }
}

#[cfg(test)]
mod tests {
    use super::{compare_value, direct_position, instance_position};
    use crate::instance::Instance;
    use rbx_dom_weak::types::{
        CFrame as DomCFrame, Matrix3 as DomMatrix3, Variant as DomValue, Vector3 as DomVector3,
    };

    #[test]
    fn default_position_is_the_origin() {
        // An untouched Part has no stored CFrame, but it still sits at the
        // identity CFrame - the origin - and must participate in :in-radius.
        let part = Instance::new_orphaned("Part");
        assert_eq!(direct_position(part), Some([0.0, 0.0, 0.0]));

        // A Folder has no CFrame at all, stored or defaulted.
        let folder = Instance::new_orphaned("Folder");
        assert_eq!(direct_position(folder), None);
    }

    #[test]
    fn model_bounding_box_includes_default_positions() {
        let model = Instance::new_orphaned("Model");
        let at_origin = Instance::new_orphaned("Part");
        at_origin.set_parent(Some(model));
        let at_ten = Instance::new_orphaned("Part");
        at_ten.set_property(
            "CFrame",
            DomValue::CFrame(DomCFrame::new(
                DomVector3::new(10.0, 0.0, 0.0),
                DomMatrix3::identity(),
            )),
        );
        at_ten.set_parent(Some(model));

        assert_eq!(instance_position(model), Some([5.0, 0.0, 0.0]));
    }

    #[test]
    fn bool_comparison() {
        assert_eq!(compare_value(&DomValue::Bool(true), "true"), Ok(true));
        assert_eq!(compare_value(&DomValue::Bool(true), "false"), Ok(false));
        assert_eq!(compare_value(&DomValue::Bool(false), "false"), Ok(true));
        // Only "true"/"false" are accepted for a boolean.
        assert_eq!(compare_value(&DomValue::Bool(true), "1"), Ok(false));
    }

    #[test]
    fn number_coercion() {
        assert_eq!(compare_value(&DomValue::Float64(4.0), "4"), Ok(true));
        assert_eq!(compare_value(&DomValue::Float64(4.0), "4.0"), Ok(true));
        assert_eq!(compare_value(&DomValue::Int32(1000), "1e3"), Ok(true));
        assert_eq!(compare_value(&DomValue::Int64(-5), "-5"), Ok(true));
        // A non-numeric literal never matches a number.
        assert_eq!(compare_value(&DomValue::Float64(4.0), "true"), Ok(false));
    }

    #[test]
    fn string_comparison() {
        assert_eq!(
            compare_value(&DomValue::String("Fuji".into()), "Fuji"),
            Ok(true)
        );
        // Case-sensitive.
        assert_eq!(
            compare_value(&DomValue::String("Fuji".into()), "fuji"),
            Ok(false)
        );
        // A numeric-looking literal compared to a string value is a string compare.
        assert_eq!(compare_value(&DomValue::String("4".into()), "4"), Ok(true));
    }

    #[test]
    fn unsupported_type_reports_name() {
        let value = DomValue::Vector3(DomVector3::new(1.0, 2.0, 3.0));
        assert_eq!(compare_value(&value, "1"), Err("Vector3".to_string()));
    }
}
