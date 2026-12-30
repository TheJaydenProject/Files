use serde::{Deserialize, Serialize};

/// What a listing sorts by. Here rather than in `files-vfs` because `state.toml` keeps it
/// for every tab (DESIGN 8.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SortField {
    #[default]
    Name,
    Size,
    Modified,
    Created,
    Accessed,
    /// The part after the last dot, ignoring case; no extension first.
    Extension,
    /// The type's name, as the Type column shows it.
    Type,
    /// A search result's folder, ignoring case (the Folder column).
    Folder,
    /// The Books shelf's columns (Part II: they sort by header): the title and authors
    /// the book names, ignoring case, how far it's read, and its server.
    Title,
    Author,
    Progress,
    Server,
}
