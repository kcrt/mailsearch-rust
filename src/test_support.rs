//! Fixtures shared by the unit tests of several modules.

use std::path::PathBuf;

/// An `.emlx` as Mail writes it, without the plist: length line, message.
///
/// The count has to be right — [`crate::email::rfc822_slice`] slices by it, so a
/// placeholder would truncate the fixture rather than the plist.
pub fn emlx(message: &str) -> String {
    format!("{}\n{message}", message.len())
}

/// The same, with the trailing Apple plist every real `.emlx` carries.
pub fn emlx_with_plist(message: &str) -> String {
    let plist = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist><dict/></plist>\n";
    format!("{}{plist}", emlx(message))
}

/// Path of a file under `tests/fixtures`.
pub fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Parse a message written inline, for tests about one header or one part.
pub fn mail(raw: &str) -> mailparse::ParsedMail<'_> {
    mailparse::parse_mail(raw.as_bytes()).unwrap()
}
