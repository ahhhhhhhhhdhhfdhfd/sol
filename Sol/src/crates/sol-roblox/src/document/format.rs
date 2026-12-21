// Original implementation from Remodel:
// https://github.com/rojo-rbx/remodel/blob/master/src/sniff_type.rs

use std::path::Path;

/**
    A document format specifier.

    Valid variants are the following:

    - `Binary`
    - `Xml`

    Other variants are only to be used for logic internal to this crate.
*/
#[derive(Debug, Default, Clone, Copy, Hash, PartialEq, Eq)]
pub enum DocumentFormat {
    #[default]
    Binary,
    Xml,
}

impl DocumentFormat {
    /**
        Try to convert a file extension into a valid document format specifier.

        Returns `None` if the file extension is not a canonical roblox file format extension.
    */
    pub fn from_extension(extension: impl AsRef<str>) -> Option<Self> {
        match extension.as_ref() {
            "rbxl" | "rbxm" => Some(Self::Binary),
            "rbxlx" | "rbxmx" => Some(Self::Xml),
            _ => None,
        }
    }

    /**
        Try to convert a file path into a valid document format specifier.

        Returns `None` if the file extension of the path
        is not a canonical roblox file format extension.
    */
    pub fn from_path(path: impl AsRef<Path>) -> Option<Self> {
        match path
            .as_ref()
            .extension()
            .map(|ext| ext.to_string_lossy())
            .as_deref()
        {
            Some("rbxl") | Some("rbxm") => Some(Self::Binary),
            Some("rbxlx") | Some("rbxmx") => Some(Self::Xml),
            _ => None,
        }
    }

    /**
        Try to detect a document format specifier from file contents.

        Binary files always begin with the exact magic `<roblox!`. XML files
        begin with a `<roblox>` root element, which the XML spec allows to be
        preceded by a UTF-8 byte order mark, whitespace, and an XML declaration
        such as `<?xml version="1.0" encoding="utf-8"?>` - all of those are
        accepted here, matching what `rbx_xml` itself is able to decode.

        Returns `None` if the file contents do not seem to be from a valid roblox file.
    */
    pub fn from_bytes(bytes: impl AsRef<[u8]>) -> Option<Self> {
        let bytes = bytes.as_ref();

        // Binary files start with the magic, byte for byte, with no prologue.
        if bytes.starts_with(b"<roblox!") {
            return Some(Self::Binary);
        }

        // XML files may carry a byte order mark and any number of processing
        // instructions (the XML declaration, stylesheets), comments, and a
        // document type declaration before the root element. The XML parser
        // accepts all of them, so detection skips them too instead of
        // rejecting a document that can be decoded.
        let mut rest = bytes
            .strip_prefix(&[0xEFu8, 0xBB, 0xBF][..])
            .unwrap_or(bytes);
        loop {
            rest = trim_ascii_start(rest);
            if rest.starts_with(b"<?") {
                let end = rest.windows(2).position(|pair| pair == b"?>")?;
                rest = &rest[end + 2..];
            } else if rest.starts_with(b"<!--") {
                let end = rest.windows(3).position(|triple| triple == b"-->")?;
                rest = &rest[end + 3..];
            } else if rest.starts_with(b"<!DOCTYPE") {
                let end = rest.iter().position(|byte| *byte == b'>')?;
                rest = &rest[end + 1..];
            } else {
                break;
            }
        }

        match rest.strip_prefix(b"<roblox")?.first().copied() {
            Some(b' ' | b'>' | b'\t' | b'\r' | b'\n') => Some(Self::Xml),
            _ => None,
        }
    }
}

fn trim_ascii_start(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[start..]
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn from_extension_binary() {
        assert_eq!(
            DocumentFormat::from_extension("rbxl"),
            Some(DocumentFormat::Binary)
        );

        assert_eq!(
            DocumentFormat::from_extension("rbxm"),
            Some(DocumentFormat::Binary)
        );
    }

    #[test]
    fn from_extension_xml() {
        assert_eq!(
            DocumentFormat::from_extension("rbxlx"),
            Some(DocumentFormat::Xml)
        );

        assert_eq!(
            DocumentFormat::from_extension("rbxmx"),
            Some(DocumentFormat::Xml)
        );
    }

    #[test]
    fn from_extension_invalid() {
        assert_eq!(DocumentFormat::from_extension("csv"), None);
        assert_eq!(DocumentFormat::from_extension("json"), None);
        assert_eq!(DocumentFormat::from_extension("rbx"), None);
        assert_eq!(DocumentFormat::from_extension("rbxn"), None);
        assert_eq!(DocumentFormat::from_extension("xlx"), None);
        assert_eq!(DocumentFormat::from_extension("xmx"), None);
    }

    #[test]
    fn from_path_binary() {
        assert_eq!(
            DocumentFormat::from_path(PathBuf::from("model.rbxl")),
            Some(DocumentFormat::Binary)
        );

        assert_eq!(
            DocumentFormat::from_path(PathBuf::from("model.rbxm")),
            Some(DocumentFormat::Binary)
        );
    }

    #[test]
    fn from_path_xml() {
        assert_eq!(
            DocumentFormat::from_path(PathBuf::from("place.rbxlx")),
            Some(DocumentFormat::Xml)
        );

        assert_eq!(
            DocumentFormat::from_path(PathBuf::from("place.rbxmx")),
            Some(DocumentFormat::Xml)
        );
    }

    #[test]
    fn from_path_invalid() {
        assert_eq!(
            DocumentFormat::from_path(PathBuf::from("data-file.csv")),
            None
        );
        assert_eq!(
            DocumentFormat::from_path(PathBuf::from("nested/path/file.json")),
            None
        );
        assert_eq!(
            DocumentFormat::from_path(PathBuf::from(".no-name-strange-rbx")),
            None
        );
        assert_eq!(
            DocumentFormat::from_path(PathBuf::from("file_without_extension")),
            None
        );
    }

    #[test]
    fn from_bytes_binary() {
        assert_eq!(
            DocumentFormat::from_bytes(b"<roblox!hello"),
            Some(DocumentFormat::Binary)
        );

        assert_eq!(
            DocumentFormat::from_bytes(b"<roblox!"),
            Some(DocumentFormat::Binary)
        );
    }

    #[test]
    fn from_bytes_xml() {
        assert_eq!(
            DocumentFormat::from_bytes(b"<roblox xml:someschemajunk>"),
            Some(DocumentFormat::Xml)
        );

        assert_eq!(
            DocumentFormat::from_bytes(b"<roblox>"),
            Some(DocumentFormat::Xml)
        );
    }

    #[test]
    fn from_bytes_xml_with_prologue() {
        // An XML declaration, and whitespace, before the root element.
        assert_eq!(
            DocumentFormat::from_bytes(
                b"<?xml version=\"1.0\" encoding=\"utf-8\"?><roblox version=\"4\">"
            ),
            Some(DocumentFormat::Xml)
        );
        assert_eq!(
            DocumentFormat::from_bytes(b"  \r\n\t<roblox version=\"4\">"),
            Some(DocumentFormat::Xml)
        );
        // A UTF-8 byte order mark.
        assert_eq!(
            DocumentFormat::from_bytes(
                b"\xEF\xBB\xBF<roblox xmlns:xmime=\"http://www.w3.org/2005/05/xmlmime\">"
            ),
            Some(DocumentFormat::Xml)
        );
        // An XML declaration that is never closed is not a valid document.
        assert_eq!(
            DocumentFormat::from_bytes(b"<?xml version=\"1.0\"<roblox>"),
            None
        );
    }

    #[test]
    fn from_bytes_invalid() {
        assert_eq!(DocumentFormat::from_bytes(b""), None);
        assert_eq!(DocumentFormat::from_bytes(b" roblox"), None);
        assert_eq!(DocumentFormat::from_bytes(b"<roblox"), None);
        assert_eq!(DocumentFormat::from_bytes(b"<roblox-"), None);
    }

    #[test]
    fn from_bytes_xml_with_comments_and_pis() {
        // A comment before the declaration, which is before the root element.
        assert_eq!(
            DocumentFormat::from_bytes(
                b"<!-- generated -->\n<?xml version=\"1.0\"?>\n<roblox version=\"4\">"
            ),
            Some(DocumentFormat::Xml)
        );
        // Several processing instructions, including a non-declaration one.
        assert_eq!(
            DocumentFormat::from_bytes(
                b"<?xml version=\"1.0\"?><?xml-stylesheet href=\"a\"?><roblox>"
            ),
            Some(DocumentFormat::Xml)
        );
        // A document type declaration.
        assert_eq!(
            DocumentFormat::from_bytes(b"<!DOCTYPE roblox SYSTEM \"roblox.dtd\"><roblox>"),
            Some(DocumentFormat::Xml)
        );
        // An unclosed comment is not a valid document.
        assert_eq!(DocumentFormat::from_bytes(b"<!-- unclosed <roblox>"), None);
    }
}
