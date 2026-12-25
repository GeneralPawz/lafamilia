//! `cargo xtask <step>`: build steps of this repository that are more than a
//! shell line.
//!
//! - `i18n`: writes the texts of `i18n/*.toml` as Android string resources.
//! - `design`: writes `design/tokens.toml` as Kotlin constants.

mod design;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    let step = std::env::args().nth(1);
    let result = match step.as_deref() {
        Some("i18n") => i18n(),
        Some("design") => design::write(&root()),
        _ => Err("usage: cargo xtask i18n | design".to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lies in the repository")
        .to_owned()
}

/// The sections of the text files that the Android app shows.
const ANDROID_SECTIONS: &[&str] = &[
    "app",
    "nav",
    "shell",
    "tasks",
    "calendar",
    "lists",
    "kitchen",
    "folks",
    "emergency",
    "home",
    "stock",
    "health",
];

fn i18n() -> Result<(), String> {
    let root = root();
    // The English text sets the order of a text's arguments, so that German
    // may say them the other way round.
    let mut orders: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (language, folder) in [("en", "values"), ("de", "values-de")] {
        let source = root.join("i18n").join(format!("{language}.toml"));
        let text =
            std::fs::read_to_string(&source).map_err(|e| format!("{}: {e}", source.display()))?;
        let table: toml::Table = text
            .parse()
            .map_err(|e| format!("{}: {e}", source.display()))?;
        let mut strings = BTreeMap::new();
        for section in ANDROID_SECTIONS {
            let entries = table
                .get(*section)
                .and_then(toml::Value::as_table)
                .ok_or_else(|| format!("{}: no [{section}] section", source.display()))?;
            for (key, value) in entries {
                let order = orders
                    .entry(format!("{section}_{key}"))
                    .or_insert_with(|| placeholders(value));
                if placeholders(value).iter().any(|name| !order.contains(name)) {
                    return Err(format!(
                        "{}: {section}.{key} has a placeholder that en.toml does not have",
                        source.display()
                    ));
                }
                strings.insert(
                    format!("{section}_{key}"),
                    android_resource(value, order).ok_or_else(|| {
                        format!("{section}.{key} is neither a text nor the forms one and other")
                    })?,
                );
            }
        }
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!-- Written by `cargo xtask i18n` from i18n/*.toml. Do not edit. -->\n<resources>\n",
        );
        for (name, value) in &strings {
            match value {
                Resource::Text(text) => {
                    writeln!(xml, "    <string name=\"{name}\">{text}</string>")
                }
                Resource::Forms { one, other } => writeln!(
                    xml,
                    "    <plurals name=\"{name}\"><item quantity=\"one\">{one}</item><item quantity=\"other\">{other}</item></plurals>"
                ),
            }
            .map_err(|e| e.to_string())?;
        }
        xml.push_str("</resources>\n");
        let target = root.join("android/app/src/main/res").join(folder);
        std::fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        let file = target.join("strings.xml");
        std::fs::write(&file, xml).map_err(|e| format!("{}: {e}", file.display()))?;
        println!(
            "wrote {} ({} texts)",
            file.strip_prefix(&root).unwrap_or(&file).display(),
            strings.len()
        );
    }
    Ok(())
}

enum Resource {
    Text(String),
    /// A text that counts something, in singular and plural. Android picks
    /// the form; the number itself stays an argument like any other.
    Forms {
        one: String,
        other: String,
    },
}

/// The placeholders of a text in the order they appear. Of a text with two
/// forms, those of the plural, which has them all.
fn placeholders(value: &toml::Value) -> Vec<String> {
    let text = value
        .as_str()
        .or_else(|| value.get("other")?.as_str())
        .unwrap_or_default();
    let mut names = Vec::new();
    for part in text.split('{').skip(1) {
        if let Some((name, _)) = part.split_once('}')
            && !names.iter().any(|known| known == name)
        {
            names.push(name.to_owned());
        }
    }
    names
}

fn android_resource(value: &toml::Value, order: &[String]) -> Option<Resource> {
    if let Some(text) = value.as_str() {
        return Some(Resource::Text(android_string(text, order)));
    }
    let form = |name: &str| Some(android_string(value.get(name)?.as_str()?, order));
    Some(Resource::Forms {
        one: form("one")?,
        other: form("other")?,
    })
}

/// A text as Android wants it in `strings.xml`: placeholders in braces
/// become arguments numbered by their place in `order`, and the
/// characters that mean something to XML or to Android are escaped.
fn android_string(text: &str, order: &[String]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        out.push_str(&escape(&rest[..open]));
        let name = &rest[open + 1..open + close];
        let number = order
            .iter()
            .position(|known| known == name)
            .unwrap_or(order.len())
            + 1;
        write!(out, "%{number}$s").expect("writing to a string");
        rest = &rest[open + close + 1..];
    }
    out.push_str(&escape(rest));
    if out.starts_with('@') || out.starts_with('?') {
        out.insert(0, '\\');
    }
    out
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\'' => out.push_str("\\'"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '%' => out.push_str("%%"),
            '\n' => out.push_str("\\n"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_become_numbered_arguments() {
        let said = |text: &str, reference: &str| {
            android_string(text, &placeholders(&toml::Value::from(reference)))
        };
        assert_eq!(
            said("{a} and {b}, again {a}", "{a} and {b}"),
            "%1$s and %2$s, again %1$s"
        );
        // Another language says it the other way round.
        assert_eq!(said("{b} von {a}", "{a} by {b}"), "%2$s von %1$s");
    }

    #[test]
    fn special_characters_are_escaped() {
        assert_eq!(
            android_string("your family's server", &[]),
            "your family\\'s server"
        );
        assert_eq!(
            android_string("A & B <c> 100%", &[]),
            "A &amp; B &lt;c&gt; 100%%"
        );
        assert_eq!(android_string("?what", &[]), "\\?what");
    }
}
