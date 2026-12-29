//! The names Windows won't take (DESIGN Part II: copying names Windows forbids is caught
//! up front, saying which rule broke).

/// Why Windows won't take a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    /// CON, PRN, AUX, NUL, CONIN$, CONOUT$, and COM or LPT with 1 to 9 or ¹ ² ³, in any
    /// case and with any extension.
    ReservedDevice,
    TrailingDotOrSpace,
    ControlCharacter,
    ForbiddenCharacter(char),
}

pub(crate) const FORBIDDEN: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// What, if anything, stops Windows from taking `name` for a file or folder.
pub fn name_problem(name: &str) -> Option<NameProblem> {
    if name.is_empty() {
        return Some(NameProblem::Empty);
    }
    // Windows refuses U+0000 to U+001F, not the wider set char::is_control means.
    if name.chars().any(|c| c < ' ') {
        return Some(NameProblem::ControlCharacter);
    }
    if let Some(c) = name.chars().find(|c| FORBIDDEN.contains(c)) {
        return Some(NameProblem::ForbiddenCharacter(c));
    }
    if name.ends_with(['.', ' ']) {
        return Some(NameProblem::TrailingDotOrSpace);
    }
    if is_device_name(name) {
        return Some(NameProblem::ReservedDevice);
    }
    None
}

/// Windows looks past the extension and the spaces before it: "nul.txt" is NUL too.
pub(crate) fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let stem = stem.to_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) {
        return true;
    }
    let Some(digit) = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
    else {
        return false;
    };
    let mut digit = digit.chars();
    matches!((digit.next(), digit.next()), (Some(d), None) if "123456789¹²³".contains(d))
}

impl NameProblem {
    /// One sentence naming the rule `name` breaks.
    pub fn explain(self, name: &str) -> String {
        match self {
            Self::Empty => "A name can't be empty.".to_owned(),
            Self::ReservedDevice => format!("Windows keeps “{name}” as a device name."),
            Self::TrailingDotOrSpace => {
                format!("“{name}” ends with a dot or a space, which Windows doesn't allow.")
            }
            Self::ControlCharacter => {
                format!("“{name}” holds a control character, which Windows doesn't allow.")
            }
            Self::ForbiddenCharacter(c) => {
                format!("“{name}” holds “{c}”, which Windows doesn't allow in a name.")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbidden_names_are_refused_up_front() {
        assert_eq!(name_problem("con.txt"), Some(NameProblem::ReservedDevice));
        assert_eq!(
            name_problem("a:b"),
            Some(NameProblem::ForbiddenCharacter(':'))
        );
        assert_eq!(name_problem("x."), Some(NameProblem::TrailingDotOrSpace));
    }

    #[test]
    fn every_device_name_is_reserved_in_any_case_with_or_without_an_extension() {
        let mut names: Vec<String> = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
            .map(String::from)
            .to_vec();
        for port in ["COM", "LPT"] {
            for digit in "123456789¹²³".chars() {
                names.push(format!("{port}{digit}"));
            }
        }
        for name in names {
            for spelled in [
                name.clone(),
                name.to_lowercase(),
                format!("{name}.txt"),
                format!("{name}.tar.gz"),
            ] {
                assert_eq!(
                    name_problem(&spelled),
                    Some(NameProblem::ReservedDevice),
                    "{spelled}"
                );
            }
        }
    }

    #[test]
    fn names_that_only_contain_a_device_name_are_fine() {
        for name in [
            "console.txt",
            "com10",
            "lpt0",
            "auxiliary",
            "nul_x",
            "a.con",
        ] {
            assert_eq!(name_problem(name), None, "{name}");
        }
    }

    #[test]
    fn characters_windows_keeps_are_refused() {
        for c in ['<', '>', ':', '"', '/', '\\', '|', '?', '*'] {
            assert_eq!(
                name_problem(&format!("a{c}b")),
                Some(NameProblem::ForbiddenCharacter(c)),
                "{c}"
            );
        }
        assert_eq!(name_problem("a\tb"), Some(NameProblem::ControlCharacter));
        assert_eq!(name_problem("a\u{1}"), Some(NameProblem::ControlCharacter));
    }

    #[test]
    fn a_trailing_space_and_an_empty_name_are_refused() {
        assert_eq!(name_problem("x "), Some(NameProblem::TrailingDotOrSpace));
        assert_eq!(name_problem(".."), Some(NameProblem::TrailingDotOrSpace));
        assert_eq!(name_problem(""), Some(NameProblem::Empty));
    }

    #[test]
    fn awkward_but_legal_names_are_fine() {
        for name in ["a.txt", ".gitignore", "a b", "über", "😀.txt", "x.y.z"] {
            assert_eq!(name_problem(name), None, "{name}");
        }
    }

    #[test]
    fn each_problem_says_which_rule_broke() {
        assert_eq!(
            NameProblem::ReservedDevice.explain("con.txt"),
            "Windows keeps “con.txt” as a device name."
        );
        assert_eq!(
            NameProblem::TrailingDotOrSpace.explain("x."),
            "“x.” ends with a dot or a space, which Windows doesn't allow."
        );
        assert_eq!(
            NameProblem::ForbiddenCharacter(':').explain("a:b"),
            "“a:b” holds “:”, which Windows doesn't allow in a name."
        );
    }
}
