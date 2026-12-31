//! WSL distros (B-29): the ones registered for this user, read from the registry only,
//! so listing them never starts WSL; opening one in a pane does.

/// Where WSL registers each distro: a key per distro, its name in `DistributionName`.
const LXSS: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";

/// The distros registered for this user, sorted by name; none without WSL.
pub fn wsl_distros() -> Vec<String> {
    distros_under(LXSS)
}

/// The distro names registered under HKCU\`key`, as Lxss keeps them: each subkey's
/// `DistributionName`, sorted; one still being installed (no name yet), or whose name
/// would make `\\wsl.localhost\<name>` lead elsewhere, is left out.
pub fn distros_under(key: &str) -> Vec<String> {
    let mut names: Vec<String> = files_win::hkcu_subkeys(key)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|sub| {
            files_win::hkcu_get(&format!(r"{key}\{sub}"), "DistributionName")
                .ok()
                .flatten()
                .and_then(|value| value.as_text())
        })
        .filter(|name| is_plain_name(name))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// A name WSL could have given: letters, digits, dots, dashes and underscores, not only
/// dots (the share name in `\\wsl.localhost\<name>`).
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim_matches('.').len() == name.len()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The place a distro opens at: `\\wsl.localhost\<name>`.
pub fn wsl_place(name: &str) -> String {
    format!(r"\\wsl.localhost\{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Removes the test's sandbox however the test ends.
    struct Sandbox(String);
    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = files_win::hkcu_delete_tree(&self.0);
        }
    }

    #[test]
    fn parses_lxss_entries() {
        let sandbox = Sandbox(files_win::test_sandbox("lxss"));
        let name = |guid: &str, value: Option<&str>| {
            let key = format!(r"{}\{guid}", sandbox.0);
            let (field, text) = match value {
                Some(text) => ("DistributionName", text),
                None => ("BasePath", r"C:\wsl\new"),
            };
            files_win::hkcu_set(&key, field, &files_win::RegValue::string(text)).unwrap();
        };
        name("{guid-1}", Some("Ubuntu-24.04"));
        name("{guid-2}", Some("Debian"));
        // A distro being installed has no name yet: it isn't offered.
        name("{guid-3}", None);
        // A name that would make a path go elsewhere isn't offered either.
        name("{guid-4}", Some(r"..\..\C$"));
        assert_eq!(distros_under(&sandbox.0), ["Debian", "Ubuntu-24.04"]);
        assert_eq!(wsl_place("Debian"), r"\\wsl.localhost\Debian");
    }

    #[test]
    fn no_wsl_means_no_entries() {
        let sandbox = files_win::test_sandbox("lxss-none");
        assert!(distros_under(&sandbox).is_empty());
    }
}
