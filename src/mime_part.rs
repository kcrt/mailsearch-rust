//! What one MIME part of a message is: a container, an attachment, something
//! embedded in the body, or a whole message of its own — and what it is called.
//!
//! Both halves of the tool ask these questions, the scan for its attachment
//! filters and [`crate::message`] for listing and saving, so the answers live in
//! one place.

use mailparse::MailHeaderMap;

/// Whether a part is a container for other parts rather than content itself.
pub fn is_multipart(part: &mailparse::ParsedMail<'_>) -> bool {
    part.ctype.mimetype.to_lowercase().starts_with("multipart/")
}

/// Whether a part explicitly says `Content-Disposition: attachment`.
pub fn is_declared_attachment(part: &mailparse::ParsedMail<'_>) -> bool {
    matches!(
        part.get_content_disposition().disposition,
        mailparse::DispositionType::Attachment
    )
}

/// Whether a part is embedded in the message rather than attached to it.
///
/// Shared by `--has-attachment` (through [`part_is_attachment`], which explains
/// the shapes involved) and the attachment listing, so the two cannot disagree
/// about what is embedded.
pub fn is_inline(part: &mailparse::ParsedMail<'_>) -> bool {
    if is_declared_attachment(part) {
        return false;
    }
    // Either explicitly inline (or form-data/extension), or referenced from the
    // HTML body as `cid:`.
    ["Content-Disposition", "Content-ID"]
        .iter()
        .any(|header| part.headers.get_first_header(header).is_some())
}

/// Whether a single part counts as a real attachment.
///
/// Embedded images are the whole difficulty here: a signature logo is a named
/// image part just like a genuine attachment is, and mail from the same set of
/// correspondents arrives in both of the shapes below. Both were taken from
/// real mail while this was written.
///
/// ⚠️ `mailparse` reports [`DispositionType::Inline`] both for an explicit
/// `Content-Disposition: inline` and for a part carrying no such header at all,
/// so the header's presence has to be checked separately:
///
/// - Outlook (recent): `Content-Disposition: inline; filename="image001.png"`
///   — an explicit disposition, so the header check rejects it.
/// - Outlook (older, and Word-generated mail): no `Content-Disposition` at all,
///   only `Content-Type: image/png; name="image003.png"` plus a `Content-ID`
///   that the HTML part references as `cid:`. The `Content-ID` is what marks it
///   as embedded rather than attached.
///
/// An explicit `attachment` disposition always wins, `Content-ID` or not: if the
/// sender declared it an attachment, it is one — with the single exception of a
/// cryptographic signature; see [`is_detached_signature`].
fn part_is_attachment(part: &mailparse::ParsedMail<'_>) -> bool {
    if is_multipart(part) || is_detached_signature(&part.ctype.mimetype) {
        return false;
    }
    if is_declared_attachment(part) {
        return true;
    }
    if is_inline(part) {
        return false;
    }
    part.get_content_disposition()
        .params
        .contains_key("filename")
        || part.ctype.params.contains_key("name")
        || is_embedded_message(part)
}

/// MIME type of a whole message carried as one part of another.
pub const EMBEDDED_MESSAGE: &str = "message/rfc822";

/// Name given to an attached message that has neither a filename nor a Subject.
const EMBEDDED_MESSAGE_FALLBACK_NAME: &str = "forwarded-message";

/// Longest Subject, in characters, kept when naming an attached message, so the
/// name stays within what a filesystem accepts when it is saved.
const EMBEDDED_MESSAGE_NAME_MAX_CHARS: usize = 100;

/// Whether a part is a whole message: what Outlook's and Apple Mail's
/// "forward as attachment" produce, and how meeting invitations are passed on.
///
/// ⚠️ `mailparse` only parses `multipart/*` into subparts, so such a part has
/// none: the message inside, and its own attachments, are visible only by
/// parsing [`embedded_message_bytes`] separately.
pub fn is_embedded_message(part: &mailparse::ParsedMail<'_>) -> bool {
    part.ctype.mimetype.eq_ignore_ascii_case(EMBEDDED_MESSAGE)
}

/// The message a `message/rfc822` part carries, with its transfer encoding
/// undone, ready for `mailparse::parse_mail`.
///
/// `None` for any other part, and for one whose body is not in the file (a
/// `.partial.emlx` whose attachment Apple Mail has not fetched yet).
pub fn embedded_message_bytes(part: &mailparse::ParsedMail<'_>) -> Option<Vec<u8>> {
    if !is_embedded_message(part) {
        return None;
    }
    let bytes = part.get_body_raw().ok()?;
    (!bytes.iter().all(u8::is_ascii_whitespace)).then_some(bytes)
}

/// The filename of a part, decoded.
///
/// A part's declared `filename` (or `name`) wins. An attached message usually
/// declares neither — Outlook writes a bare `Content-Disposition: attachment` —
/// so it is named after its own Subject, the way Apple Mail shows it.
/// `None` for a part that is neither named nor a message.
pub fn part_file_name(part: &mailparse::ParsedMail<'_>) -> Option<String> {
    let disposition = part.get_content_disposition();
    if let Some(name) = disposition
        .params
        .get("filename")
        .or_else(|| part.ctype.params.get("name"))
    {
        return Some(decode_encoded_words(name));
    }
    if !is_embedded_message(part) {
        return None;
    }
    let subject = embedded_message_bytes(part)
        .and_then(|bytes| {
            mailparse::parse_headers(&bytes)
                .ok()
                .and_then(|(headers, _)| headers.get_first_value("Subject"))
        })
        .unwrap_or_default();
    Some(format!("{}.eml", embedded_message_stem(&subject)))
}

/// Decode any RFC 2047 encoded words left in a MIME parameter value.
///
/// `mailparse` decodes a plain `filename="=?iso-2022-jp?B?…?="`, but not one
/// Outlook splits across RFC 2231 continuations:
///
/// ```text
/// filename*0="=?iso-2022-jp?B?GyRCPzc1LBsoQjI2MDQxNSAbJEJOURsoQjIwMjYtMDAxIBsk";
/// filename*1="QjszGyhC?=  =?iso-2022-jp?B?GyRCRURCQE86GyhCKBskQj9XQi4bKEIpGyRC";
/// filename*2="M1gycRsoQi56aXA=?=";
/// ```
///
/// The base64 is split mid-word, so the segments have to be joined before
/// anything can be decoded — which `mailparse` does — and only then decoded,
/// which it does not. Without this pass the name is shown as its own encoding.
///
/// The decoding itself is handed back to `mailparse` by wrapping the value in a
/// synthetic header, rather than reimplemented: encoded-word parsing is fiddly,
/// and the charset support behind it is the reason NEC/IBM extension characters
/// survive at all.
fn decode_encoded_words(value: &str) -> String {
    if !value.contains("=?") {
        return value.to_string();
    }
    let synthetic = format!("X: {value}");
    mailparse::parse_header(synthetic.as_bytes())
        .map(|(header, _)| header.get_value())
        .unwrap_or_else(|_| value.to_string())
}

/// A Subject made safe to use as a filename stem.
///
/// Path separators would make the saved name lose everything before them, and
/// control characters (folded header lines) have no place in a filename.
fn embedded_message_stem(subject: &str) -> String {
    let stem: String = subject
        .chars()
        .filter(|ch| !ch.is_control())
        .map(|ch| if ch == '/' || ch == '\\' { '_' } else { ch })
        .take(EMBEDDED_MESSAGE_NAME_MAX_CHARS)
        .collect();
    let stem = stem.trim();
    if stem.is_empty() {
        EMBEDDED_MESSAGE_FALLBACK_NAME.to_string()
    } else {
        stem.to_string()
    }
}

/// Whether a MIME type is a detached cryptographic signature.
///
/// S/MIME/PGP signed mail carries the signature as a sibling part declared
/// `Content-Disposition: attachment` with a filename (`smime.p7s`,
/// `signature.asc`), which is indistinguishable from a real attachment by
/// structure alone. Nobody asking for "mail with an attachment" means a signed
/// bank notification, and Apple Mail agrees: it does not list these as
/// attachments either. Measured on real mail, they were **83 of the 831**
/// messages `--has-attachment` returned over 90 days.
///
/// Only *detached* signatures are excluded. `application/pkcs7-mime` — signed or
/// encrypted content rather than a signature over it — can carry the real
/// message and its attachments, so it is left alone.
fn is_detached_signature(mimetype: &str) -> bool {
    matches!(
        mimetype.to_lowercase().as_str(),
        "application/pkcs7-signature"
            | "application/x-pkcs7-signature"
            | "application/pgp-signature"
    )
}

/// Every real attachment's filename, lowercased for matching.
///
/// Uses the same notion of "real" as [`has_attachment`], so `--attachment-name`
/// and `--has-attachment` cannot disagree about what a message contains.
fn attachment_names(mail: &mailparse::ParsedMail<'_>, out: &mut Vec<String>) {
    if part_is_attachment(mail) {
        if let Some(name) = part_file_name(mail) {
            out.push(name.to_lowercase());
        }
    }
    for subpart in &mail.subparts {
        attachment_names(subpart, out);
    }
    // The attachments of an attached message count too: a forwarded meeting
    // invitation's `.ics` lives there.
    if let Some(bytes) = embedded_message_bytes(mail) {
        if let Ok(inner) = mailparse::parse_mail(&bytes) {
            attachment_names(&inner, out);
        }
    }
}

/// Whether any attachment's name contains any of `patterns`.
///
/// Patterns are expected to arrive lowercased, as the names are lowercased here.
pub fn matches_attachment_name(mail: &mailparse::ParsedMail<'_>, patterns: &[String]) -> bool {
    if patterns.is_empty() {
        return true;
    }
    let mut names = Vec::new();
    attachment_names(mail, &mut names);
    names
        .iter()
        .any(|name| patterns.iter().any(|pattern| name.contains(pattern)))
}

/// Whether a message carries at least one real attachment.
///
/// Only the MIME structure is inspected, never the payload, so this still works
/// on a `.partial.emlx` whose attachment bodies have not been downloaded — the
/// part headers and filenames are present even when the content is not.
pub fn has_attachment(mail: &mailparse::ParsedMail<'_>) -> bool {
    if part_is_attachment(mail) {
        return true;
    }
    mail.subparts.iter().any(has_attachment)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::mail;

    // ========== has_attachment ==========

    #[test]
    fn a_plain_message_has_no_attachment() {
        assert!(!has_attachment(&mail(
            "From: a@example.com\nContent-Type: text/plain\n\nbody"
        )));
    }

    #[test]
    fn text_and_html_alternatives_are_not_attachments() {
        assert!(!has_attachment(&mail(concat!(
            "Content-Type: multipart/alternative; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nplain\n",
            "--b\nContent-Type: text/html\n\n<p>html</p>\n",
            "--b--\n"
        ))));
    }

    #[test]
    fn a_declared_attachment_part_counts() {
        assert!(has_attachment(&mail(concat!(
            "Content-Type: multipart/mixed; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nbody\n",
            "--b\nContent-Type: application/pdf\n",
            "Content-Disposition: attachment; filename=\"a.pdf\"\n\nJVBER\n",
            "--b--\n"
        ))));
    }

    #[test]
    fn an_explicitly_inline_image_does_not_count() {
        // Outlook signature logos arrive exactly like this, on almost every
        // message from some correspondents; counting them would make
        // --has-attachment useless.
        assert!(!has_attachment(&mail(concat!(
            "Content-Type: multipart/related; boundary=b\n\n",
            "--b\nContent-Type: text/html\n\n<p>hi</p>\n",
            "--b\nContent-Type: image/png; name=\"image001.png\"\n",
            "Content-Disposition: inline; filename=\"image001.png\"\n\niVBOR\n",
            "--b--\n"
        ))));
    }

    #[test]
    fn a_named_image_with_a_content_id_does_not_count() {
        // The older-Outlook signature shape: no Content-Disposition at all, so
        // only the Content-ID separates it from a real attachment. Counting it
        // let two signature-only messages through --has-attachment.
        assert!(!has_attachment(&mail(concat!(
            "Content-Type: multipart/related; boundary=b\n\n",
            "--b\nContent-Type: text/html\n\n<img src=3D\"cid:image003.png@01DD\">\n",
            "--b\nContent-Type: image/png; name=\"image003.png\"\n",
            "Content-ID: <image003.png@01DD3CA1.F97A3580>\n\niVBOR\n",
            "--b--\n"
        ))));
    }

    #[test]
    fn a_declared_attachment_counts_even_with_a_content_id() {
        // An explicit disposition is the sender's own answer; trust it.
        assert!(has_attachment(&mail(concat!(
            "Content-Type: multipart/mixed; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nbody\n",
            "--b\nContent-Type: image/png; name=\"chart.png\"\n",
            "Content-ID: <chart@example.com>\n",
            "Content-Disposition: attachment; filename=\"chart.png\"\n\niVBOR\n",
            "--b--\n"
        ))));
    }

    // ========== matches_attachment_name ==========

    #[test]
    fn an_attachment_name_pattern_matches_a_substring() {
        let m = mail(concat!(
            "Content-Type: multipart/mixed; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nbody\n",
            "--b\nContent-Type: application/pdf\n",
            "Content-Disposition: attachment; filename=\"2026 report final.pdf\"\n\nJVBER\n",
            "--b--\n"
        ));
        assert!(matches_attachment_name(&m, &["report".to_string()]));
        assert!(!matches_attachment_name(&m, &["invoice".to_string()]));
    }

    #[test]
    fn no_attachment_name_pattern_matches_everything() {
        let m = mail("Content-Type: text/plain\n\nbody\n");
        assert!(matches_attachment_name(&m, &[]));
    }

    #[test]
    fn an_attachment_name_pattern_is_case_insensitive_for_ascii() {
        // Patterns arrive lowercased from `Config::filters`.
        let m = mail(concat!(
            "Content-Type: multipart/mixed; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nbody\n",
            "--b\nContent-Type: application/pdf\n",
            "Content-Disposition: attachment; filename=\"Report.PDF\"\n\nJVBER\n",
            "--b--\n"
        ));
        assert!(matches_attachment_name(&m, &["report.pdf".to_string()]));
    }

    #[test]
    fn repeated_attachment_name_patterns_are_or_combined() {
        let m = mail(concat!(
            "Content-Type: multipart/mixed; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nbody\n",
            "--b\nContent-Type: application/pdf\n",
            "Content-Disposition: attachment; filename=\"report.pdf\"\n\nJVBER\n",
            "--b--\n"
        ));
        assert!(matches_attachment_name(
            &m,
            &["invoice".to_string(), "report".to_string()]
        ));
    }

    #[test]
    fn a_signature_image_name_is_not_matchable() {
        // Otherwise `--attachment-name image001` would hit half the mailbox.
        let m = mail(concat!(
            "Content-Type: multipart/related; boundary=b\n\n",
            "--b\nContent-Type: text/html\n\n<img src=\"cid:i\">\n",
            "--b\nContent-Type: image/png; name=\"image001.png\"\n",
            "Content-ID: <i>\n\niVBOR\n",
            "--b--\n"
        ));
        assert!(!matches_attachment_name(&m, &["image001".to_string()]));
    }

    #[test]
    fn a_japanese_attachment_name_is_matchable() {
        // The name arrives RFC 2047 encoded and must be decoded before matching,
        // or a search for the case number could never hit.
        let m = mail(concat!(
            "Content-Type: multipart/mixed; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nbody\n",
            "--b\nContent-Type: application/x-zip-compressed\n",
            "Content-Disposition: attachment;\n",
            "\tfilename*0=\"=?iso-2022-jp?B?GyRCPzc1LBsoQjI2MDQxNSAbJEJOURsoQjIwMjYtMDAxIBsk\";\n",
            "\tfilename*1=\"QjszGyhC?=  =?iso-2022-jp?B?GyRCRURCQE86GyhCKBskQj9XQi4bKEIpGyRC\";\n",
            "\tfilename*2=\"M1gycRsoQi56aXA=?=\"\n\nUEsD\n",
            "--b--\n"
        ));
        assert!(matches_attachment_name(&m, &["倫2026-001".to_string()]));
        assert!(matches_attachment_name(&m, &["山田".to_string()]));
    }

    /// An attached message with no filename, carrying its own attachment.
    const FORWARDED_AS_ATTACHMENT: &str = concat!(
        "Content-Type: multipart/mixed; boundary=outer\n\n",
        "--outer\nContent-Type: text/plain\n\nbody\n",
        "--outer\nContent-Type: message/rfc822\n",
        "Content-Disposition: attachment\n\n",
        "Subject: Meeting/invitation\n",
        "Content-Type: multipart/mixed; boundary=inner\n\n",
        "--inner\nContent-Type: text/plain\n\njoin\n",
        "--inner\nContent-Type: application/octet-stream; name=\"Webex_meeting.ics\"\n",
        "Content-Disposition: attachment; filename=\"Webex_meeting.ics\"\n\nBEGIN\n",
        "--inner--\n",
        "--outer--\n"
    );

    #[test]
    fn an_attachment_inside_an_attached_message_is_matchable() {
        let m = mail(FORWARDED_AS_ATTACHMENT);
        assert!(matches_attachment_name(&m, &[".ics".to_string()]));
    }

    #[test]
    fn an_attached_message_is_matchable_by_its_subject_without_separators() {
        let m = mail(FORWARDED_AS_ATTACHMENT);
        assert!(matches_attachment_name(
            &m,
            &["meeting_invitation.eml".to_string()]
        ));
    }

    #[test]
    fn an_attached_message_without_a_disposition_still_counts() {
        let m = mail(concat!(
            "Content-Type: multipart/mixed; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nbody\n",
            "--b\nContent-Type: message/rfc822\n\n",
            "Subject: hi\n\nbody\n",
            "--b--\n"
        ));
        assert!(has_attachment(&m));
    }

    #[test]
    fn an_smime_signature_is_not_an_attachment() {
        // The shape every signed bank notification arrives in: a plain body plus
        // a detached signature declared as an attachment. 83 of 831 hits.
        assert!(!has_attachment(&mail(concat!(
            "Content-Type: multipart/signed; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nbody\n",
            "--b\nContent-Type: application/x-pkcs7-signature; name=\"smime.p7s\"\n",
            "Content-Disposition: attachment; filename=\"smime.p7s\"\n\nMIIN\n",
            "--b--\n"
        ))));
    }

    #[test]
    fn the_unprefixed_smime_signature_type_is_also_excluded() {
        // Both spellings occur in the wild, 19 and 64 times respectively.
        assert!(!has_attachment(&mail(concat!(
            "Content-Type: multipart/signed; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nbody\n",
            "--b\nContent-Type: application/pkcs7-signature; name=\"smime.p7s\"\n",
            "Content-Disposition: attachment; filename=\"smime.p7s\"\n\nMIIN\n",
            "--b--\n"
        ))));
    }

    #[test]
    fn a_pgp_signature_is_not_an_attachment() {
        assert!(!has_attachment(&mail(concat!(
            "Content-Type: multipart/signed; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nbody\n",
            "--b\nContent-Type: application/pgp-signature; name=\"signature.asc\"\n",
            "Content-Disposition: attachment; filename=\"signature.asc\"\n\n-----BEGIN\n",
            "--b--\n"
        ))));
    }

    #[test]
    fn a_real_attachment_alongside_a_signature_still_counts() {
        // Signed mail that also carries a document must not be filtered out.
        assert!(has_attachment(&mail(concat!(
            "Content-Type: multipart/signed; boundary=b\n\n",
            "--b\nContent-Type: multipart/mixed; boundary=c\n\n",
            "--c\nContent-Type: text/plain\n\nbody\n",
            "--c\nContent-Type: application/pdf; name=\"report.pdf\"\n",
            "Content-Disposition: attachment; filename=\"report.pdf\"\n\nJVBER\n",
            "--c--\n",
            "--b\nContent-Type: application/pkcs7-signature; name=\"smime.p7s\"\n",
            "Content-Disposition: attachment; filename=\"smime.p7s\"\n\nMIIN\n",
            "--b--\n"
        ))));
    }

    #[test]
    fn signed_or_encrypted_content_is_not_treated_as_a_signature() {
        // `pkcs7-mime` wraps the real message, attachments and all, so excluding
        // it would hide genuine attachments rather than signature noise.
        assert!(has_attachment(&mail(concat!(
            "Content-Type: multipart/mixed; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nbody\n",
            "--b\nContent-Type: application/pkcs7-mime; name=\"smime.p7m\"\n",
            "Content-Disposition: attachment; filename=\"smime.p7m\"\n\nMIIN\n",
            "--b--\n"
        ))));
    }

    #[test]
    fn a_named_part_without_a_disposition_header_counts() {
        // mailparse reports Inline for a missing Content-Disposition, so this is
        // the case that the header-presence check exists for.
        assert!(has_attachment(&mail(concat!(
            "Content-Type: multipart/mixed; boundary=b\n\n",
            "--b\nContent-Type: text/plain\n\nbody\n",
            "--b\nContent-Type: application/pdf; name=\"x.pdf\"\n\nJVBER\n",
            "--b--\n"
        ))));
    }

    #[test]
    fn an_attachment_only_message_with_no_multipart_counts() {
        assert!(has_attachment(&mail(concat!(
            "Content-Type: application/ms-tnef; name=\"winmail.dat\"\n",
            "Content-Disposition: attachment; filename=\"winmail.dat\"\n\ndata\n"
        ))));
    }
}
