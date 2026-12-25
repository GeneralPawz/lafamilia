//! Every text La Familia shows, in German and English.
//!
//! The source is `i18n/en.toml` and `i18n/de.toml` at the top of the
//! repository. This crate turns them into fields that the compiler checks;
//! `cargo xtask i18n` writes the same texts as Android resources.

include!(concat!(env!("OUT_DIR"), "/texts.rs"));

/// A language La Familia speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    De,
}

impl Lang {
    /// The language's code, as in `<html lang>`.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::De => "de",
        }
    }

    /// The first language of a list like OpenID Connect's `ui_locales`, most
    /// wanted first and apart by spaces, that La Familia speaks.
    pub fn from_locales(locales: &str) -> Option<Self> {
        locales.split(' ').find_map(|tag| {
            match tag.split(['-', '_']).next()?.to_ascii_lowercase().as_str() {
                "de" => Some(Lang::De),
                "en" => Some(Lang::En),
                _ => None,
            }
        })
    }

    /// The first language of an `Accept-Language` header that La Familia
    /// speaks, or English.
    pub fn from_accept_language(header: &str) -> Self {
        let mut choices: Vec<(f32, Lang)> = header
            .split(',')
            .filter_map(|part| {
                let mut pieces = part.trim().split(';');
                let tag = pieces.next()?.trim().to_ascii_lowercase();
                let quality = pieces
                    .find_map(|p| p.trim().strip_prefix("q=")?.parse::<f32>().ok())
                    .unwrap_or(1.0);
                let lang = match tag.split('-').next()? {
                    "de" => Lang::De,
                    "en" => Lang::En,
                    _ => return None,
                };
                Some((quality, lang))
            })
            .collect();
        // A stable sort keeps the header's own order among equal weights.
        choices.sort_by(|a, b| b.0.total_cmp(&a.0));
        choices.first().map_or(Lang::En, |(_, lang)| *lang)
    }
}

/// The texts of a language.
pub fn texts(lang: Lang) -> &'static Texts {
    match lang {
        Lang::En => &EN,
        Lang::De => &DE,
    }
}

/// Puts values into a text: `fill("Hello {name}", &[("name", "Ada")])`.
/// A placeholder without a value stays as it is.
pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut text = template.to_owned();
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_language_decides() {
        assert_eq!(
            Lang::from_accept_language("de-DE,de;q=0.9,en;q=0.8"),
            Lang::De
        );
        assert_eq!(
            Lang::from_accept_language("en-US,en;q=0.9,de;q=0.8"),
            Lang::En
        );
        assert_eq!(
            Lang::from_accept_language("fr-FR,fr;q=0.9,de;q=0.5,en;q=0.4"),
            Lang::De
        );
        assert_eq!(Lang::from_accept_language("tr"), Lang::En);
        assert_eq!(Lang::from_accept_language(""), Lang::En);
    }

    #[test]
    fn values_fill_their_placeholders() {
        assert_eq!(
            fill("Sign in with {provider}", &[("provider", "Keycloak")]),
            "Sign in with Keycloak"
        );
        assert_eq!(fill("{a} and {b}", &[("a", "1")]), "1 and {b}");
    }

    #[test]
    fn both_languages_are_there() {
        assert_ne!(
            texts(Lang::En).app_connect_button,
            texts(Lang::De).app_connect_button
        );
        assert_eq!(texts(Lang::En).app_name, "La Familia");
    }
}
