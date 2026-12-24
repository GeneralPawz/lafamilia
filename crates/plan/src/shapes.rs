//! What pieces of furniture look like: a few blocks each, enough to tell a
//! bed from a table at a glance.
//!
//! A block is given in fractions of the piece's own box: `x` along its
//! width, `y` along its depth from the back (0, which stands against the
//! wall) to the front, `z` upwards. A few reach over the box a little, such
//! as a headboard.

pub(crate) type Color = [f32; 4];

const WOOD: Color = [0.56, 0.40, 0.26, 1.0];
const LIGHT_WOOD: Color = [0.74, 0.58, 0.40, 1.0];
const DARK_WOOD: Color = [0.38, 0.26, 0.17, 1.0];
const LINEN: Color = [0.93, 0.92, 0.89, 1.0];
const BLANKET: Color = [0.38, 0.48, 0.70, 1.0];
const FABRIC: Color = [0.33, 0.52, 0.47, 1.0];
const CUSHION: Color = [0.42, 0.62, 0.56, 1.0];
const WHITE: Color = [0.91, 0.92, 0.93, 1.0];
const CERAMIC: Color = [0.96, 0.97, 0.98, 1.0];
const METAL: Color = [0.68, 0.70, 0.73, 1.0];
const DARK: Color = [0.16, 0.17, 0.20, 1.0];
const WATER: Color = [0.58, 0.78, 0.86, 1.0];
const LEAF: Color = [0.27, 0.54, 0.28, 1.0];
const YOUNG_LEAF: Color = [0.42, 0.66, 0.34, 1.0];
const CLAY: Color = [0.72, 0.43, 0.31, 1.0];
const CARDBOARD: Color = [0.78, 0.63, 0.44, 1.0];
const TAPE: Color = [0.88, 0.78, 0.62, 1.0];
const RED: Color = [0.72, 0.32, 0.27, 1.0];
const BLUE: Color = [0.28, 0.42, 0.62, 1.0];
const YELLOW: Color = [0.86, 0.68, 0.30, 1.0];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Block {
    pub x: (f64, f64),
    pub y: (f64, f64),
    pub z: (f64, f64),
    pub color: Color,
}

const fn block(x: (f64, f64), y: (f64, f64), z: (f64, f64), color: Color) -> Block {
    Block { x, y, z, color }
}

/// Four legs under something, `t` thick, up to `top`.
fn legs(t: f64, top: f64, color: Color) -> [Block; 4] {
    let ends = [(0.02, 0.02 + t), (0.98 - t, 0.98)];
    [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(i, j)| block(ends[i], ends[j], (0.0, top), color))
}

/// A closed body with a front of `color` panels on it, side by side or
/// above each other.
fn cabinet(body: Color, front: Color, columns: usize, rows: usize) -> Vec<Block> {
    let mut blocks = vec![block((0.0, 1.0), (0.0, 0.94), (0.0, 1.0), body)];
    let (gap_x, gap_z) = (0.02, 0.02);
    let (wide, tall) = (0.96 / columns as f64, 0.94 / rows as f64);
    for column in 0..columns {
        for row in 0..rows {
            let x = 0.02 + wide * column as f64;
            let z = 0.04 + tall * row as f64;
            blocks.push(block(
                (x + gap_x / 2.0, x + wide - gap_x / 2.0),
                (0.94, 1.0),
                (z + gap_z / 2.0, z + tall - gap_z / 2.0),
                front,
            ));
        }
    }
    blocks
}

pub(crate) fn blocks(shape: &str) -> Vec<Block> {
    match shape {
        "bed" | "single_bed" => {
            let mut blocks = vec![
                block((0.0, 1.0), (0.0, 1.0), (0.12, 0.5), WOOD),
                block((0.0, 1.0), (-0.01, 0.03), (0.0, 1.8), WOOD),
                block((0.03, 0.97), (0.03, 0.98), (0.5, 0.92), LINEN),
                block((0.01, 0.99), (0.36, 0.99), (0.55, 1.0), BLANKET),
            ];
            let pillows: &[(f64, f64)] = if shape == "bed" {
                &[(0.08, 0.47), (0.53, 0.92)]
            } else {
                &[(0.14, 0.86)]
            };
            blocks.extend(
                pillows
                    .iter()
                    .map(|x| block(*x, (0.06, 0.26), (0.92, 1.12), CERAMIC)),
            );
            blocks
        }
        "cot" => vec![
            block((0.04, 0.96), (0.03, 0.97), (0.3, 0.45), LINEN),
            block((0.08, 0.92), (0.45, 0.95), (0.45, 0.5), YELLOW),
            block((0.0, 0.05), (0.0, 1.0), (0.0, 1.0), LIGHT_WOOD),
            block((0.95, 1.0), (0.0, 1.0), (0.0, 1.0), LIGHT_WOOD),
            block((0.0, 1.0), (0.0, 0.03), (0.0, 1.0), LIGHT_WOOD),
            block((0.0, 1.0), (0.97, 1.0), (0.0, 0.8), LIGHT_WOOD),
        ],
        "sofa" | "armchair" => {
            let arm = if shape == "sofa" { 0.1 } else { 0.18 };
            let mut blocks = vec![
                block((0.0, 1.0), (0.0, 1.0), (0.06, 0.42), FABRIC),
                block((0.0, 1.0), (0.0, 0.26), (0.42, 1.0), FABRIC),
                block((0.0, arm), (0.26, 1.0), (0.42, 0.72), FABRIC),
                block((1.0 - arm, 1.0), (0.26, 1.0), (0.42, 0.72), FABRIC),
            ];
            let seats = if shape == "sofa" { 2 } else { 1 };
            let wide = (1.0 - 2.0 * arm) / f64::from(seats);
            for seat in 0..seats {
                let x = arm + wide * f64::from(seat);
                blocks.push(block(
                    (x + 0.008, x + wide - 0.008),
                    (0.27, 0.98),
                    (0.42, 0.56),
                    CUSHION,
                ));
            }
            blocks
        }
        "table" => {
            let mut blocks = vec![block((0.0, 1.0), (0.0, 1.0), (0.93, 1.0), LIGHT_WOOD)];
            blocks.extend(legs(0.06, 0.93, WOOD));
            blocks
        }
        "desk" => vec![
            block((0.0, 1.0), (0.0, 1.0), (0.94, 1.0), LIGHT_WOOD),
            block((0.02, 0.05), (0.05, 0.95), (0.0, 0.94), WHITE),
            block((0.68, 0.98), (0.05, 0.92), (0.05, 0.94), WHITE),
            block((0.7, 0.96), (0.92, 0.95), (0.52, 0.9), LINEN),
            block((0.7, 0.96), (0.92, 0.95), (0.08, 0.48), LINEN),
            block((0.18, 0.5), (0.2, 0.26), (1.02, 1.4), DARK),
        ],
        "chair" => {
            let mut blocks = vec![
                block((0.0, 1.0), (0.0, 1.0), (0.46, 0.52), LIGHT_WOOD),
                block((0.04, 0.96), (0.0, 0.1), (0.6, 1.0), LIGHT_WOOD),
            ];
            blocks.extend(legs(0.1, 0.46, WOOD));
            blocks
        }
        "wardrobe" => cabinet(DARK_WOOD, WOOD, 2, 1),
        "dresser" => cabinet(DARK_WOOD, LIGHT_WOOD, 1, 3),
        "cupboard" => {
            let mut blocks = cabinet(LINEN, WHITE, 1, 2);
            blocks.push(block((0.0, 1.0), (0.0, 1.02), (1.0, 1.03), WOOD));
            blocks
        }
        "shelf" => {
            let mut blocks = vec![
                block((0.0, 0.04), (0.0, 1.0), (0.0, 1.0), WOOD),
                block((0.96, 1.0), (0.0, 1.0), (0.0, 1.0), WOOD),
                block((0.04, 0.96), (0.0, 0.06), (0.0, 1.0), DARK_WOOD),
            ];
            for board in 0..=5 {
                let z = f64::from(board) * 0.19;
                blocks.push(block((0.04, 0.96), (0.06, 0.98), (z, z + 0.018), WOOD));
            }
            // A few things on it.
            for (x, z, tall, color) in [
                (0.08, 0.018, 0.13, CARDBOARD),
                (0.5, 0.018, 0.11, BLUE),
                (0.12, 0.208, 0.14, RED),
                (0.3, 0.208, 0.12, YELLOW),
                (0.55, 0.398, 0.14, BLUE),
                (0.1, 0.588, 0.12, LEAF),
                (0.62, 0.588, 0.13, RED),
                (0.3, 0.778, 0.1, LINEN),
            ] {
                blocks.push(block((x, x + 0.28), (0.12, 0.8), (z, z + tall), color));
            }
            blocks
        }
        "fridge" => vec![
            block((0.0, 1.0), (0.0, 0.94), (0.0, 1.0), METAL),
            block((0.01, 0.99), (0.94, 1.0), (0.02, 0.36), WHITE),
            block((0.01, 0.99), (0.94, 1.0), (0.375, 0.99), WHITE),
            block((0.08, 0.13), (1.0, 1.05), (0.45, 0.75), DARK),
            block((0.08, 0.13), (1.0, 1.05), (0.18, 0.32), DARK),
        ],
        "stove" => {
            let mut blocks = vec![
                block((0.0, 1.0), (0.0, 0.96), (0.0, 0.98), WHITE),
                block((0.0, 1.0), (0.0, 1.0), (0.98, 1.0), DARK),
                block((0.12, 0.88), (0.96, 1.0), (0.18, 0.66), DARK),
                block((0.12, 0.88), (1.0, 1.05), (0.72, 0.75), METAL),
            ];
            for (x, y) in [(0.12, 0.14), (0.58, 0.14), (0.12, 0.58), (0.58, 0.58)] {
                blocks.push(block((x, x + 0.3), (y, y + 0.3), (1.0, 1.008), METAL));
            }
            blocks
        }
        "dishwasher" => vec![
            block((0.0, 1.0), (0.0, 0.96), (0.0, 1.0), METAL),
            block((0.01, 0.99), (0.96, 1.0), (0.08, 0.84), WHITE),
            block((0.01, 0.99), (0.96, 1.0), (0.86, 0.99), DARK),
        ],
        "washer" => vec![
            block((0.0, 1.0), (0.0, 0.97), (0.0, 1.0), WHITE),
            block((0.2, 0.8), (0.97, 1.0), (0.18, 0.72), METAL),
            block((0.28, 0.72), (1.0, 1.02), (0.25, 0.65), DARK),
            block((0.05, 0.95), (0.97, 1.0), (0.82, 0.95), METAL),
        ],
        "sink" => vec![
            block((0.0, 1.0), (0.0, 1.0), (0.0, 0.94), WHITE),
            block((0.0, 1.0), (0.0, 1.0), (0.94, 1.0), METAL),
            block((0.14, 0.86), (0.26, 0.9), (0.99, 1.004), WATER),
            block((0.47, 0.53), (0.08, 0.16), (1.0, 1.25), METAL),
            block((0.47, 0.53), (0.16, 0.44), (1.21, 1.25), METAL),
        ],
        "tub" => vec![
            block((0.0, 1.0), (0.0, 0.1), (0.0, 1.0), CERAMIC),
            block((0.0, 1.0), (0.9, 1.0), (0.0, 1.0), CERAMIC),
            block((0.0, 0.05), (0.1, 0.9), (0.0, 1.0), CERAMIC),
            block((0.95, 1.0), (0.1, 0.9), (0.0, 1.0), CERAMIC),
            block((0.05, 0.95), (0.1, 0.9), (0.0, 0.72), WATER),
        ],
        "shower" => vec![
            block((0.0, 1.0), (0.0, 1.0), (0.0, 0.05), CERAMIC),
            block((0.08, 0.12), (0.04, 0.08), (0.05, 1.0), METAL),
            block((0.04, 0.3), (0.06, 0.3), (0.98, 1.0), METAL),
            block((0.98, 1.0), (0.0, 1.0), (0.05, 0.95), GLASS),
            block((0.0, 1.0), (0.98, 1.0), (0.05, 0.95), GLASS),
        ],
        "toilet" => vec![
            block((0.0, 1.0), (0.0, 0.26), (0.0, 1.9), CERAMIC),
            block((0.12, 0.88), (0.26, 0.92), (0.0, 0.92), CERAMIC),
            block((0.05, 0.95), (0.26, 1.0), (0.92, 1.0), WHITE),
        ],
        "tv" => vec![
            block((0.0, 1.0), (0.0, 1.0), (0.0, 0.6), WOOD),
            block((0.4, 0.6), (0.4, 0.6), (0.6, 0.68), DARK),
            block((0.08, 0.92), (0.44, 0.56), (0.68, 1.9), DARK),
        ],
        "plant" => vec![
            block((0.22, 0.78), (0.22, 0.78), (0.0, 0.3), CLAY),
            block((0.45, 0.55), (0.45, 0.55), (0.3, 0.55), DARK_WOOD),
            block((0.1, 0.8), (0.2, 0.9), (0.45, 0.78), LEAF),
            block((0.25, 0.95), (0.05, 0.7), (0.58, 0.9), YOUNG_LEAF),
            block((0.2, 0.7), (0.25, 0.75), (0.78, 1.05), LEAF),
        ],
        "box" => vec![
            block((0.0, 1.0), (0.0, 1.0), (0.0, 1.0), CARDBOARD),
            block((0.44, 0.56), (0.0, 1.0), (1.0, 1.005), TAPE),
        ],
        _ => vec![block((0.0, 1.0), (0.0, 1.0), (0.0, 1.0), WOOD)],
    }
}

pub(crate) const GLASS: Color = [0.62, 0.80, 0.92, 0.30];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_block_has_a_volume_and_stays_near_its_box() {
        for shape in [
            "bed",
            "single_bed",
            "cot",
            "sofa",
            "armchair",
            "table",
            "desk",
            "chair",
            "wardrobe",
            "shelf",
            "dresser",
            "cupboard",
            "fridge",
            "stove",
            "dishwasher",
            "washer",
            "sink",
            "tub",
            "shower",
            "toilet",
            "tv",
            "plant",
            "box",
            "something new",
        ] {
            let blocks = blocks(shape);
            assert!(!blocks.is_empty(), "{shape}");
            for block in blocks {
                for (low, high) in [block.x, block.y, block.z] {
                    assert!(low < high, "{shape}: {block:?}");
                    assert!(low >= -0.05 && high <= 2.0, "{shape}: {block:?}");
                }
                assert!(block.x.1 <= 1.05 && block.y.1 <= 1.06 && block.z.0 >= 0.0);
            }
        }
    }
}
