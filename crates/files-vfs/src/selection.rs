//! Which entries of a listing are selected (DESIGN 8.6, D-13).

use std::collections::HashSet;

use crate::EntryId;

/// A set of entry ids, or every entry except a set, so Select All on a million rows is
/// one step; or, until something is chosen, the row under the cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Selection {
    /// Nothing chosen: the row under the cursor is the selection, as in Explorer, where
    /// moving the cursor selects that row alone. Only the window knows the cursor.
    #[default]
    FollowsCursor,
    Some(HashSet<EntryId>),
    AllExcept(HashSet<EntryId>),
}

impl Selection {
    pub fn all() -> Selection {
        Selection::AllExcept(HashSet::new())
    }

    pub fn none() -> Selection {
        Selection::Some(HashSet::new())
    }

    pub fn is_following(&self) -> bool {
        matches!(self, Selection::FollowsCursor)
    }

    /// Whether `id` was chosen; false for every entry while the selection follows the
    /// cursor.
    pub fn contains(&self, id: EntryId) -> bool {
        match self {
            Selection::FollowsCursor => false,
            Selection::Some(ids) => ids.contains(&id),
            Selection::AllExcept(ids) => !ids.contains(&id),
        }
    }

    /// Stops following the cursor, keeping the entry under it (`cursor`) chosen.
    pub fn fix(&mut self, cursor: Option<EntryId>) {
        if self.is_following() {
            *self = Selection::Some(cursor.into_iter().collect());
        }
    }

    /// Puts `id` in or out; `cursor` is chosen first when the selection followed it.
    pub fn toggle(&mut self, id: EntryId, cursor: Option<EntryId>) {
        self.fix(cursor);
        if let Selection::Some(ids) | Selection::AllExcept(ids) = self
            && !ids.remove(&id)
        {
            ids.insert(id);
        }
    }

    /// Swaps chosen and not chosen over every entry; following the cursor stays as it is.
    pub fn swap(&mut self) {
        *self = match std::mem::take(self) {
            Selection::Some(ids) => Selection::AllExcept(ids),
            Selection::AllExcept(ids) => Selection::Some(ids),
            Selection::FollowsCursor => Selection::FollowsCursor,
        };
    }

    /// How many of `total` entries are chosen, the ids being among them; following the
    /// cursor, its one row.
    pub fn count(&self, total: usize) -> usize {
        match self {
            Selection::FollowsCursor => total.min(1),
            Selection::Some(ids) => ids.len(),
            Selection::AllExcept(ids) => total.saturating_sub(ids.len()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_except_counts_the_rest() {
        let mut s = Selection::all();
        assert_eq!(s.count(5), 5);
        s.toggle(EntryId(1), None);
        assert_eq!(s.count(5), 4);
        assert!(!s.contains(EntryId(1)));
        assert!(s.contains(EntryId(2)));
    }

    #[test]
    fn toggling_while_following_keeps_the_cursor_entry() {
        let mut s = Selection::FollowsCursor;
        s.toggle(EntryId(2), Some(EntryId(1)));
        assert_eq!(s, Selection::Some([EntryId(1), EntryId(2)].into()));
        s.swap();
        assert_eq!(s, Selection::AllExcept([EntryId(1), EntryId(2)].into()));
    }
}
