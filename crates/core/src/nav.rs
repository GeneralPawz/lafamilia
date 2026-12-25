//! The app's menu: the modules of the radial's inner ring and, for each,
//! the sections of the outer ring.
//!
//! The tree, its order and its colours are decided here, so that Android
//! and iPhone show the same wheel. Names come from the texts under `nav_`
//! and the id; icons are the platform's, chosen by id.

/// A module: one icon on the inner ring.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct NavModule {
    pub id: String,
    /// The module's colour as `0xRRGGBB`. It tints the module's stretch of
    /// the outer ring, and `cargo xtask design` derives the tones of the
    /// module's screens from it.
    pub color: u32,
    /// The ids of the module's sections, in the order of the outer ring.
    pub sections: Vec<String>,
}

const MODULES: &[(&str, u32, &[&str])] = &[
    (
        "tasks",
        0x1C8742,
        &["my_day", "all", "rotation", "routines", "rewards"],
    ),
    (
        "calendar",
        0x2171CC,
        &["agenda", "week", "month", "birthdays", "feeds"],
    ),
    (
        "lists",
        0xB66C02,
        &["shopping", "wishlists", "custom", "gifts"],
    ),
    (
        "kitchen",
        0xCF432C,
        &["recipes", "meal_plan", "cook", "import"],
    ),
    (
        "home",
        0x6358BA,
        &[
            "view_3d",
            "plan",
            "rooms",
            "maintenance",
            "meters",
            "manual",
        ],
    ),
    (
        "inventory",
        0x07858A,
        &["places", "search", "scan", "expiring", "low_stock"],
    ),
    (
        "health",
        0xC63B6F,
        &[
            "overview",
            "fitness",
            "illness",
            "cycle",
            "migraine",
            "emergency",
        ],
    ),
    (
        "family",
        0x8E3B94,
        &["members", "board", "documents", "contacts", "activity"],
    ),
];

/// The menu, in the order of the inner ring.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn navigation() -> Vec<NavModule> {
    MODULES
        .iter()
        .map(|(id, color, sections)| NavModule {
            id: (*id).to_owned(),
            color: *color,
            sections: sections
                .iter()
                .map(|section| format!("{id}_{section}"))
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_id_and_colour_is_used_once() {
        let modules = navigation();
        let ids: Vec<&String> = modules
            .iter()
            .flat_map(|m| std::iter::once(&m.id).chain(&m.sections))
            .collect();
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
        assert_eq!(
            modules
                .iter()
                .map(|m| m.color)
                .collect::<HashSet<_>>()
                .len(),
            modules.len()
        );
        assert!(
            modules
                .iter()
                .all(|m| !m.sections.is_empty() && m.color <= 0xFF_FFFF)
        );
    }
}
