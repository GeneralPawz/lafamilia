//! Recipes: what a line of ingredients says, how much of it a number of
//! people need, the times a step names, and the recipe a web page carries.
//!
//! Like the rest of this crate nothing here reads a clock, a file or the
//! network. A page is handed in as text; [`import`] finds the schema.org
//! recipe in it (JSON-LD, or very simple microdata) and says nothing of
//! what it cannot read: such a page gives `None`.

mod import;
mod ingredient;
mod quantity;
mod text;
mod timer;
mod unit;

pub use import::{
    ImportedRecipe, MAX_IMPORT_INGREDIENTS, MAX_IMPORT_STEPS, MAX_IMPORT_TAGS, MAX_IMPORT_TEXT,
    MAX_IMPORT_TITLE, import,
};
pub use ingredient::{ReadIngredient, read_ingredient, render_ingredient};
pub use quantity::{Fraction, Shown, scale, show_quantity};
pub use text::strip_html;
pub use timer::{Timer, read_timers};
pub use unit::{Dimension, Unit, to_metric, unit_for};

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn no_text_makes_the_readers_panic(input in ".{0,120}") {
            let read = read_ingredient(&input);
            let again = read_ingredient(&render_ingredient(&read));
            // Reading what was rendered never loses the name.
            prop_assert_eq!(read.name.is_empty(), again.name.is_empty());
            let units = input.encode_utf16().count() as u32;
            for timer in read_timers(&input) {
                prop_assert!(timer.start_utf16 < timer.end_utf16 && timer.end_utf16 <= units);
            }
        }

        #[test]
        fn quantities_always_show(value in proptest::num::f64::ANY, unit in "[a-zA-Z. ]{0,6}") {
            let shown = show_quantity(scale(value, 2.5), &unit);
            prop_assert!(shown.value.is_finite() && shown.value >= 0.0);
        }

        #[test]
        fn lines_of_the_grammar_are_stable(parts in proptest::collection::vec(
            prop_oneof![
                Just("200"), Just("1/2"), Just("½"), Just("1,5"), Just("2-3"), Just("g"), Just("EL"),
                Just("Bund"), Just("ca."), Just("(400 g)"), Just(","), Just("Mehl"), Just("eine"),
                Just("Prise"), Just("bis"), Just("of"), Just("Dose"), Just("-"), Just("2"),
            ],
            0..8,
        )) {
            let first = read_ingredient(&parts.join(" "));
            let second = read_ingredient(&render_ingredient(&first));
            prop_assert_eq!(first, second);
        }
    }
}
