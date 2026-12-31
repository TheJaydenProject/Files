//! A JSON Schema for `config.toml` (DESIGN B-5): editors that read TOML schemas (the
//! `#:schema` line Files writes at the top of a new file) complete setting names and flag
//! one Files doesn't know. Files itself never refuses a file for one: an unknown key is
//! kept and noted, never an error.

/// Where releases publish the schema; a new `config.toml` names it on its first line.
pub const SCHEMA_URL: &str =
    "https://github.com/TheJaydenProject/Files/releases/latest/download/config.schema.json";

use serde_json::Value;

use crate::Config;

/// The schema of `config.toml`, from `Config` itself, each setting described by its doc
/// comment. Draft 7, which TOML editors read most widely.
pub fn config_schema() -> Value {
    let generator = schemars::generate::SchemaSettings::draft07().into_generator();
    let mut schema: Value = generator.into_root_schema_for::<Config>().into();
    deny_unknown_names(&mut schema);
    if let Value::Object(top) = &mut schema {
        top.insert("title".into(), "Files: config.toml".into());
        top.insert(
            "description".into(),
            "Your preferences for Files. Files reads this file while it runs, keeps your \
             comments and order when it saves, and keeps any key it doesn't know."
                .into(),
        );
    }
    schema
}

/// Every table of named settings takes no other name, so an editor flags a typo; a table
/// of names the person chooses (`[keys]`, a connection's `options`) has its own rule for
/// its values instead, and stays open. Each description reads as plain words.
fn deny_unknown_names(node: &mut Value) {
    match node {
        Value::Object(map) => {
            if map.contains_key("properties") && !map.contains_key("additionalProperties") {
                map.insert("additionalProperties".into(), Value::Bool(false));
            }
            if let Some(Value::String(description)) = map.get_mut("description") {
                *description = plain(description);
            }
            for value in map.values_mut() {
                deny_unknown_names(value);
            }
        }
        Value::Array(items) => {
            for item in items {
                deny_unknown_names(item);
            }
        }
        _ => {}
    }
}

/// A doc comment as a person reads it in an editor: its lines joined, and without the
/// pointers into Files' design notes the code keeps ("(DESIGN 8.2)", "(B-10)").
fn plain(text: &str) -> String {
    let joined = text.lines().map(str::trim).collect::<Vec<_>>().join(" ");
    let mut out = String::with_capacity(joined.len());
    let mut rest = joined.as_str();
    while let Some(open) = rest.find(" (") {
        let after = &rest[open + 2..];
        let Some(close) = after.find(')') else {
            break;
        };
        let inside = &after[..close];
        out.push_str(&rest[..open]);
        if !is_design_pointer(inside) {
            out.push_str(" (");
            out.push_str(inside);
            out.push(')');
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// "DESIGN 8.2, 7.8", "DESIGN Part II", "B-10", "FR-17, D-34", or a source file's name.
fn is_design_pointer(inside: &str) -> bool {
    inside.contains("DESIGN")
        || inside.contains("Part II")
        || inside.contains(".ts")
        || inside
            .split([',', ' ', ';'])
            .any(|word| is_design_id(word.trim()))
}

/// A design note's id: "B-10", "D-34", "Q-4", "FR-8", "NFR-16".
fn is_design_id(word: &str) -> bool {
    let Some((letters, digits)) = word.split_once('-') else {
        return false;
    };
    (1..=3).contains(&letters.len())
        && letters.chars().all(|c| c.is_ascii_uppercase())
        && !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::{DataDir, Settings, Theme};

    /// A schema node with any `$ref` (alone, or the only part of an `allOf`) followed.
    fn resolved<'a>(schema: &'a Value, node: &'a Value) -> &'a Value {
        let reference = node
            .get("$ref")
            .or_else(|| node.get("allOf")?.get(0)?.get("$ref"))
            .and_then(Value::as_str);
        match reference.and_then(|r| r.rsplit('/').next()) {
            Some(name) => &schema["definitions"][name],
            None => node,
        }
    }

    #[test]
    fn schema_lists_every_section() {
        let schema = config_schema();
        let written = toml::Value::try_from(Config::default()).unwrap();
        let sections: BTreeSet<&String> = written.as_table().unwrap().keys().collect();
        let listed: BTreeSet<&String> = schema["properties"]
            .as_object()
            .expect("the top level lists its sections")
            .keys()
            .collect();
        assert_eq!(listed, sections);
        for name in ["look", "folders", "editor", "captures", "link", "keys"] {
            assert!(listed.contains(&name.to_owned()), "{name}");
        }
    }

    #[test]
    fn the_walk_caps_ranges_match_what_walks_use() {
        // 13A fix X27 (review B-M5): an editor reading the schema refuses what Files
        // would only clamp: no walk of 0 levels or entries, none past the ceiling.
        let schema = config_schema();
        let sizes = resolved(&schema, &schema["properties"]["sizes"]);
        let range = |key: &str| {
            let node = &sizes["properties"][key];
            (node["minimum"].as_u64(), node["maximum"].as_u64())
        };
        assert_eq!(range("max_depth"), (Some(1), Some(64)));
        assert_eq!(range("max_entries"), (Some(1_000), Some(5_000_000)));
    }

    #[test]
    fn every_setting_says_what_it_is() {
        let schema = config_schema();
        let mut silent = Vec::new();
        for (section, node) in schema["properties"].as_object().unwrap() {
            let table = resolved(&schema, node);
            let Some(settings) = table.get("properties").and_then(Value::as_object) else {
                continue;
            };
            for (key, setting) in settings {
                let described = setting
                    .get("description")
                    .and_then(Value::as_str)
                    .is_some_and(|d| !d.trim().is_empty());
                if !described {
                    silent.push(format!("{section}.{key}"));
                }
            }
        }
        assert!(silent.is_empty(), "no description: {silent:?}");
    }

    #[test]
    fn schema_flags_unknown_section_names_as_warnings() {
        let schema = config_schema();
        // The schema allows no name it doesn't list, at the top or in a section, so an
        // editor flags `[lok]` and `[look] them`...
        assert_eq!(schema["additionalProperties"], Value::Bool(false));
        assert!(schema["properties"].get("lok").is_none());
        let look = resolved(&schema, &schema["properties"]["look"]);
        assert_eq!(look["additionalProperties"], Value::Bool(false));
        // ...and a table of names chosen by the person, as [keys] is, takes any name.
        let keys = resolved(&schema, &schema["properties"]["keys"]);
        assert!(keys["additionalProperties"].is_object(), "{keys}");
        // Files keeps the unknown section and notes it, a warning: never an error, and the
        // rest of the file still applies.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("config.toml"),
            "[lok]\ntheme = \"light\"\n\n[look]\ntheme = \"light\"\n",
        )
        .unwrap();
        let settings = Settings::load(DataDir::at(dir.path()));
        assert!(settings.problems().is_empty(), "{:?}", settings.problems());
        assert_eq!(settings.config().look.theme, Theme::Light);
        let notes = settings.notes();
        assert!(
            notes.iter().any(|n| n.message.contains("\"lok\"")),
            "{notes:?}"
        );
    }

    #[test]
    fn descriptions_read_as_plain_words() {
        // The schema is published: no pointer into Files' design notes, which aren't, and
        // no line broken where the code's comment was wrapped.
        fn check(node: &Value, found: &mut Vec<String>) {
            match node {
                Value::Object(map) => {
                    if let Some(Value::String(d)) = map.get("description")
                        && (d.contains("DESIGN") || d.contains("Part II") || d.contains('\n'))
                    {
                        found.push(d.clone());
                    }
                    map.values().for_each(|v| check(v, found));
                }
                Value::Array(items) => items.iter().for_each(|v| check(v, found)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        check(&config_schema(), &mut found);
        assert!(found.is_empty(), "{found:#?}");
        assert_eq!(
            plain("ffmpeg, only for formats Windows can't handle (B-10); empty: none."),
            "ffmpeg, only for formats Windows can't handle; empty: none."
        );
        assert_eq!(
            plain("A new picture keeps the zoom and position (`K`), until\ntoggled."),
            "A new picture keeps the zoom and position (`K`), until toggled."
        );
    }

    #[test]
    fn the_committed_schema_is_current() {
        // CI fails when the committed copy differs, as it does for bindings.ts.
        let text = serde_json::to_string_pretty(&config_schema()).unwrap() + "\n";
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("config.schema.json");
        std::fs::write(file, text).unwrap();
    }
}
