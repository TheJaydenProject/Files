//! "Open pictures in Files' viewer" (DESIGN Part II, Settings > Windows): Files offered to
//! Windows as a picture app (a ProgID, capabilities, Open with entries), so Default apps
//! can pick it. Windows lets only you choose the default; Files never sets it.

use std::io;
use std::path::Path;

use files_win::RegValue;

use crate::RegRoot;

/// The ProgID Files' picture associations point at.
pub const PICTURE_PROGID: &str = "Files.Picture";
/// The name Default apps lists Files under (`ms-settings:defaultapps?registeredAppUser=`).
pub const APP_NAME: &str = "Files";
const CLASSES: &str = r"Software\Classes";
const CAPABILITIES: &str = r"Software\TheJaydenProject\Files\Capabilities";
const REGISTERED: &str = r"Software\RegisteredApplications";

/// Offers Files for pictures with these extensions (no dot): opening one runs
/// `"<exe>" --viewer "%1"`.
pub fn register_picture_app(root: &RegRoot, exe: &Path, extensions: &[&str]) -> io::Result<()> {
    let progid = root.path(&format!(r"{CLASSES}\{PICTURE_PROGID}"));
    files_win::hkcu_set(&progid, "", &RegValue::string("Picture"))?;
    files_win::hkcu_set(
        &format!(r"{progid}\DefaultIcon"),
        "",
        &RegValue::string(&format!("\"{}\",0", exe.display())),
    )?;
    files_win::hkcu_set(
        &format!(r"{progid}\shell\open\command"),
        "",
        &RegValue::string(&format!("\"{}\" --viewer \"%1\"", exe.display())),
    )?;
    let capabilities = root.path(CAPABILITIES);
    files_win::hkcu_set(
        &capabilities,
        "ApplicationName",
        &RegValue::string(APP_NAME),
    )?;
    files_win::hkcu_set(
        &capabilities,
        "ApplicationDescription",
        &RegValue::string("A file manager for Windows, with a picture viewer."),
    )?;
    for ext in extensions {
        files_win::hkcu_set(
            &format!(r"{capabilities}\FileAssociations"),
            &format!(".{ext}"),
            &RegValue::string(PICTURE_PROGID),
        )?;
        files_win::hkcu_set(
            &root.path(&format!(r"{CLASSES}\.{ext}\OpenWithProgids")),
            PICTURE_PROGID,
            &RegValue::string(""),
        )?;
    }
    files_win::hkcu_set(
        &root.path(REGISTERED),
        APP_NAME,
        &RegValue::string(CAPABILITIES),
    )
}

/// Takes the offer back: the ProgID, the capabilities, and the Open with entries.
pub fn unregister_picture_app(root: &RegRoot, extensions: &[&str]) -> io::Result<()> {
    files_win::hkcu_delete_value(&root.path(REGISTERED), APP_NAME)?;
    for ext in extensions {
        let open_with = root.path(&format!(r"{CLASSES}\.{ext}\OpenWithProgids"));
        files_win::hkcu_delete_value(&open_with, PICTURE_PROGID)?;
        files_win::hkcu_delete_key_if_empty(&open_with)?;
    }
    files_win::hkcu_delete_tree(&root.path(CAPABILITIES))?;
    files_win::hkcu_delete_tree(&root.path(&format!(r"{CLASSES}\{PICTURE_PROGID}")))
}

/// The ProgID Files' PDF offer points at.
pub const PDF_PROGID: &str = "Files.Pdf";

/// "Offer Files for PDFs": Files in Open with for PDFs, and among the kinds Default apps
/// can give it; opening one runs `"<exe>" --pdf "%1"`. Windows lets only you choose the
/// default; Files never sets it.
pub fn register_pdf_app(root: &RegRoot, exe: &Path) -> io::Result<()> {
    let progid = root.path(&format!(r"{CLASSES}\{PDF_PROGID}"));
    files_win::hkcu_set(&progid, "", &RegValue::string("PDF"))?;
    files_win::hkcu_set(
        &format!(r"{progid}\DefaultIcon"),
        "",
        &RegValue::string(&format!("\"{}\",0", exe.display())),
    )?;
    files_win::hkcu_set(
        &format!(r"{progid}\shell\open\command"),
        "",
        &RegValue::string(&format!("\"{}\" --pdf \"%1\"", exe.display())),
    )?;
    let capabilities = root.path(CAPABILITIES);
    files_win::hkcu_set(
        &capabilities,
        "ApplicationName",
        &RegValue::string(APP_NAME),
    )?;
    files_win::hkcu_set(
        &format!(r"{capabilities}\FileAssociations"),
        ".pdf",
        &RegValue::string(PDF_PROGID),
    )?;
    files_win::hkcu_set(
        &root.path(&format!(r"{CLASSES}\.pdf\OpenWithProgids")),
        PDF_PROGID,
        &RegValue::string(""),
    )?;
    files_win::hkcu_set(
        &root.path(REGISTERED),
        APP_NAME,
        &RegValue::string(CAPABILITIES),
    )
}

/// Takes the PDF offer back: its ProgID, its Open with entry and its association; the
/// picture offer, if any, stays.
pub fn unregister_pdf_app(root: &RegRoot) -> io::Result<()> {
    let open_with = root.path(&format!(r"{CLASSES}\.pdf\OpenWithProgids"));
    files_win::hkcu_delete_value(&open_with, PDF_PROGID)?;
    files_win::hkcu_delete_key_if_empty(&open_with)?;
    files_win::hkcu_delete_value(
        &root.path(&format!(r"{CAPABILITIES}\FileAssociations")),
        ".pdf",
    )?;
    files_win::hkcu_delete_tree(&root.path(&format!(r"{CLASSES}\{PDF_PROGID}")))
}

/// Whether Files is offered for PDFs now.
pub fn pdf_app_registered(root: &RegRoot) -> bool {
    files_win::hkcu_get(
        &root.path(&format!(r"{CLASSES}\.pdf\OpenWithProgids")),
        PDF_PROGID,
    )
    .ok()
    .flatten()
    .is_some()
}

/// Whether Windows is offered Files for pictures now.
pub fn picture_app_registered(root: &RegRoot) -> bool {
    files_win::hkcu_get(&root.path(REGISTERED), APP_NAME)
        .ok()
        .flatten()
        .and_then(|v| v.as_text())
        .is_some_and(|key| key == CAPABILITIES)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sandbox(RegRoot);

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = self.0.remove_sandbox();
        }
    }

    fn text(root: &RegRoot, key: &str, name: &str) -> Option<String> {
        files_win::hkcu_get(&root.path(key), name)
            .unwrap()
            .and_then(|v| v.as_text())
    }

    #[test]
    fn files_is_offered_for_pdfs_and_taken_back() {
        let sandbox = Sandbox(RegRoot::sandbox(&format!("pdf-app-{}", std::process::id())));
        let root = &sandbox.0;
        let exe = Path::new(r"C:\Users\me\AppData\Local\Files\files.exe");
        assert!(!pdf_app_registered(root));
        register_pdf_app(root, exe).unwrap();
        assert!(pdf_app_registered(root));
        assert_eq!(
            text(root, r"Software\Classes\Files.Pdf\shell\open\command", "").as_deref(),
            Some(r#""C:\Users\me\AppData\Local\Files\files.exe" --pdf "%1""#)
        );
        // In Open with, and among the kinds Default apps can give Files.
        assert_eq!(
            text(root, r"Software\Classes\.pdf\OpenWithProgids", "Files.Pdf").as_deref(),
            Some("")
        );
        assert_eq!(
            text(
                root,
                r"Software\TheJaydenProject\Files\Capabilities\FileAssociations",
                ".pdf"
            )
            .as_deref(),
            Some("Files.Pdf")
        );
        unregister_pdf_app(root).unwrap();
        assert!(!pdf_app_registered(root));
        assert_eq!(
            text(root, r"Software\Classes\.pdf\OpenWithProgids", "Files.Pdf"),
            None
        );
        assert_eq!(
            text(root, r"Software\Classes\Files.Pdf\shell\open\command", ""),
            None
        );
    }

    #[test]
    fn files_is_offered_for_pictures_and_taken_back() {
        let sandbox = Sandbox(RegRoot::sandbox(&format!(
            "picture-app-{}",
            std::process::id()
        )));
        let root = &sandbox.0;
        let exe = Path::new(r"C:\Users\me\AppData\Local\Files\files.exe");
        assert!(!picture_app_registered(root));
        register_picture_app(root, exe, &["png", "heic"]).unwrap();
        assert!(picture_app_registered(root));
        assert_eq!(
            text(
                root,
                r"Software\Classes\Files.Picture\shell\open\command",
                ""
            )
            .as_deref(),
            Some(r#""C:\Users\me\AppData\Local\Files\files.exe" --viewer "%1""#)
        );
        assert_eq!(
            text(
                root,
                r"Software\TheJaydenProject\Files\Capabilities\FileAssociations",
                ".heic"
            )
            .as_deref(),
            Some("Files.Picture")
        );
        assert_eq!(
            text(root, r"Software\RegisteredApplications", "Files").as_deref(),
            Some(r"Software\TheJaydenProject\Files\Capabilities")
        );
        assert_eq!(
            text(
                root,
                r"Software\Classes\.png\OpenWithProgids",
                "Files.Picture"
            )
            .as_deref(),
            Some("")
        );
        unregister_picture_app(root, &["png", "heic"]).unwrap();
        assert!(!picture_app_registered(root));
        assert_eq!(
            text(
                root,
                r"Software\Classes\.png\OpenWithProgids",
                "Files.Picture"
            ),
            None
        );
        assert_eq!(
            text(root, r"Software\RegisteredApplications", "Files"),
            None
        );
    }
}
