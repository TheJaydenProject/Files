//! Which files are text, by name: Enter opens those in Files' editor (`[editor] enter`).

/// Extensions of text: prose, data, logs, settings and source code. Scripts are here too:
/// Enter shows a script rather than running it (Open with… or the Windows menu runs it).
/// Pages, tables and solutions (.html, .csv, .sln, .csproj) aren't: their own programs
/// (the browser, the spreadsheet, the IDE) are what Enter means for them, and Edit (F3)
/// still opens them here.
const TEXT_EXTENSIONS: &[&str] = &[
    "txt",
    "text",
    "md",
    "markdown",
    "rst",
    "adoc",
    "org",
    "log",
    "tsv",
    "json",
    "jsonl",
    "ndjson",
    "json5",
    "jsonc",
    "geojson",
    "xml",
    "xsd",
    "xsl",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "config",
    "properties",
    "env",
    "editorconfig",
    "reg",
    "inf",
    "xhtml",
    "css",
    "scss",
    "sass",
    "less",
    "js",
    "mjs",
    "cjs",
    "jsx",
    "ts",
    "mts",
    "cts",
    "tsx",
    "vue",
    "svelte",
    "rs",
    "go",
    "py",
    "pyi",
    "rb",
    "php",
    "pl",
    "pm",
    "lua",
    "r",
    "jl",
    "dart",
    "swift",
    "kt",
    "kts",
    "java",
    "scala",
    "groovy",
    "gradle",
    "c",
    "h",
    "cc",
    "cpp",
    "cxx",
    "hpp",
    "hh",
    "hxx",
    "inl",
    "cs",
    "fs",
    "fsx",
    "vb",
    "zig",
    "nim",
    "hs",
    "ml",
    "mli",
    "ex",
    "exs",
    "erl",
    "clj",
    "cljs",
    "elm",
    "sql",
    "graphql",
    "gql",
    "proto",
    "cmake",
    "mk",
    "ps1",
    "psm1",
    "psd1",
    "sh",
    "bash",
    "zsh",
    "fish",
    "bat",
    "cmd",
    "vbs",
    "ahk",
    "tex",
    "bib",
    "srt",
    "vtt",
    "diff",
    "patch",
    "lock",
    "gitignore",
    "gitattributes",
    "dockerignore",
    "npmrc",
    "vcxproj",
    "props",
    "targets",
    "manifest",
    "plist",
    "nfo",
    "asm",
    "s",
    "glsl",
    "hlsl",
    "wgsl",
];

/// Whole names of text files that have no extension (or only a leading dot).
const TEXT_NAMES: &[&str] = &[
    "makefile",
    "dockerfile",
    "license",
    "readme",
    "changelog",
    "authors",
    "codeowners",
    "gemfile",
    "rakefile",
    "procfile",
    "vagrantfile",
    "justfile",
];

/// Whether `name` is a text file Files' editor opens: by its extension, or by a whole
/// name such as `Makefile` or `.gitignore`.
pub fn is_text_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if TEXT_NAMES.contains(&lower.as_str()) {
        return true;
    }
    match lower.rsplit_once('.') {
        // `.gitignore`: the name is all extension.
        Some((_, ext)) => TEXT_EXTENSIONS.contains(&ext),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_files_are_known_by_their_name() {
        for name in [
            "notes.txt",
            "README.md",
            "data.JSON",
            "events.jsonl",
            "build.rs",
            "app.tsx",
            "run.ps1",
            "server.log",
            "Makefile",
            ".gitignore",
            "Dockerfile",
        ] {
            assert!(is_text_name(name), "{name}");
        }
        for name in [
            "photo.jpg",
            "setup.exe",
            "archive.zip",
            "book.pdf",
            "no-extension",
            "Makefile.exe",
        ] {
            assert!(!is_text_name(name), "{name}");
        }
    }

    #[test]
    fn files_with_strong_programs_of_their_own_open_in_them() {
        // A page opens in the browser, a table in the spreadsheet, a solution in the IDE
        // (the editor still opens them with Edit, F3).
        for name in [
            "page.html",
            "page.htm",
            "table.csv",
            "app.sln",
            "app.csproj",
        ] {
            assert!(!is_text_name(name), "{name}");
        }
        // Scripts and registry files stay in the editor: safer to show than to run.
        for name in [
            "run.ps1",
            "setup.bat",
            "keys.reg",
            "hotkeys.ahk",
            "tool.vbs",
        ] {
            assert!(is_text_name(name), "{name}");
        }
    }
}
