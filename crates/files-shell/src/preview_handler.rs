//! Windows preview handlers (B-26): which one a kind of file has, as Explorer finds it.
//! Files hosts it out of process (files-win's preview host); this only reads the classes.

/// The shell extension point of preview handlers (IPreviewHandler).
pub const PREVIEW_HANDLER_SHELLEX: &str = "{8895b1c6-b41f-4c1c-a562-0d564250836f}";

/// The CLSID of the preview handler registered for `extension` (".docx"), found as
/// Explorer looks: the extension's own ShellEx key, then its ProgID's, then
/// SystemFileAssociations' for the extension and for its perceived type ("text").
/// `read(key, name)` gives a value under the classes root ("" names the default value).
pub fn preview_handler_for(
    extension: &str,
    read: &dyn Fn(&str, &str) -> Option<String>,
) -> Option<String> {
    if !is_extension(extension) {
        return None;
    }
    let extension = extension.to_lowercase();
    let handler_of = |class: &str| {
        read(&format!(r"{class}\ShellEx\{PREVIEW_HANDLER_SHELLEX}"), "").filter(|v| is_clsid(v))
    };
    let class_named = |name: &str| read(&extension, name).filter(|class| is_class_name(class));
    handler_of(&extension)
        .or_else(|| class_named("").and_then(|progid| handler_of(&progid)))
        .or_else(|| handler_of(&format!(r"SystemFileAssociations\{extension}")))
        .or_else(|| {
            class_named("PerceivedType")
                .and_then(|kind| handler_of(&format!(r"SystemFileAssociations\{kind}")))
        })
}

/// ".docx": a dot, then letters, digits, '-' or '_'; never a path.
fn is_extension(text: &str) -> bool {
    text.strip_prefix('.').is_some_and(|rest| {
        !rest.is_empty()
            && rest.len() <= 32
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    })
}

/// A ProgID such as "Word.Document.12"; a backslash would reach another key.
fn is_class_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 128
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// "{8895b1c6-b41f-4c1c-a562-0d564250836f}": what a ShellEx key names, and nothing else.
fn is_clsid(text: &str) -> bool {
    let Some(inner) = text.strip_prefix('{').and_then(|t| t.strip_suffix('}')) else {
        return false;
    };
    let groups: Vec<&str> = inner.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(group, len)| group.len() == len && group.chars().all(|c| c.is_ascii_hexdigit()))
}

/// The handler Windows' own classes (HKEY_CLASSES_ROOT) register for `extension`.
pub fn registered_preview_handler(extension: &str) -> Option<String> {
    preview_handler_for(extension, &files_win::hkcr_text)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn hive(keys: &[(&str, &str)]) -> HashMap<String, String> {
        keys.iter()
            .map(|(k, v)| (k.to_lowercase(), (*v).to_owned()))
            .collect()
    }

    /// Keys are "key" for a default value and "key|name" for a named one.
    fn reader(hive: &HashMap<String, String>) -> impl Fn(&str, &str) -> Option<String> + '_ {
        move |key: &str, name: &str| {
            let at = if name.is_empty() {
                key.to_lowercase()
            } else {
                format!("{key}|{name}").to_lowercase()
            };
            hive.get(&at).cloned()
        }
    }

    #[test]
    fn finds_handler_for_txt() {
        let handler = "{1531d583-8375-4d3f-b5fb-d23bbd169f22}";
        let ext = format!(r".txt\ShellEx\{PREVIEW_HANDLER_SHELLEX}");
        let classes = hive(&[(ext.as_str(), handler)]);
        assert_eq!(
            preview_handler_for(".txt", &reader(&classes)).as_deref(),
            Some(handler)
        );
        // Through the extension's ProgID.
        let progid = format!(r"Word.Document.12\ShellEx\{PREVIEW_HANDLER_SHELLEX}");
        let classes = hive(&[(".docx", "Word.Document.12"), (progid.as_str(), handler)]);
        assert_eq!(
            preview_handler_for(".DOCX", &reader(&classes)).as_deref(),
            Some(handler)
        );
        // Through SystemFileAssociations.
        let system = format!(r"SystemFileAssociations\.ttf\ShellEx\{PREVIEW_HANDLER_SHELLEX}");
        let classes = hive(&[(system.as_str(), handler)]);
        assert_eq!(
            preview_handler_for(".ttf", &reader(&classes)).as_deref(),
            Some(handler)
        );
        // Through the perceived type, where Windows registers its own TXT previewer.
        let perceived = format!(r"SystemFileAssociations\text\ShellEx\{PREVIEW_HANDLER_SHELLEX}");
        let classes = hive(&[
            (r".log|PerceivedType", "text"),
            (perceived.as_str(), handler),
        ]);
        assert_eq!(
            preview_handler_for(".log", &reader(&classes)).as_deref(),
            Some(handler)
        );
        // None registered, or something that isn't a CLSID: none.
        assert_eq!(preview_handler_for(".xyz", &reader(&hive(&[]))), None);
        let junk = hive(&[(ext.as_str(), r"C:\evil.dll")]);
        assert_eq!(preview_handler_for(".txt", &reader(&junk)), None);
        // A name that isn't an extension asks nothing.
        assert_eq!(preview_handler_for(r"..\x", &reader(&classes)), None);
    }

    #[test]
    fn finds_a_handler_registered_under_files_own_test_key() {
        // The same lookup against real registry keys: Files' test sandbox stands for the
        // classes root.
        let sandbox = files_win::test_sandbox("preview-handler");
        let handler = "{8d0b4d4e-1fd3-4e63-a3f2-7a0bdbb0c3d1}";
        let key = format!(r"{sandbox}\.files-test\ShellEx\{PREVIEW_HANDLER_SHELLEX}");
        files_win::hkcu_set(&key, "", &files_win::RegValue::string(handler)).unwrap();
        let read = |sub: &str, name: &str| {
            files_win::hkcu_get(&format!(r"{sandbox}\{sub}"), name)
                .ok()
                .flatten()
                .and_then(|v| v.as_text())
        };
        let found = preview_handler_for(".files-test", &read);
        let _ = files_win::hkcu_delete_tree(&sandbox);
        assert_eq!(found.as_deref(), Some(handler));
    }
}
