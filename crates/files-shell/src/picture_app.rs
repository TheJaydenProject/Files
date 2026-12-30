//! "Offer Files for pictures" and "Offer Files for PDFs" (DESIGN Part II, Settings >
//! Windows): Files offered to Windows as a picture app and a PDF app (ProgIDs,
//! capabilities, Open with entries), so Default apps can pick it. Windows lets only you
//! choose the default; Files never sets it. Each offer keeps to its own entries.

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

/// Takes the picture offer back: its ProgID, its Open with entries and its kinds among
/// the capabilities; the PDF offer, if any, stays (final review I7).
pub fn unregister_picture_app(root: &RegRoot, extensions: &[&str]) -> io::Result<()> {
    let associations = root.path(&format!(r"{CAPABILITIES}\FileAssociations"));
    for ext in extensions {
        let open_with = root.path(&format!(r"{CLASSES}\.{ext}\OpenWithProgids"));
        files_win::hkcu_delete_value(&open_with, PICTURE_PROGID)?;
        files_win::hkcu_delete_key_if_empty(&open_with)?;
        files_win::hkcu_delete_value(&associations, &format!(".{ext}"))?;
    }
    files_win::hkcu_delete_value(&root.path(CAPABILITIES), "ApplicationDescription")?;
    files_win::hkcu_delete_tree(&root.path(&format!(r"{CLASSES}\{PICTURE_PROGID}")))?;
    forget_app_if_unoffered(root)
}

/// Takes Files out of Default apps once neither offer is left: its capabilities name no
/// kind any more.
fn forget_app_if_unoffered(root: &RegRoot) -> io::Result<()> {
    let associations = root.path(&format!(r"{CAPABILITIES}\FileAssociations"));
    files_win::hkcu_delete_key_if_empty(&associations)?;
    if files_win::hkcu_key_exists(&associations) {
        return Ok(());
    }
    files_win::hkcu_delete_value(&root.path(REGISTERED), APP_NAME)?;
    files_win::hkcu_delete_tree(&root.path(CAPABILITIES))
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
/// picture offer, if any, stays, and with neither left Files leaves Default apps.
pub fn unregister_pdf_app(root: &RegRoot) -> io::Result<()> {
    let open_with = root.path(&format!(r"{CLASSES}\.pdf\OpenWithProgids"));
    files_win::hkcu_delete_value(&open_with, PDF_PROGID)?;
    files_win::hkcu_delete_key_if_empty(&open_with)?;
    files_win::hkcu_delete_value(
        &root.path(&format!(r"{CAPABILITIES}\FileAssociations")),
        ".pdf",
    )?;
    files_win::hkcu_delete_tree(&root.path(&format!(r"{CLASSES}\{PDF_PROGID}")))?;
    forget_app_if_unoffered(root)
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

/// Whether Windows is offered Files for pictures now: the picture offer's own ProgID,
/// not the registration both offers share.
pub fn picture_app_registered(root: &RegRoot) -> bool {
    files_win::hkcu_get(
        &root.path(&format!(r"{CLASSES}\{PICTURE_PROGID}\shell\open\command")),
        "",
    )
    .ok()
    .flatten()
    .is_some()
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

    /// Whether Files is listed in Default apps, with any kind to offer.
    fn listed(root: &RegRoot) -> bool {
        text(root, r"Software\RegisteredApplications", "Files").is_some()
            && files_win::hkcu_key_exists(
                &root.path(r"Software\TheJaydenProject\Files\Capabilities\FileAssociations"),
            )
    }

    #[test]
    fn the_picture_and_pdf_offers_keep_to_their_own_in_every_order() {
        let exe = Path::new(r"C:\Users\me\AppData\Local\Files\files.exe");
        let pictures = ["png", "jpg"];
        type Step = fn(&RegRoot, &Path, &[&str]);
        let picture_on: Step = |root, exe, exts| register_picture_app(root, exe, exts).unwrap();
        let picture_off: Step = |root, _, exts| unregister_picture_app(root, exts).unwrap();
        let pdf_on: Step = |root, exe, _| register_pdf_app(root, exe).unwrap();
        let pdf_off: Step = |root, _, _| unregister_pdf_app(root).unwrap();
        // Each order of turning both on and then both off, with the state after each step:
        // (pictures offered, PDFs offered).
        let orders: [[(Step, bool, bool); 4]; 4] = [
            [
                (picture_on, true, false),
                (pdf_on, true, true),
                (picture_off, false, true),
                (pdf_off, false, false),
            ],
            [
                (picture_on, true, false),
                (pdf_on, true, true),
                (pdf_off, true, false),
                (picture_off, false, false),
            ],
            [
                (pdf_on, false, true),
                (picture_on, true, true),
                (picture_off, false, true),
                (pdf_off, false, false),
            ],
            [
                (pdf_on, false, true),
                (picture_on, true, true),
                (pdf_off, true, false),
                (picture_off, false, false),
            ],
        ];
        for (n, order) in orders.iter().enumerate() {
            let sandbox = Sandbox(RegRoot::sandbox(&format!(
                "both-offers-{n}-{}",
                std::process::id()
            )));
            let root = &sandbox.0;
            for (step, (act, has_pictures, has_pdfs)) in order.iter().enumerate() {
                act(root, exe, &pictures);
                assert_eq!(
                    picture_app_registered(root),
                    *has_pictures,
                    "order {n} step {step}"
                );
                assert_eq!(pdf_app_registered(root), *has_pdfs, "order {n} step {step}");
                // Listed in Default apps exactly while an offer is left, and its kinds
                // are only the offers' own.
                assert_eq!(
                    listed(root),
                    *has_pictures || *has_pdfs,
                    "order {n} step {step}"
                );
                let kind = |ext: &str| {
                    text(
                        root,
                        r"Software\TheJaydenProject\Files\Capabilities\FileAssociations",
                        ext,
                    )
                };
                assert_eq!(kind(".pdf").is_some(), *has_pdfs, "order {n} step {step}");
                assert_eq!(
                    kind(".png").is_some(),
                    *has_pictures,
                    "order {n} step {step}"
                );
            }
            assert!(
                !files_win::hkcu_key_exists(&root.path(CAPABILITIES)),
                "order {n}: nothing of the offers left"
            );
        }
    }
}
