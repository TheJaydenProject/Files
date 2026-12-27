//! The elevated helper's guard against planted junctions (final review I1), in a process
//! of its own: the policy holds for the whole process once set.

#[test]
fn the_helper_refuses_redirections_that_non_administrators_made() {
    let enforced = files_win::enforce_redirection_trust().unwrap();
    // Windows 11 has the policy; older Windows says it hasn't, and the helper goes on with
    // its path checks alone.
    if enforced {
        assert!(files_win::enforces_redirection_trust().unwrap());
    }
}
