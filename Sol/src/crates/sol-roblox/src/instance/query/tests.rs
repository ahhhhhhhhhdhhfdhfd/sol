use rbx_dom_weak::types::{
    Attributes as DomAttributes, CFrame as DomCFrame, EnumItem as DomEnumItem,
    Matrix3 as DomMatrix3, Tags as DomTags, Variant as DomValue, Vector3 as DomVector3,
};

use crate::datatypes::extension::DomValueQueryExt;
use crate::instance::{Instance, query::query_descendants};

fn child(parent: Instance, class: &str, name: &str) -> Instance {
    let inst = Instance::new_orphaned(class);
    inst.set_name(name);
    inst.set_parent(Some(parent));
    inst
}

fn names(instances: &[Instance]) -> Vec<String> {
    instances.iter().map(Instance::get_name).collect()
}

fn run(root: Instance, selector: &str) -> Vec<String> {
    names(&query_descendants(root, selector).unwrap())
}

fn material_enum_value(name: &str) -> u32 {
    rbx_reflection_database::get()
        .unwrap()
        .enums
        .get("Material")
        .and_then(|desc| desc.items.iter().find(|(item, _)| **item == name))
        .map(|(_, value)| *value)
        .unwrap_or_else(|| panic!("Material.{name} missing from reflection database"))
}

/// A `DomEnumItem` resolved through the canonical item list (legacy aliases
/// and overlay families included), like the runtime `EnumItem` conversion.
fn material_item(name: &str) -> DomEnumItem {
    let material = crate::datatypes::types::Enum::from_name("Material").unwrap();
    let item = material
        .item_by_name(name)
        .unwrap_or_else(|| panic!("Material.{name} missing from the enum"));
    DomEnumItem {
        ty: "Material".into(),
        value: item.value,
    }
}

// Builds:
//   root (Folder)
//   |- ModelA (Model)        [tag Apple, attr Variety=Fuji, Flavor=4, OnFire=true, Vec=Vector3]
//   |  |- RedTree (Part)     [CanCollide=false, tag Fruit]
//   |  '- MeshA (MeshPart)   [tag SwordPart]
//   |- FolderB (Folder)
//   |  '- ModelC (Model)
//   |     '- PartC (Part)    [default CanCollide=true]
//   '- PartD (Part)          [attr OnFire=true]
fn build_tree() -> Instance {
    let root = Instance::new_orphaned("Folder");
    root.set_name("QDRoot");

    let model_a = child(root, "Model", "ModelA");
    model_a.set_property(
        "Tags",
        DomValue::Tags(DomTags::from(vec!["Apple".to_string()])),
    );
    let mut attrs = DomAttributes::new();
    attrs.insert("Variety".into(), DomValue::String("Fuji".into()));
    attrs.insert("Flavor".into(), DomValue::Float64(4.0));
    attrs.insert("OnFire".into(), DomValue::Bool(true));
    attrs.insert(
        "Vec".into(),
        DomValue::Vector3(DomVector3::new(1.0, 2.0, 3.0)),
    );
    attrs.insert(
        "Mat".into(),
        DomValue::EnumItem(DomEnumItem {
            ty: "Material".into(),
            value: material_enum_value("Plastic"),
        }),
    );
    model_a.set_property("Attributes", DomValue::Attributes(attrs));

    let red_tree = child(model_a, "Part", "RedTree");
    red_tree.set_property("CanCollide", DomValue::Bool(false));
    red_tree.set_property(
        "Tags",
        DomValue::Tags(DomTags::from(vec!["Fruit".to_string()])),
    );

    let mesh_a = child(model_a, "MeshPart", "MeshA");
    mesh_a.set_property(
        "Tags",
        DomValue::Tags(DomTags::from(vec!["SwordPart".to_string()])),
    );

    let folder_b = child(root, "Folder", "FolderB");
    let model_c = child(folder_b, "Model", "ModelC");
    child(model_c, "Part", "PartC");

    let part_d = child(root, "Part", "PartD");
    let mut d_attrs = DomAttributes::new();
    d_attrs.insert("OnFire".into(), DomValue::Bool(true));
    part_d.set_property("Attributes", DomValue::Attributes(d_attrs));

    root
}

#[test]
fn class_is_a_and_order() {
    let root = build_tree();
    // IsA + preorder DFS order (parent before children, left to right).
    assert_eq!(run(root, "Part"), vec!["RedTree", "PartC", "PartD"]);
    assert_eq!(run(root, "MeshPart"), vec!["MeshA"]);
    // Unknown class matches nothing (no error). Case-sensitive.
    assert_eq!(run(root, "Paart"), Vec::<String>::new());
    assert_eq!(run(root, "meshpart"), Vec::<String>::new());
}

#[test]
fn tag_name_attribute() {
    let root = build_tree();
    assert_eq!(run(root, ".Fruit"), vec!["RedTree"]);
    assert_eq!(run(root, "#RedTree"), vec!["RedTree"]);
    assert_eq!(run(root, "[$FuelCapacity]"), Vec::<String>::new());
    // Both ModelA and PartD carry OnFire=true (preorder: ModelA first).
    assert_eq!(run(root, "[$OnFire = true]"), vec!["ModelA", "PartD"]);
    assert_eq!(run(root, "[$Variety = Fuji]"), vec!["ModelA"]);
    assert_eq!(run(root, "[$Variety = fuji]"), Vec::<String>::new());
}

#[test]
fn attribute_number_coercion() {
    let root = build_tree();
    // Numeric attribute matches unquoted and quoted numeric literals.
    assert_eq!(run(root, "[$Flavor = 4]"), vec!["ModelA"]);
    assert_eq!(run(root, r#"[$Flavor = "4"]"#), vec!["ModelA"]);
    assert_eq!(run(root, r#"[$Flavor = "4.0"]"#), vec!["ModelA"]);
}

#[test]
fn property_default_fallback() {
    let root = build_tree();
    // CanCollide defaults to true on Parts/MeshParts; RedTree is explicitly
    // false. Effective-value comparison must honor the reflection default.
    assert_eq!(
        run(root, "[CanCollide = true]"),
        vec!["MeshA", "PartC", "PartD"]
    );
    assert_eq!(run(root, "[CanCollide = false]"), vec!["RedTree"]);
}

#[test]
fn unsupported_type_errors() {
    let root = build_tree();
    // A Color3 property cannot be compared.
    let err = query_descendants(root, "[Color = 1]").unwrap_err();
    assert!(matches!(
        err,
        super::QueryError::UnsupportedPropertyType { .. }
    ));
    // Neither can a Vector3 attribute.
    let err = query_descendants(root, "[$Vec = 1]").unwrap_err();
    assert!(matches!(
        err,
        super::QueryError::UnsupportedAttributeType { .. }
    ));
}

#[test]
fn compound_and_whitespace() {
    let root = build_tree();
    // Whitespace is insignificant: a run of simples is one compound (AND).
    assert_eq!(run(root, "Part #RedTree"), vec!["RedTree"]);
    assert_eq!(run(root, "Part#RedTree"), vec!["RedTree"]);
    assert_eq!(run(root, "Model.Apple"), vec!["ModelA"]);
    // "Model Part" = IsA Model AND IsA Part = nothing.
    assert_eq!(run(root, "Model Part"), Vec::<String>::new());
}

#[test]
fn combinators() {
    let root = build_tree();
    // Direct children of root only.
    assert_eq!(run(root, "> Part"), vec!["PartD"]);
    // .SwordPart whose parent IsA Model.
    assert_eq!(run(root, "Model > .SwordPart"), vec!["MeshA"]);
    // Parts that are descendants of any Model.
    assert_eq!(run(root, "Model >> Part"), vec!["RedTree", "PartC"]);
}

#[test]
fn selector_list_no_dedup() {
    let root = build_tree();
    // Per-selector grouping, no de-duplication.
    assert_eq!(
        run(root, "Part, Part"),
        vec!["RedTree", "PartC", "PartD", "RedTree", "PartC", "PartD"]
    );
}

#[test]
fn not_and_has() {
    let root = build_tree();
    // :not returns all descendants except the excluded ones.
    assert_eq!(
        run(root, ":not(MeshPart)"),
        vec!["ModelA", "RedTree", "FolderB", "ModelC", "PartC", "PartD"]
    );
    // MeshA is tagged SwordPart but has no children, so no MeshPart has a
    // SwordPart-tagged direct child.
    assert_eq!(
        run(root, "MeshPart:has(> .SwordPart)"),
        Vec::<String>::new()
    );
    // ModelA contains RedTree (tagged Fruit).
    assert_eq!(run(root, "Model:has(.Fruit)"), vec!["ModelA"]);
}

#[test]
fn self_excluded() {
    let root = build_tree();
    // The receiver itself is never part of the result set.
    assert_eq!(run(root, "Folder"), vec!["FolderB"]);
}

#[test]
fn attribute_enum_item_and_query_literal() {
    let root = build_tree();
    // EnumItem attribute values compare by item name.
    assert_eq!(run(root, "[$Mat = Plastic]"), vec!["ModelA"]);
    assert_eq!(run(root, "[$Mat = Wood]"), Vec::<String>::new());
    // The extension helper formats a dom value as a selector literal.
    let literal = DomValue::String("Fuji".into()).to_query_literal().unwrap();
    assert_eq!(
        run(root, &format!("[$Variety = {literal}]")),
        vec!["ModelA"]
    );
    assert_eq!(
        DomValue::Float64(4.0).to_query_literal().as_deref(),
        Some("4")
    );
    assert_eq!(
        DomValue::Vector3(DomVector3::new(0.0, 0.0, 0.0)).to_query_literal(),
        None
    );
}

#[test]
fn in_radius() {
    let root = Instance::new_orphaned("Folder");
    root.set_name("RadiusRoot");

    let place_part = |name: &str, z: f32| {
        let part = child(root, "Part", name);
        part.set_property(
            "CFrame",
            DomValue::CFrame(DomCFrame::new(
                DomVector3::new(0.0, 0.0, z),
                DomMatrix3::identity(),
            )),
        );
        part
    };
    let a = place_part("A", 0.0);
    let b = place_part("B", 5.0);
    place_part("C", 50.0);

    // B is 5 studs from A, C is 50 - only A and B are within 10 of A.
    assert_eq!(run(root, ":in-radius(10, #A)"), vec!["A", "B"]);
    assert_eq!(run(root, ":in-radius(4, #A)"), vec!["A"]);

    // Every positioned instance is within 0 of itself.
    assert_eq!(run(root, ":in-radius(0, Part)"), vec!["A", "B", "C"]);

    // A Model has no position of its own - it is the center of the bounding
    // box around its parts, (A + B) / 2 = 2.5 studs from A.
    let model = Instance::new_orphaned("Model");
    model.set_name("RadiusModel");
    model.set_parent(Some(root));
    a.set_parent(Some(model));
    b.set_parent(Some(model));
    assert_eq!(run(root, ":in-radius(3, #A)"), vec!["RadiusModel", "A"]);
    assert_eq!(run(root, ":in-radius(2, #A)"), vec!["A"]);
}

#[test]
fn enum_property_matches_stored_enum_item() {
    let root = build_tree();
    let part = child(root, "Part", "EnumPart");
    part.set_property("Material", DomValue::EnumItem(material_item("Wood")));
    // A property written from Lua is stored as EnumItem - it must still match.
    assert_eq!(run(root, "[Material = Wood]"), vec!["EnumPart"]);
    // Every other part keeps the default.
    assert_eq!(
        run(root, "[Material = Plastic]"),
        vec!["RedTree", "MeshA", "PartC", "PartD"]
    );
}

#[test]
fn enum_property_matches_canonical_item_names() {
    let root = build_tree();
    let part = child(root, "Part", "FoilPart");
    // The bundled database stores this item under its legacy name
    // ("Aluminum"); the canonical name is "Foil".
    part.set_property("Material", DomValue::EnumItem(material_item("Foil")));
    assert_eq!(run(root, "[Material = Foil]"), vec!["FoilPart"]);
    assert_eq!(run(root, "[Material = Aluminum]"), Vec::<String>::new());
}

#[test]
fn attribute_enum_matches_overlay_family() {
    let root = build_tree();
    let part = child(root, "Part", "OverlayPart");
    let ortho = crate::datatypes::types::Enum::from_name("OrthographicMode").unwrap();
    let max_axis = ortho.item_by_name("MaxAxis").unwrap();
    let mut attrs = DomAttributes::new();
    attrs.insert(
        "Mode".into(),
        DomValue::EnumItem(DomEnumItem {
            ty: "OrthographicMode".into(),
            value: max_axis.value,
        }),
    );
    part.set_property("Attributes", DomValue::Attributes(attrs));
    assert_eq!(run(root, "[$Mode = MaxAxis]"), vec!["OverlayPart"]);
}

#[test]
fn attribute_enum_matches_canonical_item_names() {
    let root = build_tree();
    let part = child(root, "Part", "AliasPart");
    let mut attrs = DomAttributes::new();
    attrs.insert("Mat".into(), DomValue::EnumItem(material_item("Aluminum")));
    part.set_property("Attributes", DomValue::Attributes(attrs));
    assert_eq!(run(root, "[$Mat = Foil]"), vec!["AliasPart"]);
}

#[test]
fn ref_property_with_nil_value_errors_like_the_engine() {
    let root = Instance::new_orphaned("Folder");
    child(root, "ObjectValue", "OV");
    let err = query_descendants(root, "[Value = nil]").unwrap_err();
    assert_eq!(
        err.to_string(),
        "Property Value of type RefType is not supported for comparison"
    );
}

#[test]
fn unsupported_type_errors_use_engine_type_names() {
    let root = build_tree();
    assert_eq!(
        query_descendants(root, "[Color = 1]").unwrap_err().to_string(),
        "Property Color of type Color3 is not supported for comparison"
    );
}
