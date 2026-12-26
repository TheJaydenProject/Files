//! One pane tab: where it points, its listing, and its back/forward history.

use files_core::Address;

use crate::listing::{Listing, SortSpec};

pub struct PaneSession {
    pub address: Address,
    pub listing: Listing,
    /// Every place visited; `at` is the current one.
    history: Vec<Address>,
    at: usize,
    /// The folder to put the cursor on once the new listing arrives.
    select_name: Option<String>,
}

impl PaneSession {
    pub fn new(address: Address, sort: SortSpec) -> PaneSession {
        PaneSession {
            history: vec![address.clone()],
            address,
            listing: Listing::new(sort),
            at: 0,
            select_name: None,
        }
    }

    /// Drops forward history and starts a fresh listing with the same sort, no filter.
    /// The folder you are in reads again without a step of its own, as in Explorer.
    pub fn navigate(&mut self, to: Address) {
        if to != self.address {
            self.history.truncate(self.at + 1);
            self.history.push(to.clone());
            self.at = self.history.len() - 1;
        }
        self.go(to);
    }

    pub fn back(&mut self) -> Option<Address> {
        self.at = self.at.checked_sub(1)?;
        Some(self.go(self.history[self.at].clone()))
    }

    pub fn forward(&mut self) -> Option<Address> {
        let next = self.history.get(self.at + 1)?.clone();
        self.at += 1;
        Some(self.go(next))
    }

    /// Goes to the parent and remembers the child's name, so the cursor lands on the
    /// folder you came from, as in Explorer.
    pub fn up(&mut self) -> Option<Address> {
        let parent = self.address.parent()?;
        let child = self.address.file_name();
        self.navigate(parent.clone());
        self.select_name = child;
        Some(parent)
    }

    pub fn take_select_name(&mut self) -> Option<String> {
        self.select_name.take()
    }

    pub fn can_back(&self) -> bool {
        self.at > 0
    }

    pub fn can_forward(&self) -> bool {
        self.at + 1 < self.history.len()
    }

    fn go(&mut self, to: Address) -> Address {
        self.address = to.clone();
        let (show_hidden, show_system) = self.listing.visibility();
        self.listing = Listing::starting_at(self.listing.sort(), self.listing.version() + 1);
        self.listing.set_visibility(show_hidden, show_system);
        self.select_name = None;
        to
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Address {
        Address::parse(s).unwrap()
    }

    #[test]
    fn back_and_forward_walk_history() {
        let mut p = PaneSession::new(a(r"C:\a"), SortSpec::default());
        p.navigate(a(r"C:\b"));
        p.navigate(a(r"C:\c"));
        assert_eq!(p.back(), Some(a(r"C:\b")));
        assert_eq!(p.back(), Some(a(r"C:\a")));
        assert_eq!(p.forward(), Some(a(r"C:\b")));
        p.navigate(a(r"C:\d"));
        assert!(!p.can_forward());
    }

    #[test]
    fn opening_the_folder_you_are_in_adds_no_step() {
        let mut p = PaneSession::new(a(r"C:\a"), SortSpec::default());
        p.navigate(a(r"C:\a"));
        assert!(!p.can_back());
        p.navigate(a(r"C:\b"));
        p.navigate(a(r"C:\b"));
        assert_eq!(p.back(), Some(a(r"C:\a")));
        assert!(!p.can_back());
    }

    #[test]
    fn navigating_keeps_what_is_shown() {
        let mut p = PaneSession::new(a(r"C:\a"), SortSpec::default());
        p.listing.set_visibility(false, true);
        p.navigate(a(r"C:\b"));
        assert_eq!(p.listing.visibility(), (false, true));
        p.back();
        assert_eq!(p.listing.visibility(), (false, true));
    }

    #[test]
    fn up_remembers_the_child_to_select() {
        let mut p = PaneSession::new(a(r"C:\a\b"), SortSpec::default());
        assert_eq!(p.up().unwrap().display(), r"C:\a");
        assert_eq!(p.take_select_name().as_deref(), Some("b"));
        let mut root = PaneSession::new(a(r"C:\"), SortSpec::default());
        assert_eq!(root.up(), Some(Address::Pc), "a drive goes up to This PC");
        assert_eq!(root.up(), None, "This PC is the top");
    }

    #[test]
    fn versions_keep_rising_across_navigation() {
        // The UI drops answers older than the newest version it has seen; a fresh listing
        // starting again at 0 would make a late answer for the old folder look newer.
        let mut p = PaneSession::new(a(r"C:\a"), SortSpec::default());
        p.listing.set_filter("x");
        let before = p.listing.version();
        p.navigate(a(r"C:\b"));
        let after_navigate = p.listing.version();
        p.back();
        assert!(before < after_navigate && after_navigate < p.listing.version());
    }

    #[test]
    fn navigating_keeps_the_sort_and_drops_the_filter() {
        let sort = SortSpec {
            field: crate::SortField::Size,
            descending: true,
            folders_first: false,
        };
        let mut p = PaneSession::new(a(r"C:\a"), SortSpec::default());
        p.listing.set_sort(sort);
        p.listing.set_filter("x");
        p.navigate(a(r"C:\b"));
        assert_eq!(p.listing.sort(), sort);
        assert_eq!(p.listing.filter(), "");
    }
}
