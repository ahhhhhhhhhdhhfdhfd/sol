use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/**
    Buffered fast-path read of a whole file.

    Opens with `std::fs::File`, sizes the buffer from the file metadata in a
    single allocation, and reads to the end. This is the fast path a memory
    map would take without the map - one open, one allocation, one read
    loop, no per-line or per-chunk copying. A file that grows or is not a
    regular file (pipe, device) falls back to the growing read loop that
    `read_to_end` already implements.
*/
pub fn read_buffered(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    // Size the buffer from the metadata in one allocation, but keep a guard
    // against a bogus or sparse huge length claiming all of memory. The +1 is
    // deliberate: `read_to_end` detects EOF by reading once more, and with
    // capacity == len exactly that probe has nowhere to go - it reserves more
    // (amortized growth often doubles the buffer) and copies the whole file
    // once more just to see the EOF. One spare byte absorbs the probe.
    const MAX_PREALLOC: usize = 64 * 1024 * 1024;
    let capacity = file.metadata().map(|m| m.len() as usize).unwrap_or(0);
    let mut buf = Vec::with_capacity(capacity.min(MAX_PREALLOC).saturating_add(1));
    file.read_to_end(&mut buf)?;
    Ok(buf)
}

/**
    Splits raw file bytes into lines on `\n`, stripping a trailing `\r`
    from each line so CRLF files iterate the same as LF files.

    A trailing newline does not produce a final empty line. Bytes are kept
    as-is otherwise - no UTF-8 validation, the caller decides.
*/
pub fn split_lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    if matches!(lines.last(), Some(line) if line.is_empty()) {
        lines.pop();
    }
    for line in &mut lines {
        if let Some(stripped) = line.strip_suffix(b"\r") {
            *line = stripped;
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch_dir(tag: &str) -> std::path::PathBuf {
        let unique = format!(
            "sol_fs_test_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn read_buffered_returns_all_bytes() {
        let dir = scratch_dir("read");
        let path = dir.join("data.txt");
        let mut file = File::create(&path).unwrap();
        file.write_all(b"hello\nworld\n").unwrap();
        drop(file);

        let bytes = read_buffered(&path).unwrap();
        assert_eq!(bytes, b"hello\nworld\n");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_buffered_empty_file() {
        let dir = scratch_dir("empty");
        let path = dir.join("empty.bin");
        File::create(&path).unwrap();

        assert_eq!(read_buffered(&path).unwrap(), Vec::<u8>::new());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_buffered_missing_file_errors() {
        let dir = scratch_dir("missing");
        assert!(read_buffered(dir.join("nope.txt")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn split_lines_lf() {
        assert_eq!(split_lines(b"a\nb\nc"), vec![b"a".as_slice(), b"b", b"c"]);
    }

    #[test]
    fn split_lines_crlf() {
        assert_eq!(split_lines(b"a\r\nb\r\n"), vec![b"a".as_slice(), b"b"]);
    }

    #[test]
    fn split_lines_empty() {
        assert_eq!(split_lines(b""), Vec::<&[u8]>::new());
    }

    #[test]
    fn split_lines_keeps_inner_empty() {
        assert_eq!(split_lines(b"a\n\nb\n"), vec![b"a".as_slice(), b"", b"b"]);
    }

    #[test]
    fn split_lines_no_final_newline() {
        assert_eq!(split_lines(b"only"), vec![b"only".as_slice()]);
    }
}
