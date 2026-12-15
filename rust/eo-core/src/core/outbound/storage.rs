//! What `attachments/storage.ts` decides about a file it is handed, the core's: the limit, the
//! name it is shown by, the extension it is stored with and the type its bytes say. A run's files
//! (`supervisor::run_attachments`) and a pack's pulled ones (the developer pack's Jira pull,
//! rust/W8.md P4) are named and typed by the same rules.

/// `MAX_ATTACHMENT_BYTES`.
pub const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;

/// `basename(name.replace(/\\/g, "/"))`, then printable characters only, trimmed, or
/// `attachment` (`safeDisplayName`).
pub fn safe_display_name(name: &str) -> String {
    let slashed = name.replace('\\', "/");
    let trimmed = slashed.trim_end_matches('/');
    let leaf = trimmed.rsplit('/').next().unwrap_or_default();
    let kept: String = leaf
        .chars()
        .filter(|character| {
            let code = u32::from(*character);
            code >= 32 && code != 127
        })
        .collect();
    let kept = crate::ported::js_trim(&kept);
    if kept.is_empty() {
        "attachment".to_owned()
    } else {
        kept.to_owned()
    }
}

/// `extname(name)`, POSIX: from the last dot of the last segment, unless that dot starts it.
fn extname(name: &str) -> &str {
    let leaf = name.trim_end_matches('/');
    let leaf = leaf.rsplit('/').next().unwrap_or_default();
    match leaf.rfind('.') {
        Some(0) | None => "",
        Some(at) => &leaf[at..],
    }
}

/// `finalPath(id, name)`'s extension: the first twenty units of `extname`, letters, digits and
/// dots only.
pub fn stored_extension(name: &str) -> String {
    let units: Vec<u16> = extname(name).encode_utf16().take(20).collect();
    String::from_utf16_lossy(&units)
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || *character == '.')
        .collect()
}

/// `mimeTypeFor(name, data)`: what the bytes say, else the extension, else octet-stream.
pub fn mime_type_for(name: &str, data: &[u8]) -> String {
    let starts = |prefix: &[u8]| data.len() >= prefix.len() && &data[..prefix.len()] == prefix;
    if starts(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) {
        return "image/png".into();
    }
    if starts(&[0xff, 0xd8, 0xff]) {
        return "image/jpeg".into();
    }
    if starts(b"GIF87a") || starts(b"GIF89a") {
        return "image/gif".into();
    }
    if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return "image/webp".into();
    }
    if starts(b"%PDF-") {
        return "application/pdf".into();
    }
    match extname(name).to_lowercase().as_str() {
        ".txt" | ".log" => "text/plain",
        ".md" => "text/markdown",
        ".json" => "application/json",
        ".csv" => "text/csv",
        _ => "application/octet-stream",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_named_and_typed_as_attachment_storage_does_it() {
        assert_eq!(safe_display_name("../trace.log"), "trace.log");
        assert_eq!(safe_display_name("a\\b\\c.txt"), "c.txt");
        assert_eq!(safe_display_name("dir/"), "dir");
        assert_eq!(safe_display_name(" \u{1}\u{7f} "), "attachment");
        assert_eq!(stored_extension("trace.log"), ".log");
        assert_eq!(stored_extension(".bashrc"), "");
        assert_eq!(stored_extension("a.tar.gz"), ".gz");
        assert_eq!(stored_extension("x.t-x t"), ".txt");
        assert_eq!(
            stored_extension("x.abcdefghijklmnopqrstuvwxyz"),
            ".abcdefghijklmnopqrs"
        );
        assert_eq!(
            mime_type_for("x", &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
            "image/png"
        );
        assert_eq!(mime_type_for("x", b"%PDF-1.7"), "application/pdf");
        assert_eq!(mime_type_for("Notes.MD", b"# hi"), "text/markdown");
        assert_eq!(mime_type_for("data", b"??"), "application/octet-stream");
    }
}
