//! Turns `i18n/*.toml` into a struct with one field per text, so that a text
//! missing in one language, or a misspelt key, fails the build. A text that
//! counts something is a table with the forms `one` and `other`; each form is
//! a field of its own (`key_one`, `key_other`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

const LANGUAGES: &[(&str, &str)] = &[("en", "EN"), ("de", "DE")];

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../i18n");
    println!("cargo::rerun-if-changed={}", dir.display());

    let mut tables: Vec<BTreeMap<String, String>> = Vec::new();
    for (code, _) in LANGUAGES {
        let path = dir.join(format!("{code}.toml"));
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        let parsed: toml::Table = text
            .parse()
            .unwrap_or_else(|e| panic!("{} is not valid TOML: {e}", path.display()));
        let mut flat = BTreeMap::new();
        for (section, entries) in parsed {
            let entries = entries
                .as_table()
                .unwrap_or_else(|| panic!("{code}.toml: [{section}] must be a table of texts"))
                .clone();
            for (key, value) in entries {
                let name = format!("{section}_{key}");
                if let Some(forms) = value.as_table() {
                    let form = |which: &str| {
                        forms
                            .get(which)
                            .and_then(toml::Value::as_str)
                            .filter(|_| forms.len() == 2)
                            .unwrap_or_else(|| {
                                panic!("{code}.toml: {section}.{key} needs the forms one and other")
                            })
                            .to_owned()
                    };
                    flat.insert(format!("{name}_one"), form("one"));
                    flat.insert(format!("{name}_other"), form("other"));
                    continue;
                }
                let value = value
                    .as_str()
                    .unwrap_or_else(|| panic!("{code}.toml: {section}.{key} must be a text"))
                    .to_owned();
                let plain = name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
                assert!(
                    plain,
                    "{code}.toml: {section}.{key}: use lower-case letters, digits and _"
                );
                flat.insert(name, value);
            }
        }
        tables.push(flat);
    }

    let reference = &tables[0];
    for ((code, _), table) in LANGUAGES.iter().zip(&tables).skip(1) {
        for key in reference.keys() {
            assert!(table.contains_key(key), "{code}.toml lacks the text {key}");
        }
        for key in table.keys() {
            assert!(
                reference.contains_key(key),
                "{code}.toml has the text {key}, en.toml does not"
            );
        }
    }

    let mut out = String::from("/// Every text, one field each.\npub struct Texts {\n");
    for key in reference.keys() {
        writeln!(out, "    pub {key}: &'static str,").unwrap();
    }
    out.push_str("}\n\n");
    for ((_, constant), table) in LANGUAGES.iter().zip(&tables) {
        writeln!(out, "pub static {constant}: Texts = Texts {{").unwrap();
        for (key, value) in table {
            writeln!(out, "    {key}: {value:?},").unwrap();
        }
        out.push_str("};\n\n");
    }
    let target = Path::new(&std::env::var("OUT_DIR").unwrap()).join("texts.rs");
    std::fs::write(target, out).unwrap();
}
