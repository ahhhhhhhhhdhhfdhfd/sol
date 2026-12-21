use rbx_dom_weak::{InstanceBuilder as DomInstanceBuilder, WeakDom, types::Ref as DomRef};
use rbx_xml::{
    DecodeOptions as XmlDecodeOptions, DecodePropertyBehavior as XmlDecodePropertyBehavior,
    EncodeOptions as XmlEncodeOptions, EncodePropertyBehavior as XmlEncodePropertyBehavior,
};

mod error;
mod format;
mod kind;
mod postprocessing;

pub use error::*;
pub use format::*;
pub use kind::*;

use postprocessing::*;

use crate::instance::{Instance, dom_registry};

pub type DocumentResult<T> = Result<T, DocumentError>;

/**
    A container for [`rbx_dom_weak::WeakDom`] that also takes care of
    reading and writing different kinds and formats of roblox files.

    ---

    ### Code Sample #1

    ```rust ignore
    // Reading a document from a file

    let file_path = PathBuf::from("place-file.rbxl");
    let file_contents = std::fs::read(&file_path)?;

    let document = Document::from_bytes_auto(file_contents)?;

    // Writing a document to a file

    let file_path = PathBuf::from("place-file")
        .with_extension(document.extension()?);

    std::fs::write(&file_path, document.to_bytes()?)?;
    ```

    ---

    ### Code Sample #2

    ```rust ignore
    // Converting a Document to a DataModel or model child instances
    let data_model = document.into_data_model_instance()?;

    let model_children = document.into_instance_array()?;

    // Converting a DataModel or model child instances into a Document
    let place_doc = Document::from_data_model_instance(data_model)?;

    let model_doc = Document::from_instance_array(model_children)?;
    ```
*/
#[derive(Debug)]
pub struct Document {
    kind: DocumentKind,
    format: DocumentFormat,
    dom: WeakDom,
}

impl Document {
    /**
        Gets the canonical file extension for a given kind and
        format of document, which will follow this chart:

        | Kind  | Format | Extension |
        |:------|:-------|:----------|
        | Place | Binary | `rbxl`    |
        | Place | Xml    | `rbxlx`   |
        | Model | Binary | `rbxm`    |
        | Model | Xml    | `rbxmx`   |
    */
    #[must_use]
	#[rustfmt::skip]
    pub fn canonical_extension(kind: DocumentKind, format: DocumentFormat) -> &'static str {
        match (kind, format) {
            (DocumentKind::Place, DocumentFormat::Binary) => "rbxl",
            (DocumentKind::Place, DocumentFormat::Xml)    => "rbxlx",
            (DocumentKind::Model, DocumentFormat::Binary) => "rbxm",
            (DocumentKind::Model, DocumentFormat::Xml)    => "rbxmx",
        }
    }

    fn from_bytes_inner(bytes: impl AsRef<[u8]>) -> DocumentResult<(DocumentFormat, WeakDom)> {
        let bytes = bytes.as_ref();
        let format = DocumentFormat::from_bytes(bytes).ok_or(DocumentError::UnknownFormat)?;
        let dom = match format {
            DocumentFormat::Binary => rbx_binary::from_reader(bytes)
                .map_err(|err| DocumentError::ReadError(err.to_string())),
            DocumentFormat::Xml => {
                let xml_options = XmlDecodeOptions::new()
                    .property_behavior(XmlDecodePropertyBehavior::ReadUnknown);
                rbx_xml::from_reader(bytes, xml_options)
                    .map_err(|err| DocumentError::ReadError(err.to_string()))
            }
        }?;
        Ok((format, dom))
    }

    /**
        Decodes and creates a new document from a byte buffer.

        This will automatically handle and detect if the document should be decoded
        using a roblox binary or roblox xml format, and if it is a model or place file.

        Note that detection of model vs place file is heavily dependent on the structure
        of the file, and a model file with services in it will detect as a place file, so
        if possible using [`Document::from_bytes`] with an explicit kind should be preferred.

        # Errors

        Errors if the given bytes are not a valid roblox file.
    */
    pub fn from_bytes_auto(bytes: impl AsRef<[u8]>) -> DocumentResult<Self> {
        let (format, dom) = Self::from_bytes_inner(bytes)?;
        let kind = DocumentKind::from_weak_dom(&dom).ok_or(DocumentError::UnknownKind)?;
        Ok(Self { kind, format, dom })
    }

    /**
        Decodes and creates a new document from a byte buffer.

        This will automatically handle and detect if the document
        should be decoded using a roblox binary or roblox xml format.

        # Errors

        Errors if the given bytes are not a valid roblox file. The `kind` is
        recorded as given and is not checked against the contents: detection is
        heuristic (a model containing services looks like a place), so the
        explicit kind exists precisely to override it.
    */
    pub fn from_bytes(bytes: impl AsRef<[u8]>, kind: DocumentKind) -> DocumentResult<Self> {
        let (format, dom) = Self::from_bytes_inner(bytes)?;
        Ok(Self { kind, format, dom })
    }

    /**
        Encodes the document as a vector of bytes, to
        be written to a file or sent over the network.

        This will use the same format that the document was created
        with, meaning if the document is a binary document the output
        will be binary, and vice versa for xml and other future formats.

        # Errors

        Errors if the document can not be encoded.
    */
    pub fn to_bytes(&self) -> DocumentResult<Vec<u8>> {
        self.to_bytes_with_format(self.format)
    }

    /**
        Encodes the document as a vector of bytes, to
        be written to a file or sent over the network.

        # Errors

        Errors if the document can not be encoded.
    */
    pub fn to_bytes_with_format(&self, format: DocumentFormat) -> DocumentResult<Vec<u8>> {
        let mut bytes = Vec::new();
        match format {
            DocumentFormat::Binary => {
                rbx_binary::to_writer(&mut bytes, &self.dom, self.dom.root().children())
                    .map_err(|err| DocumentError::WriteError(err.to_string()))
            }
            DocumentFormat::Xml => {
                let xml_options = XmlEncodeOptions::new()
                    .property_behavior(XmlEncodePropertyBehavior::WriteUnknown);
                rbx_xml::to_writer(
                    &mut bytes,
                    &self.dom,
                    self.dom.root().children(),
                    xml_options,
                )
                .map_err(|err| DocumentError::WriteError(err.to_string()))
            }
        }?;
        Ok(bytes)
    }

    /**
        Gets the kind this document was created with.
    */
    #[must_use]
    pub fn kind(&self) -> DocumentKind {
        self.kind
    }

    /**
        Gets the format this document was created with.
    */
    #[must_use]
    pub fn format(&self) -> DocumentFormat {
        self.format
    }

    /**
        Gets the file extension for this document.
    */
    #[must_use]
    pub fn extension(&self) -> &'static str {
        Self::canonical_extension(self.kind, self.format)
    }

    /**
        Creates a `DataModel` instance out of this place document.

        # Errors

        Errors if the document is not a place.
    */
    pub fn into_data_model_instance(mut self) -> DocumentResult<Instance> {
        if self.kind != DocumentKind::Place {
            return Err(DocumentError::IntoDataModelInvalidArgs);
        }

        let dom_root = self.dom.root_ref();

        let data_model_ref = self
            .dom
            .insert(dom_root, DomInstanceBuilder::new("DataModel"));
        let data_model_child_refs = self.dom.root().children().to_vec();

        for child_ref in data_model_child_refs {
            if child_ref != data_model_ref {
                self.dom.transfer_within(child_ref, data_model_ref);
            }
        }

        // Register the parsed dom as-is and reference it directly, rather than
        // transferring its contents into a shared global dom - this keeps each
        // place's instances (and their possibly-colliding referents) isolated.
        let dom_id = dom_registry::register(self.dom);
        Ok(Instance::new(dom_id, data_model_ref))
    }

    /**
        Creates an array of instances out of this model document.

        # Errors

        Errors if the document is not a model.
    */
    pub fn into_instance_array(self) -> DocumentResult<Vec<Instance>> {
        if self.kind != DocumentKind::Model {
            return Err(DocumentError::IntoInstanceArrayInvalidArgs);
        }

        let dom_child_refs = self.dom.root().children().to_vec();

        let dom_id = dom_registry::register(self.dom);
        let root_child_instances = dom_child_refs
            .into_iter()
            .map(|child_ref| Instance::new(dom_id, child_ref))
            .collect();

        Ok(root_child_instances)
    }

    /**
        Creates a place document out of a `DataModel` instance.

        # Errors

        Errors if the instance is not a `DataModel`.
    */
    pub fn from_data_model_instance(i: Instance) -> DocumentResult<Self> {
        if i.get_class_name() != "DataModel" {
            return Err(DocumentError::FromDataModelInvalidArgs);
        }

        let mut dom = WeakDom::new(DomInstanceBuilder::new("ROOT"));
        let children: Vec<DomRef> = i
            .get_children()
            .iter()
            .map(|instance| instance.dom_ref)
            .collect();

        Instance::clone_multiple_into_external_dom(i.dom_id, &children, &mut dom);
        postprocess_dom_for_place(&mut dom);

        Ok(Self {
            kind: DocumentKind::Place,
            format: DocumentFormat::default(),
            dom,
        })
    }

    /**
        Creates a model document out of an array of instances.

        # Errors

        Errors if any of the instances is a `DataModel`.
    */
    pub fn from_instance_array(v: Vec<Instance>) -> DocumentResult<Self> {
        for i in &v {
            if i.get_class_name() == "DataModel" {
                return Err(DocumentError::FromInstanceArrayInvalidArgs);
            }
        }

        let mut dom = WeakDom::new(DomInstanceBuilder::new("ROOT"));
        // NOTE: Assumes all instances share a dom (the common case for a model);
        // clones are taken from the first instance's dom to preserve any refs
        // between them.
        if let Some(first) = v.first() {
            let instances: Vec<DomRef> = v.iter().map(|instance| instance.dom_ref).collect();
            Instance::clone_multiple_into_external_dom(first.dom_id, &instances, &mut dom);
        }
        postprocess_dom_for_model(&mut dom);

        Ok(Self {
            kind: DocumentKind::Model,
            format: DocumentFormat::default(),
            dom,
        })
    }
}

impl From<(DocumentKind, DocumentFormat, WeakDom)> for Document {
    fn from((kind, format, dom): (DocumentKind, DocumentFormat, WeakDom)) -> Self {
        Self { kind, format, dom }
    }
}

impl TryFrom<(DocumentFormat, WeakDom)> for Document {
    type Error = DocumentError;
    fn try_from((format, dom): (DocumentFormat, WeakDom)) -> Result<Self, Self::Error> {
        let kind = DocumentKind::from_weak_dom(&dom).ok_or(DocumentError::UnknownKind)?;
        Ok(Self { kind, format, dom })
    }
}

#[cfg(test)]
mod tests {
    use rbx_dom_weak::{
        InstanceBuilder as DomInstanceBuilder, WeakDom, types::Variant as DomValue, ustr,
    };

    use super::*;

    fn sample_model_dom() -> WeakDom {
        WeakDom::new(
            DomInstanceBuilder::new("ROOT")
                .with_child(DomInstanceBuilder::new("Folder").with_property(
                    // Not a property of Folder, so it only survives a
                    // round-trip if unknown properties are preserved.
                    "NotARealProperty",
                    DomValue::String("kept".into()),
                ))
                .with_child(DomInstanceBuilder::new("Part")),
        )
    }

    fn place_dom() -> WeakDom {
        WeakDom::new(
            DomInstanceBuilder::new("ROOT").with_child(DomInstanceBuilder::new("Workspace")),
        )
    }

    fn unknown_property(document: &Document) -> Option<DomValue> {
        document
            .dom
            .root()
            .children()
            .iter()
            .filter_map(|child_ref| document.dom.get_by_ref(*child_ref))
            .find(|instance| instance.class.as_str() == "Folder")
            .and_then(|folder| folder.properties.get(&ustr("NotARealProperty")).cloned())
    }

    fn place_with_unknown_dom() -> WeakDom {
        WeakDom::new(
            DomInstanceBuilder::new("ROOT").with_child(
                DomInstanceBuilder::new("Workspace").with_property(
                    // Not a property of Workspace - only preserved when the
                    // codec keeps unknown properties.
                    "NotARealProperty",
                    DomValue::Int32(7),
                ),
            ),
        )
    }

    fn workspace_unknown_property(document: &Document) -> Option<DomValue> {
        document
            .dom
            .root()
            .children()
            .iter()
            .filter_map(|child_ref| document.dom.get_by_ref(*child_ref))
            .find(|instance| instance.class.as_str() == "Workspace")
            .and_then(|workspace| workspace.properties.get(&ustr("NotARealProperty")).cloned())
    }

    fn unknown_property_bytes(document: &Document) -> Option<Vec<u8>> {
        match unknown_property(document)? {
            DomValue::String(s) => Some(s.into_bytes()),
            // rbx_binary decodes unknown string properties as BinaryString:
            // it cannot know the buffer is UTF-8. The bytes are the value.
            DomValue::BinaryString(s) => Some(AsRef::<[u8]>::as_ref(&s).to_vec()),
            other => panic!("unexpected type for an unknown property: {other:?}"),
        }
    }

    #[test]
    fn canonical_extensions() {
        assert_eq!(
            Document::canonical_extension(DocumentKind::Place, DocumentFormat::Binary),
            "rbxl"
        );
        assert_eq!(
            Document::canonical_extension(DocumentKind::Place, DocumentFormat::Xml),
            "rbxlx"
        );
        assert_eq!(
            Document::canonical_extension(DocumentKind::Model, DocumentFormat::Binary),
            "rbxm"
        );
        assert_eq!(
            Document::canonical_extension(DocumentKind::Model, DocumentFormat::Xml),
            "rbxmx"
        );
    }

    #[test]
    fn xml_round_trip_preserves_unknown_property() {
        let doc = Document::from((DocumentKind::Model, DocumentFormat::Xml, sample_model_dom()));
        let bytes = doc.to_bytes().unwrap();
        assert_eq!(
            DocumentFormat::from_bytes(&bytes),
            Some(DocumentFormat::Xml)
        );

        let decoded = Document::from_bytes(&bytes, DocumentKind::Model).unwrap();
        assert_eq!(decoded.format(), DocumentFormat::Xml);
        assert_eq!(
            unknown_property(&decoded),
            Some(DomValue::String("kept".into()))
        );
    }

    #[test]
    fn binary_round_trip_preserves_unknown_property() {
        let doc = Document::from((
            DocumentKind::Model,
            DocumentFormat::Binary,
            sample_model_dom(),
        ));
        let bytes = doc.to_bytes().unwrap();
        assert!(bytes.starts_with(b"<roblox!"));
        assert_eq!(
            DocumentFormat::from_bytes(&bytes),
            Some(DocumentFormat::Binary)
        );

        let decoded = Document::from_bytes(&bytes, DocumentKind::Model).unwrap();
        assert_eq!(decoded.format(), DocumentFormat::Binary);
        // rbx_binary decodes unknown string properties as BinaryString (it
        // cannot know the buffer is UTF-8), but the value bytes survive.
        assert_eq!(
            unknown_property_bytes(&decoded).as_deref(),
            Some(&b"kept"[..])
        );
    }

    #[test]
    fn xml_prologue_is_detected_and_readable() {
        let doc = Document::from((DocumentKind::Model, DocumentFormat::Xml, sample_model_dom()));
        let mut bytes = b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n".to_vec();
        bytes.extend(doc.to_bytes().unwrap());

        assert_eq!(
            DocumentFormat::from_bytes(&bytes),
            Some(DocumentFormat::Xml)
        );
        // rbx_xml itself accepts the declaration, so the document still reads.
        assert!(Document::from_bytes(&bytes, DocumentKind::Model).is_ok());
    }

    #[test]
    fn auto_detects_kind_from_contents() {
        let model_bytes = Document::from((
            DocumentKind::Model,
            DocumentFormat::Binary,
            sample_model_dom(),
        ))
        .to_bytes()
        .unwrap();
        assert_eq!(
            Document::from_bytes_auto(&model_bytes).unwrap().kind(),
            DocumentKind::Model
        );

        let place_bytes =
            Document::from((DocumentKind::Place, DocumentFormat::Binary, place_dom()))
                .to_bytes()
                .unwrap();
        assert_eq!(
            Document::from_bytes_auto(&place_bytes).unwrap().kind(),
            DocumentKind::Place
        );

        // An empty dom cannot be told apart, and garbage is not a document.
        let empty = Document::from((
            DocumentKind::Model,
            DocumentFormat::Binary,
            WeakDom::new(DomInstanceBuilder::new("ROOT")),
        ))
        .to_bytes()
        .unwrap();
        assert!(matches!(
            Document::from_bytes_auto(&empty),
            Err(DocumentError::UnknownKind)
        ));
        assert!(matches!(
            Document::from_bytes(b"not a roblox file", DocumentKind::Model),
            Err(DocumentError::UnknownFormat)
        ));
    }

    #[test]
    fn kind_conversions_and_their_errors() {
        let place = Document::from((DocumentKind::Place, DocumentFormat::Binary, place_dom()));
        let data_model = place.into_data_model_instance().unwrap();
        assert_eq!(data_model.get_class_name(), "DataModel");
        assert!(
            data_model
                .get_children()
                .iter()
                .any(|child| child.get_class_name() == "Workspace")
        );

        let model = Document::from((
            DocumentKind::Model,
            DocumentFormat::Binary,
            sample_model_dom(),
        ));
        let instances = model.into_instance_array().unwrap();
        assert_eq!(instances.len(), 2);
        assert_eq!(instances[1].get_class_name(), "Part");

        let place = Document::from((DocumentKind::Place, DocumentFormat::Binary, place_dom()));
        assert_eq!(
            place.into_instance_array().unwrap_err().to_string(),
            "Failed to convert into array of Instances - the given document is not a model"
        );

        let model = Document::from((
            DocumentKind::Model,
            DocumentFormat::Binary,
            sample_model_dom(),
        ));
        assert_eq!(
            model.into_data_model_instance().unwrap_err().to_string(),
            "Failed to convert into a DataModel - the given document is not a place"
        );
    }

    #[test]
    fn place_round_trip_preserves_unknown_property() {
        for format in [DocumentFormat::Xml, DocumentFormat::Binary] {
            let doc = Document::from((DocumentKind::Place, format, place_with_unknown_dom()));
            let bytes = doc.to_bytes().unwrap();
            assert_eq!(DocumentFormat::from_bytes(&bytes), Some(format));

            let decoded = Document::from_bytes(&bytes, DocumentKind::Place).unwrap();
            assert_eq!(decoded.format(), format);
            assert_eq!(workspace_unknown_property(&decoded), Some(DomValue::Int32(7)));
        }
    }

    #[test]
    fn xml_with_comment_prologue_is_detected_and_readable() {
        let doc = Document::from((DocumentKind::Model, DocumentFormat::Xml, sample_model_dom()));
        let mut bytes = b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!-- generated -->\n".to_vec();
        bytes.extend(doc.to_bytes().unwrap());

        assert_eq!(DocumentFormat::from_bytes(&bytes), Some(DocumentFormat::Xml));
        assert!(Document::from_bytes(&bytes, DocumentKind::Model).is_ok());
    }

    #[test]
    fn from_conversions_report_the_wrong_kind() {
        let part = Instance::new_orphaned("Part");
        assert_eq!(
            Document::from_data_model_instance(part)
                .unwrap_err()
                .to_string(),
            "Failed to convert into a place - the given instance is not a DataModel"
        );

        let data_model = Document::from((DocumentKind::Place, DocumentFormat::Binary, place_dom()))
            .into_data_model_instance()
            .unwrap();
        assert_eq!(
            Document::from_instance_array(vec![data_model])
                .unwrap_err()
                .to_string(),
            "Failed to convert into a model - a given instance is a DataModel"
        );
    }
}
