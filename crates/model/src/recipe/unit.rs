//! Units of ingredients in German and English: what they are called, what
//! they measure and how they convert.

/// What a unit measures. Units of different dimensions never convert; of
/// [`Dimension::Count`] only the same unit does (a can is not a pack).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dimension {
    Mass,
    Volume,
    /// Things counted: pieces, bunches, cloves, cans, pinches, cups of the
    /// household kind (`Tasse`).
    Count,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    Mg,
    G,
    Kg,
    Oz,
    Lb,
    Ml,
    Cl,
    Dl,
    L,
    /// Teaspoon, `TL`: 5 ml.
    Tsp,
    /// Tablespoon, `EL`: 15 ml.
    Tbsp,
    /// The American cup, 240 ml.
    Cup,
    FlOz,
    Pint,
    Quart,
    /// The household cup, `Tasse`: its size is anybody's guess.
    Tasse,
    Pinch,
    Bunch,
    Clove,
    Slice,
    Can,
    Pack,
    /// `Stück`, and what a number with no unit counts.
    Piece,
}

impl Unit {
    /// Reads a unit as it is written in a recipe: `g`, `EL`, `Pck.`, `cloves`.
    /// The case does not matter and a final dot is ignored. The empty text
    /// is [`Unit::Piece`].
    pub fn parse(text: &str) -> Option<Self> {
        let word = text.trim().trim_end_matches('.').to_lowercase();
        Some(match word.as_str() {
            "" | "stück" | "stueck" | "stk" | "st" | "pc" | "pcs" | "piece" | "pieces" => {
                Self::Piece
            }
            "mg" | "milligramm" | "milligram" | "milligrams" => Self::Mg,
            "g" | "gr" | "gramm" | "gram" | "grams" | "gramme" => Self::G,
            "kg" | "kilo" | "kilogramm" | "kilogram" | "kilograms" => Self::Kg,
            "oz" | "ounce" | "ounces" => Self::Oz,
            "lb" | "lbs" | "pound" | "pounds" | "pfund" => Self::Lb,
            "ml" | "milliliter" | "millilitre" | "milliliters" | "millilitres" => Self::Ml,
            "cl" | "zentiliter" | "centilitre" | "centiliter" => Self::Cl,
            "dl" | "deziliter" | "decilitre" | "deciliter" => Self::Dl,
            "l" | "liter" | "litre" | "liters" | "litres" => Self::L,
            "tl" | "teelöffel" | "teeloeffel" | "tsp" | "teaspoon" | "teaspoons" => Self::Tsp,
            "el" | "esslöffel" | "essloeffel" | "tbsp" | "tbs" | "tablespoon" | "tablespoons" => {
                Self::Tbsp
            }
            "cup" | "cups" => Self::Cup,
            "fl oz" | "floz" | "fl.oz" | "fluid ounce" | "fluid ounces" => Self::FlOz,
            "pint" | "pints" | "pt" => Self::Pint,
            "quart" | "quarts" | "qt" => Self::Quart,
            "tasse" | "tassen" => Self::Tasse,
            "prise" | "prisen" | "pinch" | "pinches" => Self::Pinch,
            "bund" | "bündel" | "bunch" | "bunches" => Self::Bunch,
            "zehe" | "zehen" | "clove" | "cloves" => Self::Clove,
            "scheibe" | "scheiben" | "slice" | "slices" => Self::Slice,
            "dose" | "dosen" | "can" | "cans" | "tin" | "tins" => Self::Can,
            "pck" | "päckchen" | "paeckchen" | "packung" | "packungen" | "pkg" | "pack"
            | "packs" | "package" | "packages" | "packet" | "packets" => Self::Pack,
            _ => return None,
        })
    }

    pub fn dimension(self) -> Dimension {
        match self {
            Self::Mg | Self::G | Self::Kg | Self::Oz | Self::Lb => Dimension::Mass,
            Self::Ml
            | Self::Cl
            | Self::Dl
            | Self::L
            | Self::Tsp
            | Self::Tbsp
            | Self::Cup
            | Self::FlOz
            | Self::Pint
            | Self::Quart => Dimension::Volume,
            _ => Dimension::Count,
        }
    }

    /// How many grams (of a mass) or millilitres (of a volume) one of it is;
    /// `None` for counted units.
    pub fn factor(self) -> Option<f64> {
        Some(match self {
            Self::Mg => 0.001,
            Self::G => 1.0,
            Self::Kg => 1000.0,
            Self::Oz => 28.349_523,
            Self::Lb => 453.592_37,
            Self::Ml => 1.0,
            Self::Cl => 10.0,
            Self::Dl => 100.0,
            Self::L => 1000.0,
            Self::Tsp => 5.0,
            Self::Tbsp => 15.0,
            Self::Cup => 240.0,
            Self::FlOz => 29.573_53,
            Self::Pint => 473.176_5,
            Self::Quart => 946.352_9,
            _ => return None,
        })
    }

    /// The symbol of a metric unit, which is how those are written
    /// everywhere; `None` for the others, which keep their spelling.
    pub fn metric_symbol(self) -> Option<&'static str> {
        Some(match self {
            Self::Mg => "mg",
            Self::G => "g",
            Self::Kg => "kg",
            Self::Ml => "ml",
            Self::Cl => "cl",
            Self::Dl => "dl",
            Self::L => "l",
            _ => return None,
        })
    }

    /// Whether `a` and `b` can be added up, taken from one another or
    /// compared.
    pub fn comparable(a: Self, b: Self) -> bool {
        match (a.dimension(), b.dimension()) {
            (Dimension::Count, Dimension::Count) => a == b,
            (x, y) => x == y,
        }
    }

    /// `quantity` of `self` in `to`, if the two are comparable.
    pub fn convert(self, quantity: f64, to: Self) -> Option<f64> {
        if !Self::comparable(self, to) {
            return None;
        }
        match (self.factor(), to.factor()) {
            (Some(from), Some(into)) => Some(quantity * from / into),
            _ => Some(quantity),
        }
    }
}

/// An American or imperial amount in the metric unit that suits it: ounces
/// and pounds in grams, fluid ounces, pints, quarts and cups in millilitres
/// (a larger result is left to [`crate::recipe::show_quantity`] to turn into
/// kilograms or litres). Anything else is not converted.
pub fn to_metric(quantity: f64, unit: Unit) -> Option<(f64, Unit)> {
    let target = match unit {
        Unit::Oz | Unit::Lb => Unit::G,
        Unit::FlOz | Unit::Pint | Unit::Quart | Unit::Cup => Unit::Ml,
        _ => return None,
    };
    Some((unit.convert(quantity, target)?, target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_in_german_and_english_name_the_same_unit() {
        for (text, unit) in [
            ("g", Unit::G),
            ("Gramm", Unit::G),
            ("KG", Unit::Kg),
            ("EL", Unit::Tbsp),
            ("tbsp", Unit::Tbsp),
            ("TL", Unit::Tsp),
            ("tsp.", Unit::Tsp),
            ("Pck.", Unit::Pack),
            ("Packung", Unit::Pack),
            ("Zehen", Unit::Clove),
            ("cloves", Unit::Clove),
            ("Dose", Unit::Can),
            ("can", Unit::Can),
            ("Prise", Unit::Pinch),
            ("Bund", Unit::Bunch),
            ("Scheiben", Unit::Slice),
            ("Tasse", Unit::Tasse),
            ("cup", Unit::Cup),
            ("oz", Unit::Oz),
            ("lb", Unit::Lb),
            ("Stück", Unit::Piece),
            ("", Unit::Piece),
        ] {
            assert_eq!(Unit::parse(text), Some(unit), "{text}");
        }
        assert_eq!(Unit::parse("Mehl"), None);
    }

    #[test]
    fn units_convert_within_their_dimension_only() {
        assert_eq!(Unit::Kg.convert(1.5, Unit::G), Some(1500.0));
        assert_eq!(Unit::Tbsp.convert(2.0, Unit::Ml), Some(30.0));
        assert_eq!(Unit::L.convert(0.25, Unit::Dl), Some(2.5));
        assert_eq!(Unit::G.convert(1.0, Unit::Ml), None);
        assert_eq!(Unit::Can.convert(1.0, Unit::Pack), None);
        assert_eq!(Unit::Can.convert(2.0, Unit::Can), Some(2.0));
    }

    #[test]
    fn american_units_become_metric() {
        let (grams, unit) = to_metric(8.0, Unit::Oz).unwrap();
        assert_eq!(unit, Unit::G);
        assert!((grams - 226.8).abs() < 0.1);
        let (ml, unit) = to_metric(1.0, Unit::Cup).unwrap();
        assert_eq!((ml, unit), (240.0, Unit::Ml));
        assert_eq!(to_metric(1.0, Unit::Tbsp), None);
        assert_eq!(to_metric(1.0, Unit::G), None);
    }
}
