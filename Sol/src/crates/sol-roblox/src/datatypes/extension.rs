use super::*;

pub(crate) trait DomValueExt {
    fn variant_name(&self) -> Option<&'static str>;
}

impl DomValueExt for DomType {
    fn variant_name(&self) -> Option<&'static str> {
        #[allow(clippy::enum_glob_use)]
        use DomType::*;
        Some(match self {
            Attributes => "Attributes",
            Axes => "Axes",
            BinaryString => "BinaryString",
            Bool => "Bool",
            BrickColor => "BrickColor",
            CFrame => "CFrame",
            Color3 => "Color3",
            Color3uint8 => "Color3uint8",
            ColorSequence => "ColorSequence",
            Content => "Content",
            ContentId => "ContentId",
            Enum => "Enum",
            EnumItem => "EnumItem",
            Faces => "Faces",
            Float32 => "Float32",
            Float64 => "Float64",
            Font => "Font",
            Int32 => "Int32",
            Int64 => "Int64",
            MaterialColors => "MaterialColors",
            NumberRange => "NumberRange",
            NumberSequence => "NumberSequence",
            PhysicalProperties => "PhysicalProperties",
            Ray => "Ray",
            Rect => "Rect",
            Ref => "Ref",
            Region3 => "Region3",
            Region3int16 => "Region3int16",
            SharedString => "SharedString",
            String => "String",
            Tags => "Tags",
            UDim => "UDim",
            UDim2 => "UDim2",
            UniqueId => "UniqueId",
            Vector2 => "Vector2",
            Vector2int16 => "Vector2int16",
            Vector3 => "Vector3",
            Vector3int16 => "Vector3int16",
            OptionalCFrame => "OptionalCFrame",
            SecurityCapabilities => "SecurityCapabilities",
            NetAssetRef => "NetAssetRef",
            _ => return None,
        })
    }
}

impl DomValueExt for DomValue {
    fn variant_name(&self) -> Option<&'static str> {
        self.ty().variant_name()
    }
}

/**
    The value the engine answers for a property that exists with this type but
    has no stored default: the zero value of the type.

    A fresh Roblox instance never raises "missing default" for a real
    property - it answers `false`, `0`, `""`, a zero vector, the identity
    `CFrame`, an empty `Content`, and so on - so this is the closest faithful
    answer for the database's computed properties. Types whose zero is
    ambiguous (enums, sequences, fonts) stay `None` and keep their existing
    path.
*/
pub(crate) fn zero_variant(ty: DomType) -> Option<DomValue> {
    use rbx_dom_weak::types as t;
    Some(match ty {
        DomType::Bool => DomValue::Bool(false),
        DomType::Int32 => DomValue::Int32(0),
        DomType::Int64 => DomValue::Int64(0),
        DomType::Float32 => DomValue::Float32(0.0),
        DomType::Float64 => DomValue::Float64(0.0),
        DomType::String => DomValue::String(String::new()),
        DomType::ContentId => DomValue::ContentId(t::ContentId::new()),
        DomType::BinaryString => DomValue::BinaryString(t::BinaryString::new()),
        DomType::Vector2 => DomValue::Vector2(t::Vector2::new(0.0, 0.0)),
        DomType::Vector3 => DomValue::Vector3(t::Vector3::new(0.0, 0.0, 0.0)),
        DomType::Vector2int16 => DomValue::Vector2int16(t::Vector2int16::new(0, 0)),
        DomType::Vector3int16 => DomValue::Vector3int16(t::Vector3int16::new(0, 0, 0)),
        DomType::CFrame => DomValue::CFrame(t::CFrame::identity()),
        DomType::Color3 => DomValue::Color3(t::Color3::new(0.0, 0.0, 0.0)),
        DomType::UDim => DomValue::UDim(t::UDim::new(0.0, 0)),
        DomType::UDim2 => DomValue::UDim2(t::UDim2::new(
            t::UDim::new(0.0, 0),
            t::UDim::new(0.0, 0),
        )),
        DomType::Rect => DomValue::Rect(t::Rect::new(
            t::Vector2::new(0.0, 0.0),
            t::Vector2::new(0.0, 0.0),
        )),
        DomType::NumberRange => DomValue::NumberRange(t::NumberRange::new(0.0, 0.0)),
        DomType::Ray => DomValue::Ray(t::Ray::new(
            t::Vector3::new(0.0, 0.0, 0.0),
            t::Vector3::new(0.0, 0.0, 0.0),
        )),
        DomType::Region3 => DomValue::Region3(t::Region3::new(
            t::Vector3::new(0.0, 0.0, 0.0),
            t::Vector3::new(0.0, 0.0, 0.0),
        )),
        DomType::Region3int16 => DomValue::Region3int16(t::Region3int16::new(
            t::Vector3int16::new(0, 0, 0),
            t::Vector3int16::new(0, 0, 0),
        )),
        DomType::Content => DomValue::Content(t::Content::none()),
        DomType::BrickColor => DomValue::BrickColor(t::BrickColor::from_number(194)?),
        DomType::Axes => DomValue::Axes(t::Axes::empty()),
        DomType::Faces => DomValue::Faces(t::Faces::empty()),
        _ => return None,
    })
}

/**
    Conversions used when a dom value has to become something a person can
    write: a numeric comparison across the integer and float variants, or a
    `QueryDescendants` selector literal.
*/
pub(crate) trait DomValueQueryExt {
    /**
        Widens any numeric variant into an `f64`, for comparisons that need to
        work across the integer and floating point variants at once.
    */
    fn as_f64(&self) -> Option<f64>;

    /**
        Formats the value as a literal accepted by the `QueryDescendants`
        selector grammar (`[Prop = <literal>]` / `[$Attr = <literal>]`), or
        `None` if the value has no comparable literal form.

        Values the selector grammar can compare are booleans, numbers, and
        strings; enum items are handled separately by the matcher because they
        need the reflection database to resolve a name.
    */
    fn to_query_literal(&self) -> Option<String>;
}

impl DomValueQueryExt for DomValue {
    #[allow(clippy::cast_precision_loss)]
    fn as_f64(&self) -> Option<f64> {
        match self {
            DomValue::Int32(n) => Some(f64::from(*n)),
            DomValue::Int64(n) => Some(*n as f64),
            DomValue::Float32(n) => Some(f64::from(*n)),
            DomValue::Float64(n) => Some(*n),
            _ => None,
        }
    }

    fn to_query_literal(&self) -> Option<String> {
        match self {
            DomValue::Bool(b) => Some(b.to_string()),
            DomValue::Int32(n) => Some(n.to_string()),
            DomValue::Int64(n) => Some(n.to_string()),
            DomValue::Float32(n) => Some(n.to_string()),
            DomValue::Float64(n) => Some(n.to_string()),
            DomValue::String(s) => Some(s.clone()),
            DomValue::ContentId(s) => Some(AsRef::<str>::as_ref(s).to_string()),
            DomValue::Content(c) => c.as_uri().map(ToString::to_string),
            DomValue::BinaryString(s) => String::from_utf8(AsRef::<[u8]>::as_ref(s).to_vec()).ok(),
            _ => None,
        }
    }
}
