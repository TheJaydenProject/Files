//! What a session does to this PC's own screen and input (DESIGN 7.9, `blank.while_viewing`,
//! `blank.ignore_input`). The app carries it out with files_win's BlankScreens and
//! InputBlock while a session runs; the viewer hears of it (`Message::Blank`).

/// What a session does to this PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlankPlan {
    /// Black windows over every monitor, left out of the viewer's picture.
    pub blank: bool,
    /// This PC's own keyboard and mouse are ignored.
    pub ignore_input: bool,
}

/// The settings as a session carries them out: "Also ignore this PC's keyboard and mouse"
/// goes with blanking only, and nothing is blanked on a Windows before 10 2004, where the
/// viewer would see black too.
pub fn blank_plan(while_viewing: bool, ignore_input: bool, can_blank: bool) -> BlankPlan {
    let blank = while_viewing && can_blank;
    BlankPlan {
        blank,
        ignore_input: blank && ignore_input,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_policy_follows_the_settings() {
        let plan = |while_viewing, ignore_input, can_blank| {
            let BlankPlan {
                blank,
                ignore_input,
            } = blank_plan(while_viewing, ignore_input, can_blank);
            (blank, ignore_input)
        };
        assert_eq!(plan(false, false, true), (false, false));
        assert_eq!(plan(true, false, true), (true, false));
        assert_eq!(plan(true, true, true), (true, true));
        // "Also ignore this PC's keyboard and mouse" goes with blanking only.
        assert_eq!(plan(false, true, true), (false, false));
        // Before Windows 10 2004 the viewer would see black too: nothing is blanked.
        assert_eq!(plan(true, true, false), (false, false));
    }
}
