//! Which mailbox a message file sits in, named the way a person scanning the
//! results needs: is this the sent copy, an unsent draft, or something binned?
//!
//! Apple Mail stores each mailbox as a `<name>.mbox` directory, nested for
//! sub-mailboxes, so `…/INBOX.mbox/Sent.mbox/<uuid>/Data/…/123.emlx` is in the
//! IMAP folder `INBOX/Sent`. Server folder names vary (`Sent`, `Sent Messages`,
//! `Drafts`, `Deleted Messages`, `spam`), so the common roles are folded into one
//! label each; anything else keeps its own name.

use std::path::Path;
use unicode_normalization::UnicodeNormalization;

/// Labels for the common mailbox roles, and the folder names (lowercased) each
/// one covers. A sub-mailbox takes its top folder's role: `Archive/2015` is
/// still archived mail. Japanese names cover Gmail and Mail in a Japanese locale.
const ROLES: &[(&str, &[&str])] = &[
    (
        "Sent",
        &[
            "sent",
            "sent messages",
            "sent mail",
            "sent items",
            "送信済み",
            "送信済みメール",
            "送信メール",
        ],
    ),
    ("Draft", &["draft", "drafts", "下書き"]),
    (
        "Trash",
        &["trash", "deleted messages", "deleted items", "ゴミ箱"],
    ),
    (
        "Archive",
        &["archive", "all mail", "アーカイブ", "すべてのメール"],
    ),
    ("Junk", &["junk", "spam", "迷惑メール"]),
    ("Outbox", &["outbox", "送信トレイ"]),
];

/// The label for the mailbox holding `path`: `Inbox`, a role from [`ROLES`],
/// or the folder path itself (`Scan`, `Projects/2026`) when it has no role.
/// Empty when the path contains no `.mbox` directory at all.
///
/// Folder names are NFC-normalised: macOS stores `すべてのメール` decomposed
/// (`へ` + combining dakuten), which would neither match [`ROLES`] nor `grep`.
pub fn mailbox_label(path: &Path) -> String {
    let mut folders: Vec<String> = path
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .filter_map(|name| name.strip_suffix(".mbox"))
        .map(|name| name.nfc().collect())
        .collect();

    // IMAP accounts nest every folder under INBOX; the INBOX level itself is
    // only meaningful when nothing is below it.
    if folders
        .first()
        .is_some_and(|top| top.eq_ignore_ascii_case("INBOX"))
    {
        if folders.len() == 1 {
            return "Inbox".to_string();
        }
        folders.remove(0);
    }
    // Gmail puts its system folders under `[Gmail]`.
    if folders.len() > 1 && folders[0].starts_with('[') && folders[0].ends_with(']') {
        folders.remove(0);
    }

    let Some(top) = folders.first() else {
        return String::new();
    };
    let top_lower = top.to_lowercase();
    ROLES
        .iter()
        .find(|(_, names)| names.contains(&top_lower.as_str()))
        .map(|(label, _)| label.to_string())
        .unwrap_or_else(|| folders.join("/"))
}

/// A mailbox label in the form labels are compared in: NFC and lowercase, so
/// `inbox` finds `Inbox` and a typed `すべて` finds macOS's decomposed one.
pub fn fold_label(label: &str) -> String {
    label.trim().nfc().collect::<String>().to_lowercase()
}

/// Whether `dir` holds one mailbox's own messages: the `<uuid>` directory
/// directly inside a `<name>.mbox`, as opposed to a sub-mailbox beside it.
pub fn is_message_store(dir: &Path) -> bool {
    let is_mbox = |path: &Path| path.extension().is_some_and(|ext| ext == "mbox");
    !is_mbox(dir) && dir.parent().is_some_and(is_mbox)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(path: &str) -> String {
        mailbox_label(Path::new(path))
    }

    const ACCOUNT: &str = "/Users/u/Library/Mail/V10/0000-ACCOUNT";
    const TAIL: &str = "1111-STORE/Data/1/2/3/Messages/123456.emlx";

    #[test]
    fn inbox_itself_is_inbox() {
        assert_eq!(label(&format!("{ACCOUNT}/INBOX.mbox/{TAIL}")), "Inbox");
    }

    #[test]
    fn imap_folders_under_inbox_get_their_role() {
        assert_eq!(
            label(&format!("{ACCOUNT}/INBOX.mbox/Sent.mbox/{TAIL}")),
            "Sent"
        );
        assert_eq!(
            label(&format!("{ACCOUNT}/INBOX.mbox/Draft.mbox/{TAIL}")),
            "Draft"
        );
        assert_eq!(
            label(&format!("{ACCOUNT}/INBOX.mbox/Trash.mbox/{TAIL}")),
            "Trash"
        );
        assert_eq!(
            label(&format!("{ACCOUNT}/INBOX.mbox/spam.mbox/{TAIL}")),
            "Junk"
        );
    }

    #[test]
    fn server_name_variants_share_a_label() {
        assert_eq!(
            label(&format!("{ACCOUNT}/Sent Messages.mbox/{TAIL}")),
            "Sent"
        );
        assert_eq!(label(&format!("{ACCOUNT}/Drafts.mbox/{TAIL}")), "Draft");
        assert_eq!(
            label(&format!("{ACCOUNT}/Deleted Messages.mbox/{TAIL}")),
            "Trash"
        );
        assert_eq!(
            label(&format!("{ACCOUNT}/[Gmail].mbox/Sent Mail.mbox/{TAIL}")),
            "Sent"
        );
    }

    #[test]
    fn japanese_folder_names_get_their_role() {
        assert_eq!(
            label(&format!(
                "{ACCOUNT}/[Gmail].mbox/すべてのメール.mbox/{TAIL}"
            )),
            "Archive"
        );
        assert_eq!(label(&format!("{ACCOUNT}/下書き.mbox/{TAIL}")), "Draft");
    }

    #[test]
    fn decomposed_names_as_macos_stores_them_still_match() {
        let decomposed: String = "すべてのメール".nfd().collect();
        assert_eq!(
            label(&format!("{ACCOUNT}/[Gmail].mbox/{decomposed}.mbox/{TAIL}")),
            "Archive"
        );
        let unmatched: String = "受信箱の整理".nfd().collect();
        assert_eq!(
            label(&format!("{ACCOUNT}/{unmatched}.mbox/{TAIL}")),
            "受信箱の整理"
        );
    }

    #[test]
    fn a_sub_mailbox_takes_its_parents_role() {
        assert_eq!(
            label(&format!(
                "{ACCOUNT}/INBOX.mbox/Archive.mbox/2015.mbox/{TAIL}"
            )),
            "Archive"
        );
    }

    #[test]
    fn other_folders_keep_their_name() {
        assert_eq!(
            label(&format!("{ACCOUNT}/INBOX.mbox/Scan.mbox/{TAIL}")),
            "Scan"
        );
        assert_eq!(
            label(&format!("{ACCOUNT}/Lists.mbox/Errors.mbox/{TAIL}")),
            "Lists/Errors"
        );
        assert_eq!(label(&format!("{ACCOUNT}/Outbox.mbox/{TAIL}")), "Outbox");
    }

    #[test]
    fn a_path_outside_any_mailbox_has_no_label() {
        assert_eq!(label("/tmp/message.emlx"), "");
    }
}
