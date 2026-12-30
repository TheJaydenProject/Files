//! The tray's menu (DESIGN Part II, Link): Files' own choices, and Link's, which follow
//! what main last told the helper (`settings.push {link}`). Link runs in main, so with
//! Files closed the tray only says server mode is off; Keep awake is the helper's own and
//! works either way.

use files_win::TrayEntry;

use crate::link::TrayItem;
use crate::messages::LinkTray;

/// What the tray's menu shows now.
#[derive(Debug, Clone, Copy)]
pub struct TrayView<'a> {
    pub link: &'a LinkTray,
    /// A main is connected: Link's choices are its to carry out.
    pub has_main: bool,
    /// The tray's Keep awake is on.
    pub awake: bool,
    /// This Windows can blank its screens (10 2004 and later).
    pub can_blank: bool,
}

/// What a pick in the tray's menu does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayChoice {
    /// Main's to carry out.
    Main(TrayItem),
    /// The helper's own Keep awake, turned on or off.
    KeepAwake(bool),
}

const CONNECT: &str = "connect:";
const KEEP_AWAKE_ON: &str = "keep-awake-on";
const KEEP_AWAKE_OFF: &str = "keep-awake-off";

/// A line that can't be picked: a state, or a heading.
fn note(text: &str) -> TrayEntry {
    TrayEntry::Item {
        key: String::new(),
        text: text.to_owned(),
        checked: false,
        greyed: true,
    }
}

fn choice(key: &str, text: &str, checked: bool) -> TrayEntry {
    TrayEntry::Item {
        key: key.to_owned(),
        text: text.to_owned(),
        checked,
        greyed: false,
    }
}

/// The tray's menu, in Part II's order.
pub fn tray_menu(view: &TrayView<'_>) -> Vec<TrayEntry> {
    let link = view.link;
    let mut menu = vec![
        TrayEntry::item(TrayItem::Show.name(), "Show Files"),
        TrayEntry::item(TrayItem::NewWindow.name(), "New window"),
        TrayEntry::Separator,
    ];
    if view.has_main {
        menu.push(if link.viewer.is_some() {
            TrayEntry::item(TrayItem::Disconnect.name(), "Disconnect")
        } else {
            note("Disconnect")
        });
        menu.push(if link.serve {
            TrayEntry::item(TrayItem::ServeOff.name(), "Server mode: on")
        } else {
            TrayEntry::item(TrayItem::ServeOn.name(), "Server mode: off")
        });
        menu.push(TrayEntry::Sub {
            text: "Connect to".to_owned(),
            entries: connect_entries(link),
        });
    } else {
        menu.push(note("Server mode: off (Files is not running)"));
    }
    let lasts = match link.awake_hours {
        0 => "Until turned off".to_owned(),
        1 => "For 1 hour".to_owned(),
        hours => format!("For {hours} hours"),
    };
    menu.push(TrayEntry::Sub {
        text: "Keep awake".to_owned(),
        entries: vec![
            choice(KEEP_AWAKE_OFF, "Off", !view.awake),
            choice(KEEP_AWAKE_ON, &lasts, view.awake),
        ],
    });
    if view.has_main {
        menu.push(if !view.can_blank {
            note("Blank this PC's screen (needs Windows 10 2004)")
        } else if link.blank {
            choice(TrayItem::BlankOff.name(), "Blank this PC's screen", true)
        } else {
            choice(TrayItem::BlankOn.name(), "Blank this PC's screen", false)
        });
        menu.push(TrayEntry::item(
            TrayItem::LinkSettings.name(),
            "Link settings…",
        ));
    }
    menu.push(TrayEntry::Separator);
    menu.push(TrayEntry::item(TrayItem::Exit.name(), "Exit Files"));
    menu
}

/// "Connect to": the saved PCs, the others waiting at the relay, and Add a remote PC….
fn connect_entries(link: &LinkTray) -> Vec<TrayEntry> {
    let mut entries: Vec<TrayEntry> = link
        .remotes
        .iter()
        .map(|pc| TrayEntry::item(&format!("{CONNECT}{}", pc.id), &pc.name))
        .collect();
    if entries.is_empty() {
        entries.push(note("No remote PCs yet"));
    }
    let strangers: Vec<&String> = link
        .online
        .iter()
        .filter(|id| !link.remotes.iter().any(|pc| &pc.id == *id))
        .collect();
    if !strangers.is_empty() {
        entries.push(TrayEntry::Separator);
        entries.push(note("Online at the relay"));
        entries.extend(
            strangers
                .into_iter()
                .map(|id| TrayEntry::item(&format!("{CONNECT}{id}"), id)),
        );
    }
    entries.push(TrayEntry::Separator);
    entries.push(TrayEntry::item(
        TrayItem::AddRemote.name(),
        "Add a remote PC…",
    ));
    entries
}

/// What the menu entry keyed `key` does; None for a key no entry has.
pub fn tray_choice(key: &str) -> Option<TrayChoice> {
    if let Some(id) = key.strip_prefix(CONNECT) {
        return (!id.is_empty()).then(|| TrayChoice::Main(TrayItem::Connect(id.to_owned())));
    }
    match key {
        KEEP_AWAKE_ON => Some(TrayChoice::KeepAwake(true)),
        KEEP_AWAKE_OFF => Some(TrayChoice::KeepAwake(false)),
        _ => TrayItem::named(key).map(TrayChoice::Main),
    }
}

#[cfg(test)]
mod tests {
    use files_win::TrayEntry;

    use super::*;
    use crate::link::TrayItem;
    use crate::messages::{LinkTray, RemotePc};

    fn greyed(text: &str) -> TrayEntry {
        TrayEntry::Item {
            key: String::new(),
            text: text.into(),
            checked: false,
            greyed: true,
        }
    }

    fn checked(key: &str, text: &str, is_checked: bool) -> TrayEntry {
        TrayEntry::Item {
            key: key.into(),
            text: text.into(),
            checked: is_checked,
            greyed: false,
        }
    }

    const STUDY: &str = "abcd2345efgh6789";
    const STRANGER: &str = "zzzz2345efgh6789";

    #[test]
    fn with_files_closed_the_tray_says_server_mode_is_off() {
        let link = LinkTray::default();
        let view = TrayView {
            link: &link,
            has_main: false,
            awake: false,
            can_blank: true,
        };
        assert_eq!(
            tray_menu(&view),
            [
                TrayEntry::item("show", "Show Files"),
                TrayEntry::item("new-window", "New window"),
                TrayEntry::Separator,
                greyed("Server mode: off (Files is not running)"),
                TrayEntry::Sub {
                    text: "Keep awake".into(),
                    entries: vec![
                        checked("keep-awake-off", "Off", true),
                        checked("keep-awake-on", "Until turned off", false),
                    ],
                },
                TrayEntry::Separator,
                TrayEntry::item("exit", "Exit Files"),
            ]
        );
    }

    #[test]
    fn the_tray_follows_link_while_files_runs() {
        let link = LinkTray {
            serve: true,
            viewer: Some("laptop".into()),
            remotes: vec![RemotePc {
                name: "Study".into(),
                id: STUDY.into(),
            }],
            online: vec![STUDY.into(), STRANGER.into()],
            blank: true,
            awake_hours: 3,
            awake_with_server: false,
        };
        let view = TrayView {
            link: &link,
            has_main: true,
            awake: true,
            can_blank: false,
        };
        assert_eq!(
            tray_menu(&view),
            [
                TrayEntry::item("show", "Show Files"),
                TrayEntry::item("new-window", "New window"),
                TrayEntry::Separator,
                TrayEntry::item("disconnect", "Disconnect"),
                TrayEntry::item("serve-off", "Server mode: on"),
                TrayEntry::Sub {
                    text: "Connect to".into(),
                    entries: vec![
                        TrayEntry::item(&format!("connect:{STUDY}"), "Study"),
                        // A PC saved already shows once, by its name.
                        TrayEntry::Separator,
                        greyed("Online at the relay"),
                        TrayEntry::item(&format!("connect:{STRANGER}"), STRANGER),
                        TrayEntry::Separator,
                        TrayEntry::item("add-remote", "Add a remote PC…"),
                    ],
                },
                TrayEntry::Sub {
                    text: "Keep awake".into(),
                    entries: vec![
                        checked("keep-awake-off", "Off", false),
                        checked("keep-awake-on", "For 3 hours", true),
                    ],
                },
                greyed("Blank this PC's screen (needs Windows 10 2004)"),
                TrayEntry::item("link-settings", "Link settings…"),
                TrayEntry::Separator,
                TrayEntry::item("exit", "Exit Files"),
            ]
        );
    }

    #[test]
    fn with_no_remote_pcs_the_tray_says_so() {
        let link = LinkTray {
            awake_hours: 1,
            ..LinkTray::default()
        };
        let view = TrayView {
            link: &link,
            has_main: true,
            awake: false,
            can_blank: true,
        };
        let menu = tray_menu(&view);
        assert_eq!(menu[3], greyed("Disconnect"), "no one is viewing this PC");
        assert_eq!(menu[4], TrayEntry::item("serve-on", "Server mode: off"));
        assert_eq!(
            menu[5],
            TrayEntry::Sub {
                text: "Connect to".into(),
                entries: vec![
                    greyed("No remote PCs yet"),
                    TrayEntry::Separator,
                    TrayEntry::item("add-remote", "Add a remote PC…"),
                ],
            }
        );
        assert_eq!(
            menu[6],
            TrayEntry::Sub {
                text: "Keep awake".into(),
                entries: vec![
                    checked("keep-awake-off", "Off", true),
                    checked("keep-awake-on", "For 1 hour", false),
                ],
            }
        );
        assert_eq!(
            menu[7],
            checked("blank-on", "Blank this PC's screen", false)
        );
    }

    #[test]
    fn each_tray_choice_reads_back_from_its_key() {
        assert_eq!(
            tray_choice(&format!("connect:{STUDY}")),
            Some(TrayChoice::Main(TrayItem::Connect(STUDY.into())))
        );
        assert_eq!(
            tray_choice("keep-awake-on"),
            Some(TrayChoice::KeepAwake(true))
        );
        assert_eq!(
            tray_choice("keep-awake-off"),
            Some(TrayChoice::KeepAwake(false))
        );
        for (key, item) in [
            ("show", TrayItem::Show),
            ("new-window", TrayItem::NewWindow),
            ("exit", TrayItem::Exit),
            ("disconnect", TrayItem::Disconnect),
            ("serve-on", TrayItem::ServeOn),
            ("serve-off", TrayItem::ServeOff),
            ("add-remote", TrayItem::AddRemote),
            ("blank-on", TrayItem::BlankOn),
            ("blank-off", TrayItem::BlankOff),
            ("link-settings", TrayItem::LinkSettings),
        ] {
            assert_eq!(tray_choice(key), Some(TrayChoice::Main(item)), "{key}");
        }
        assert_eq!(tray_choice("connect:"), None);
        assert_eq!(tray_choice("win-e"), None, "Win+E is a key, not a choice");
        assert_eq!(tray_choice("format-c"), None);
    }
}
