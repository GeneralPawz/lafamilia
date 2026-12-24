//! How much of an ingredient to show: scaled to the people who eat, with
//! the fractions a cook measures in, and in the unit that reads best.

use super::unit::{Dimension, Unit};

/// A quantity ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// The number, in `unit`.
    pub value: f64,
    /// The unit it is shown in: for a metric unit possibly another one than
    /// was asked (1500 g are 1.5 kg), otherwise the one given.
    pub unit: String,
    /// The same number as a mixed fraction, where a cook would say one:
    /// `1 ½` is `(1, 1, 2)`. Only for spoons, cups and things counted.
    pub fraction: Option<Fraction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fraction {
    pub whole: u32,
    pub num: u32,
    pub den: u32,
}

/// `quantity` for `factor` times as many people. Never more than a
/// million, and no float noise.
pub fn scale(quantity: f64, factor: f64) -> f64 {
    let scaled = quantity * factor;
    if !scaled.is_finite() {
        return 0.0;
    }
    (scaled.clamp(-1e6, 1e6) * 1e6).round() / 1e6
}

/// The fractions cooks use, with the number each stands for.
const FRACTIONS: [(u32, u32, f64); 5] = [
    (1, 4, 0.25),
    (1, 3, 1.0 / 3.0),
    (1, 2, 0.5),
    (2, 3, 2.0 / 3.0),
    (3, 4, 0.75),
];

/// A quantity as it is shown. Grams and millilitres are rounded the way a
/// scale or a jug reads (to 5 from 100, to 1 from 10, to a tenth below) and
/// switch to kilograms and litres from 1000 and back below 1. Spoons, cups
/// and counted things take the nearest of ¼ ⅓ ½ ⅔ ¾ when it is within a
/// twentieth, else a tenth; from 20 up whole numbers. Other units are
/// rounded to two places.
pub fn show_quantity(value: f64, unit: &str) -> Shown {
    let kind = Unit::parse(unit);
    let value = if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    };
    let plain = |value: f64, unit: &str| Shown {
        value,
        unit: unit.to_owned(),
        fraction: None,
    };
    match kind {
        Some(Unit::G | Unit::Kg) => {
            let grams = value * if kind == Some(Unit::Kg) { 1000.0 } else { 1.0 };
            let grams = round_measure(grams);
            if grams >= 1000.0 {
                plain(round_to(grams / 1000.0, 2), "kg")
            } else {
                plain(grams, "g")
            }
        }
        Some(Unit::Ml | Unit::L) => {
            let ml = value * if kind == Some(Unit::L) { 1000.0 } else { 1.0 };
            let ml = round_measure(ml);
            if ml >= 1000.0 {
                plain(round_to(ml / 1000.0, 2), "l")
            } else {
                plain(ml, "ml")
            }
        }
        Some(unit_kind)
            if unit_kind.dimension() == Dimension::Count
                || matches!(unit_kind, Unit::Tsp | Unit::Tbsp | Unit::Cup) =>
        {
            countable(value, unit)
        }
        None => countable(value, unit),
        Some(_) => plain(round_to(value, 2), unit),
    }
}

fn round_to(value: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (value * scale).round() / scale
}

fn round_measure(value: f64) -> f64 {
    if value >= 100.0 {
        (value / 5.0).round() * 5.0
    } else if value >= 10.0 {
        value.round()
    } else {
        round_to(value, 1)
    }
}

fn countable(value: f64, unit: &str) -> Shown {
    if value >= 20.0 {
        return Shown {
            value: value.round(),
            unit: unit.to_owned(),
            fraction: None,
        };
    }
    let whole = value.floor();
    let part = value - whole;
    let nearest = FRACTIONS
        .iter()
        .map(|&(num, den, at)| (num, den, at, (part - at).abs()))
        .min_by(|a, b| a.3.total_cmp(&b.3))
        .filter(|found| found.3 <= 0.05);
    let (value, fraction) = match nearest {
        Some((num, den, at, _)) => (
            whole + at,
            Some(Fraction {
                whole: whole as u32,
                num,
                den,
            }),
        ),
        // Close to a whole number, or nothing a cook would say.
        _ if part >= 0.95 => (whole + 1.0, None),
        _ if part < 0.05 => (whole, None),
        _ => (round_to(value, 1), None),
    };
    Shown {
        value,
        unit: unit.to_owned(),
        fraction,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(value: f64, unit: &str) -> (f64, String, Option<(u32, u32, u32)>) {
        let s = show_quantity(value, unit);
        (s.value, s.unit, s.fraction.map(|f| (f.whole, f.num, f.den)))
    }

    #[test]
    fn scaling_cuts_float_noise() {
        assert_eq!(scale(0.1, 3.0), 0.3);
        assert_eq!(scale(200.0, 1.5), 300.0);
        assert_eq!(scale(1.0, f64::NAN), 0.0);
        assert_eq!(scale(1e300, 1e300), 0.0);
    }

    #[test]
    fn grams_and_millilitres_round_the_way_a_scale_reads() {
        assert_eq!(shown(237.0, "g"), (235.0, "g".into(), None));
        assert_eq!(shown(37.4, "g"), (37.0, "g".into(), None));
        assert_eq!(shown(7.26, "g"), (7.3, "g".into(), None));
        assert_eq!(shown(212.0, "ml"), (210.0, "ml".into(), None));
    }

    #[test]
    fn units_switch_at_a_thousand_and_back_below_one() {
        assert_eq!(shown(1500.0, "g"), (1.5, "kg".into(), None));
        assert_eq!(shown(1000.0, "ml"), (1.0, "l".into(), None));
        assert_eq!(shown(999.0, "g"), (1.0, "kg".into(), None));
        assert_eq!(shown(0.25, "kg"), (250.0, "g".into(), None));
        assert_eq!(shown(0.5, "l"), (500.0, "ml".into(), None));
        assert_eq!(shown(2.0, "kg"), (2.0, "kg".into(), None));
    }

    #[test]
    fn spoons_and_pieces_take_nice_fractions() {
        let third = 1.0 / 3.0;
        assert_eq!(shown(0.5, "TL"), (0.5, "TL".into(), Some((0, 1, 2))));
        assert_eq!(shown(1.5, "EL"), (1.5, "EL".into(), Some((1, 1, 2))));
        assert_eq!(shown(0.26, "cup"), (0.25, "cup".into(), Some((0, 1, 4))));
        assert_eq!(
            shown(2.0 + third, ""),
            (2.0 + third, "".into(), Some((2, 1, 3)))
        );
        assert_eq!(shown(0.67, "Bund").2, Some((0, 2, 3)));
        assert_eq!(shown(0.75, "Dose").2, Some((0, 3, 4)));
        assert_eq!(shown(3.0, ""), (3.0, "".into(), None));
        assert_eq!(shown(2.97, "Zehen"), (3.0, "Zehen".into(), None));
        assert_eq!(shown(1.4, "TL"), (1.4, "TL".into(), None));
        assert_eq!(shown(24.4, "Stück"), (24.0, "Stück".into(), None));
    }

    #[test]
    fn nonsense_does_not_panic() {
        for value in [f64::NAN, f64::INFINITY, -3.0, 0.0, 1e300] {
            let _ = show_quantity(value, "g");
            let _ = show_quantity(value, "");
        }
    }
}
