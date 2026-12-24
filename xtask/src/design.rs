//! `design/tokens.toml` and the menu's colours as constants for the apps.

use std::fmt::Write as _;
use std::path::Path;

const TOKENS: &str = "design/tokens.toml";
const KOTLIN: &str =
    "android/app/src/generated/kotlin/io/generalpawz/lafamilia/ui/kit/DesignTokens.kt";

const TONES: &[&str] = &[
    "wash",
    "surface",
    "raised",
    "line",
    "ink",
    "ink_soft",
    "accent",
    "on_accent",
    "soft",
    "on_soft",
];
const STATES: &[&str] = &["good", "warn", "alarm"];

/// A colour as lightness, chroma and hue in degrees (OKLCH).
#[derive(Debug, Clone, Copy)]
struct Lch {
    l: f64,
    c: f64,
    h: f64,
}

/// Linear light, each channel from 0 to 1 when the screen can show it.
fn linear(Lch { l, c, h }: Lch) -> [f64; 3] {
    let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
    let long = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let medium = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let short = (l - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
    [
        4.076_741_662_1 * long - 3.307_711_591_3 * medium + 0.230_969_929_2 * short,
        -1.268_438_004_6 * long + 2.609_757_401_1 * medium - 0.341_319_396_5 * short,
        -0.004_196_086_3 * long - 0.703_418_614_7 * medium + 1.707_614_701_0 * short,
    ]
}

/// The nearest colour a screen can show, `0xRRGGBB`: the same lightness and
/// hue with as much of the chroma as fits.
fn rgb(mut color: Lch) -> u32 {
    let mut channels = linear(color);
    while channels.iter().any(|x| !(-1e-4..=1.0001).contains(x)) && color.c > 0.0 {
        color.c = (color.c - 0.001).max(0.0);
        channels = linear(color);
    }
    channels.iter().fold(0, |rgb, x| {
        let x = x.clamp(0.0, 1.0);
        let s = if x <= 0.003_130_8 {
            12.92 * x
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        };
        (rgb << 8) | (s * 255.0).round() as u32
    })
}

fn channels(rgb: u32) -> [f64; 3] {
    [16, 8, 0].map(|shift| {
        let s = f64::from((rgb >> shift) & 0xFF) / 255.0;
        if s <= 0.040_45 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    })
}

/// The hue of a colour in degrees.
fn hue(rgb: u32) -> f64 {
    let [r, g, b] = channels(rgb);
    let long = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_994_5 * b).cbrt();
    let medium = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let short = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    let a = 1.977_998_495_1 * long - 2.428_592_205_0 * medium + 0.450_593_709_9 * short;
    let b = 0.025_904_037_1 * long + 0.782_771_766_2 * medium - 0.808_675_766_0 * short;
    b.atan2(a).to_degrees().rem_euclid(360.0)
}

/// The tones of one module (or of none), light and dark.
struct Palette {
    id: String,
    light: Vec<u32>,
    dark: Vec<u32>,
}

struct Design {
    palettes: Vec<Palette>,
    /// Per state: soft and text, light, then the same in dark.
    states: Vec<(String, [u32; 4])>,
    space: Vec<(String, i64)>,
    radius: Vec<(String, i64)>,
}

fn at<'a>(table: &'a toml::Table, path: &[&str]) -> Result<&'a toml::Value, String> {
    let missing = || format!("{TOKENS}: no {}", path.join("."));
    let (last, tables) = path.split_last().ok_or_else(missing)?;
    let mut here = table;
    for name in tables {
        here = here
            .get(*name)
            .and_then(toml::Value::as_table)
            .ok_or_else(missing)?;
    }
    here.get(*last).ok_or_else(missing)
}

fn decimal(value: &toml::Value) -> Option<f64> {
    value
        .as_float()
        .or_else(|| value.as_integer().map(|whole| whole as f64))
}

fn number(table: &toml::Table, path: &[&str]) -> Result<f64, String> {
    decimal(at(table, path)?).ok_or_else(|| format!("{TOKENS}: {} is no number", path.join(".")))
}

fn tone(table: &toml::Table, path: &[&str]) -> Result<(f64, f64), String> {
    match at(table, path)?.as_array().map(Vec::as_slice) {
        Some([l, c]) => decimal(l).zip(decimal(c)),
        _ => None,
    }
    .ok_or_else(|| format!("{TOKENS}: {} is not [lightness, chroma]", path.join(".")))
}

fn sizes(table: &toml::Table, name: &str) -> Result<Vec<(String, i64)>, String> {
    at(table, &[name])?
        .as_table()
        .into_iter()
        .flatten()
        .map(|(key, value)| {
            let value = value
                .as_integer()
                .ok_or_else(|| format!("{TOKENS}: {name}.{key} is no whole number"))?;
            Ok((key.clone(), value))
        })
        .collect()
}

fn read(root: &Path) -> Result<Design, String> {
    let file = root.join(TOKENS);
    let table: toml::Table = std::fs::read_to_string(&file)
        .map_err(|e| format!("{}: {e}", file.display()))?
        .parse()
        .map_err(|e| format!("{TOKENS}: {e}"))?;
    let palette = |id: &str, h: f64, share: f64| -> Result<Palette, String> {
        let tones = |mode: &str| -> Result<Vec<u32>, String> {
            TONES
                .iter()
                .map(|name| {
                    let own = format!("accent_{mode}");
                    let (l, c) = if id == "neutral" && *name == "accent" {
                        tone(&table, &["neutral", &own])?
                    } else {
                        tone(&table, &["tones", mode, name])?
                    };
                    Ok(rgb(Lch { l, c: c * share, h }))
                })
                .collect()
        };
        Ok(Palette {
            id: id.to_owned(),
            light: tones("light")?,
            dark: tones("dark")?,
        })
    };
    let mut palettes = vec![palette(
        "neutral",
        number(&table, &["neutral", "hue"])?,
        number(&table, &["neutral", "chroma"])?,
    )?];
    for module in lafamilia_core::navigation() {
        palettes.push(palette(&module.id, hue(module.color), 1.0)?);
    }
    let states = STATES
        .iter()
        .map(|state| {
            let h = number(&table, &["states", state])?;
            let mut colors = [0; 4];
            for (i, (mode, part)) in [
                ("light", "soft"),
                ("light", "text"),
                ("dark", "soft"),
                ("dark", "text"),
            ]
            .into_iter()
            .enumerate()
            {
                let (l, c) = tone(&table, &["states", mode, part])?;
                colors[i] = rgb(Lch { l, c, h });
            }
            Ok(((*state).to_owned(), colors))
        })
        .collect::<Result<_, String>>()?;
    Ok(Design {
        palettes,
        states,
        space: sizes(&table, "space")?,
        radius: sizes(&table, "radius")?,
    })
}

/// `ink_soft` as `inkSoft`.
fn camel(name: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in name.chars() {
        match c {
            '_' => up = true,
            c if up => {
                out.extend(c.to_uppercase());
                up = false;
            }
            c => out.push(c),
        }
    }
    out
}

fn kotlin(design: &Design) -> Result<String, std::fmt::Error> {
    let mut out = String::from(
        "// Written by `cargo xtask design` from design/tokens.toml and the menu's colours. Do not edit.\n\
         package io.generalpawz.lafamilia.ui.kit\n\n\
         import androidx.compose.ui.graphics.Color\n\
         import androidx.compose.ui.unit.dp\n\n\
         /** The tones of a module's screens; see design/tokens.toml for what each is for. */\n\
         data class Tones(\n",
    );
    for tone in TONES {
        writeln!(out, "    val {}: Color,", camel(tone))?;
    }
    out.push_str(")\n\n/** How a state is shown: the ground of its label, and the text on it. */\ndata class StateTones(val soft: Color, val text: Color)\n\n");
    for (mode, dark) in [("LightTones", false), ("DarkTones", true)] {
        writeln!(out, "internal val {mode}: Map<String, Tones> = mapOf(")?;
        for palette in &design.palettes {
            let colors = if dark { &palette.dark } else { &palette.light };
            let colors: Vec<String> = colors
                .iter()
                .map(|c| format!("Color(0xFF{c:06X})"))
                .collect();
            writeln!(
                out,
                "    \"{}\" to Tones({}),",
                palette.id,
                colors.join(", ")
            )?;
        }
        out.push_str(")\n\n");
    }
    for (state, [soft, text, dark_soft, dark_text]) in &design.states {
        let name = format!("{}{}", state[..1].to_uppercase(), &state[1..]);
        writeln!(
            out,
            "internal val Light{name} = StateTones(Color(0xFF{soft:06X}), Color(0xFF{text:06X}))"
        )?;
        writeln!(
            out,
            "internal val Dark{name} = StateTones(Color(0xFF{dark_soft:06X}), Color(0xFF{dark_text:06X}))"
        )?;
    }
    for (object, sizes) in [("Space", &design.space), ("Radius", &design.radius)] {
        writeln!(out, "\nobject {object} {{")?;
        for (name, value) in sizes {
            writeln!(out, "    val {name} = {value}.dp")?;
        }
        out.push_str("}\n");
    }
    Ok(out)
}

pub fn write(root: &Path) -> Result<(), String> {
    let design = read(root)?;
    let file = root.join(KOTLIN);
    let folder = file.parent().ok_or("no folder")?;
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    std::fs::write(&file, kotlin(&design).map_err(|e| e.to_string())?)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    println!("wrote {KOTLIN} ({} palettes)", design.palettes.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: u32, b: u32) -> f64 {
        let light = |rgb| {
            let [r, g, b] = channels(rgb);
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        let (a, b) = (light(a), light(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_can_be_read_on_its_ground_in_every_module() {
        let design = read(&crate::root()).unwrap();
        let tone =
            |tones: &[u32], name: &str| tones[TONES.iter().position(|tone| *tone == name).unwrap()];
        assert_eq!(design.palettes.len(), 9);
        for palette in &design.palettes {
            for tones in [&palette.light, &palette.dark] {
                for (text, ground) in [
                    ("ink", "wash"),
                    ("ink", "raised"),
                    ("ink_soft", "wash"),
                    ("ink_soft", "surface"),
                    ("ink_soft", "raised"),
                    ("accent", "wash"),
                    ("accent", "surface"),
                    ("on_accent", "accent"),
                    ("on_soft", "soft"),
                ] {
                    let contrast = contrast(tone(tones, text), tone(tones, ground));
                    assert!(
                        contrast >= 4.5,
                        "{} {text} on {ground}: {contrast:.2}",
                        palette.id
                    );
                }
                for (state, colors) in &design.states {
                    let dark = std::ptr::eq(tones, &palette.dark);
                    let (soft, text) = if dark {
                        (colors[2], colors[3])
                    } else {
                        (colors[0], colors[1])
                    };
                    assert!(contrast(text, soft) >= 4.5, "{state} on its ground");
                    assert!(
                        contrast(text, tone(tones, "surface")) >= 4.5,
                        "{state} on a card"
                    );
                }
            }
        }
    }

    #[test]
    fn a_colours_hue_is_found_again() {
        for h in [27.0, 150.0, 265.0, 340.0] {
            let found = hue(rgb(Lch { l: 0.55, c: 0.1, h }));
            assert!((found - h).abs() < 1.5, "{h} came back as {found}");
        }
        assert_eq!(
            rgb(Lch {
                l: 1.0,
                c: 0.0,
                h: 0.0
            }),
            0xFF_FFFF
        );
    }
}
