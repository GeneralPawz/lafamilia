//! The plan as a 3D model: floors, walls with their openings, glass and
//! furniture, in metres, with `y` pointing up.
//!
//! A wall is drawn from inside its room only. Looking at a home from
//! outside, the walls towards the viewer are therefore not there, and the
//! rooms lie open like a doll's house. The tops of all walls are drawn, so
//! that the rooms stay told apart where a wall is not.

use crate::shapes::{GLASS, blocks};
use crate::{Furniture, OpeningKind, Plan, Room, fit_opening};

/// The slab between two storeys, in centimetres.
pub const STOREY_GAP: i32 = 30;

const DOOR_TOP: i32 = 200;
const WINDOW_SILL: i32 = 90;
const WINDOW_TOP: i32 = 210;

const WALL: [f32; 4] = [0.88, 0.86, 0.82, 1.0];
/// The top of a wall, where the home is cut open: it draws the plan's
/// lines into the model.
const CUT: [f32; 4] = [0.30, 0.29, 0.33, 1.0];
/// How wide the cut is, in centimetres, centred on the wall's line.
const CUT_WIDTH: f64 = 10.0;
/// How far the cut lies above the wall it closes, in metres: the wall's own
/// edge would show through it as a dotted line in the same plane.
const CUT_LIFT: f32 = 0.005;
/// What is looked for: a room's floor or a piece of furniture, and the
/// marker that floats above it.
pub const HIGHLIGHT: [f32; 4] = [1.0, 0.62, 0.0, 1.0];
/// The marker: how wide, how far above what it marks, and how tall.
const MARKER_WIDTH: f64 = 16.0;
const MARKER_GAP: i32 = 25;
const MARKER_HEIGHT: i32 = 60;
/// Floors take these in turn, so that neighbouring rooms can be told apart.
const FLOORS: [[f32; 4]; 6] = [
    [0.62, 0.46, 0.30, 1.0],
    [0.52, 0.55, 0.48, 1.0],
    [0.66, 0.56, 0.42, 1.0],
    [0.47, 0.52, 0.58, 1.0],
    [0.60, 0.50, 0.50, 1.0],
    [0.55, 0.58, 0.40, 1.0],
];

/// The triangles of one colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// Red, green, blue and opacity, each from 0 to 1.
    pub color: [f32; 4],
    /// Seen from both sides, as glass is.
    pub double_sided: bool,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl Part {
    /// A triangle that faces along `normal`, whichever way its corners run.
    fn triangle(&mut self, [a, b, c]: [[f32; 3]; 3], normal: [f32; 3]) {
        let (u, v) = (
            [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
            [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
        );
        let facing = (u[1] * v[2] - u[2] * v[1]) * normal[0]
            + (u[2] * v[0] - u[0] * v[2]) * normal[1]
            + (u[0] * v[1] - u[1] * v[0]) * normal[2];
        let first = self.positions.len() as u32;
        self.positions
            .extend(if facing >= 0.0 { [a, b, c] } else { [a, c, b] });
        self.normals.extend([normal; 3]);
        self.indices.extend([first, first + 1, first + 2]);
    }

    /// A flat four-sided face, its corners in order around it.
    fn quad(&mut self, [a, b, c, d]: [[f32; 3]; 4], normal: [f32; 3]) {
        self.triangle([a, b, c], normal);
        self.triangle([a, c, d], normal);
    }
}

/// A 3D model: a few parts, each of one colour.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    pub parts: Vec<Part>,
}

impl Model {
    fn part(&mut self, color: [f32; 4], double_sided: bool) -> &mut Part {
        let found = self
            .parts
            .iter()
            .position(|part| part.color == color && part.double_sided == double_sided);
        let index = found.unwrap_or_else(|| {
            self.parts.push(Part {
                color,
                double_sided,
                positions: Vec::new(),
                normals: Vec::new(),
                indices: Vec::new(),
            });
            self.parts.len() - 1
        });
        &mut self.parts[index]
    }

    /// The box around everything: its lowest and its highest corner.
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let mut points = self.parts.iter().flat_map(|part| &part.positions);
        let first = *points.next()?;
        Some(points.fold((first, first), |(mut low, mut high), p| {
            for axis in 0..3 {
                low[axis] = low[axis].min(p[axis]);
                high[axis] = high[axis].max(p[axis]);
            }
            (low, high)
        }))
    }
}

fn metres(centimetres: f64) -> f32 {
    (centimetres / 100.0) as f32
}

/// The model of a home, or of one storey of it. Storeys stand on top of
/// each other, each as high as the home's highest room plus the slab.
///
/// `highlight` names a room or a piece of furniture to stand out: it is
/// drawn in [`HIGHLIGHT`] with a marker above it.
pub fn model(plan: &Plan, only_level: Option<i32>, highlight: Option<&str>) -> Model {
    let storey = plan.rooms.iter().map(|room| room.height).max().unwrap_or(0) + STOREY_GAP;
    let mut model = Model::default();
    for (number, room) in plan.rooms.iter().enumerate() {
        if only_level.is_some_and(|level| level != room.level) {
            continue;
        }
        let base = f64::from(room.level) * f64::from(storey);
        let marked = highlight == Some(room.id.as_str());
        let color = if marked {
            HIGHLIGHT
        } else {
            FLOORS[number % FLOORS.len()]
        };
        floor(&mut model, room, base, color);
        if marked {
            let middle = room.outline.middle();
            marker(&mut model, (f64::from(middle.x), f64::from(middle.y)), base);
        }
        for wall in 0..room.outline.len() {
            wall_face(&mut model, room, wall, base);
        }
        for furniture in &room.furniture {
            let marked = highlight == Some(furniture.id.as_str());
            if marked {
                let at = (f64::from(furniture.at.x), f64::from(furniture.at.y));
                marker(&mut model, at, base + f64::from(furniture.height.max(1)));
            }
            piece(&mut model, furniture, base, marked);
        }
    }
    model
}

/// A piece of furniture, block by block; all of it in the signal colour
/// when it is what is looked for.
fn piece(model: &mut Model, furniture: &Furniture, base: f64, marked: bool) {
    let (sin, cos) = f64::from(furniture.turn).to_radians().sin_cos();
    let (width, depth) = (f64::from(furniture.width), f64::from(furniture.depth));
    let height = f64::from(furniture.height.max(1));
    for block in blocks(&furniture.shape) {
        let at = |x: f64, y: f64, z: f64| {
            let (x, y) = ((x - 0.5) * width, (y - 0.5) * depth);
            [
                metres(f64::from(furniture.at.x) + x * cos - y * sin),
                metres(base + z * height),
                metres(f64::from(furniture.at.y) + x * sin + y * cos),
            ]
        };
        let (x, y, z) = (block.x, block.y, block.z);
        let color = if marked { HIGHLIGHT } else { block.color };
        let part = model.part(color, false);
        let ring = |up: f64| {
            [
                at(x.0, y.0, up),
                at(x.1, y.0, up),
                at(x.1, y.1, up),
                at(x.0, y.1, up),
            ]
        };
        let (low, high) = (ring(z.0), ring(z.1));
        part.quad(high, [0.0, 1.0, 0.0]);
        if z.0 > 0.0 {
            part.quad(low, [0.0, -1.0, 0.0]);
        }
        let turned = |x: f64, y: f64| [(x * cos - y * sin) as f32, 0.0, (x * sin + y * cos) as f32];
        let outward = [
            turned(0.0, -1.0),
            turned(1.0, 0.0),
            turned(0.0, 1.0),
            turned(-1.0, 0.0),
        ];
        for side in 0..4 {
            let next = (side + 1) % 4;
            part.quad(
                [low[side], low[next], high[next], high[side]],
                outward[side],
            );
        }
    }
}

/// A small upright bar that floats above `at`, whose top stands `base`
/// centimetres up.
fn marker(model: &mut Model, at: (f64, f64), top: f64) {
    let half = MARKER_WIDTH / 2.0;
    let (low, high) = (
        metres(top + f64::from(MARKER_GAP)),
        metres(top + f64::from(MARKER_GAP + MARKER_HEIGHT)),
    );
    let corner = |i: usize| {
        let (dx, dy) = [(-half, -half), (half, -half), (half, half), (-half, half)][i % 4];
        (metres(at.0 + dx), metres(at.1 + dy))
    };
    let part = model.part(HIGHLIGHT, false);
    let ring = |y: f32| [0, 1, 2, 3].map(|i| [corner(i).0, y, corner(i).1]);
    let (bottom, top) = (ring(low), ring(high));
    part.quad([top[0], top[3], top[2], top[1]], [0.0, 1.0, 0.0]);
    part.quad(
        [bottom[0], bottom[1], bottom[2], bottom[3]],
        [0.0, -1.0, 0.0],
    );
    let outward = [
        [0.0, 0.0, -1.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [-1.0, 0.0, 0.0],
    ];
    for side in 0..4 {
        let next = (side + 1) % 4;
        part.quad(
            [bottom[side], top[side], top[next], bottom[next]],
            outward[side],
        );
    }
}

fn floor(model: &mut Model, room: &Room, base: f64, color: [f32; 4]) {
    let points = room.outline.points();
    let part = model.part(color, false);
    for triangle in room.outline.triangles() {
        part.triangle(
            triangle.map(|i| {
                [
                    metres(f64::from(points[i].x)),
                    metres(base),
                    metres(f64::from(points[i].y)),
                ]
            }),
            [0.0, 1.0, 0.0],
        );
    }
}

/// The inside of one wall, with holes where its doors and windows are and
/// glass in the windows.
fn wall_face(model: &mut Model, room: &Room, wall: usize, base: f64) {
    let (a, b) = room.outline.wall(wall);
    let length = a.distance(b);
    let (ux, uy) = (f64::from(b.x - a.x) / length, f64::from(b.y - a.y) / length);
    let (nx, ny) = room.outline.inward(wall);
    let normal = [nx as f32, 0.0, ny as f32];
    let height = f64::from(room.height.max(1));
    let at = |along: f64, up: f64| {
        [
            metres(f64::from(a.x) + ux * along),
            metres(base + up),
            metres(f64::from(a.y) + uy * along),
        ]
    };
    let face = |from: f64, to: f64, low: f64, high: f64| {
        [at(from, low), at(to, low), at(to, high), at(from, high)]
    };

    let mut openings: Vec<(f64, f64, OpeningKind)> = room
        .openings
        .iter()
        .filter(|opening| opening.wall == wall)
        .filter_map(|opening| {
            let (middle, width) = fit_opening(&room.outline, wall, opening.at, opening.width)?;
            let from = f64::from(middle - width / 2);
            Some((from, from + f64::from(width), opening.kind))
        })
        .collect();
    openings.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut done = 0.0;
    for (from, to, kind) in openings {
        if from < done {
            // It lies over the one before it: the earlier one stands.
            continue;
        }
        if from > done {
            model
                .part(WALL, false)
                .quad(face(done, from, 0.0, height), normal);
        }
        let (sill, top) = match kind {
            OpeningKind::Door => (0.0, f64::from(DOOR_TOP).min(height - 10.0)),
            OpeningKind::Window => (
                f64::from(WINDOW_SILL).min(height / 2.0),
                f64::from(WINDOW_TOP).min(height - 10.0),
            ),
        };
        if sill > 0.0 {
            model
                .part(WALL, false)
                .quad(face(from, to, 0.0, sill), normal);
        }
        if top < height {
            model
                .part(WALL, false)
                .quad(face(from, to, top, height), normal);
        }
        if kind == OpeningKind::Window {
            model
                // Seen from inside only, as its wall is: a pane of a wall
                // that is not drawn would hang in the air.
                .part(GLASS, false)
                .quad(face(from, to, sill, top), normal);
        }
        done = to;
    }
    if done < length {
        model
            .part(WALL, false)
            .quad(face(done, length, 0.0, height), normal);
    }

    // The cut goes on over doors and windows, and a little past the
    // corners, where it meets the next wall's.
    let half = CUT_WIDTH / 2.0;
    let edge = |along: f64, side: f64| {
        let [x, y, z] = at(along, height);
        [x + metres(nx * side), y + CUT_LIFT, z + metres(ny * side)]
    };
    model.part(CUT, false).quad(
        [
            edge(-half, -half),
            edge(length + half, -half),
            edge(length + half, half),
            edge(-half, half),
        ],
        [0.0, 1.0, 0.0],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Furniture, Opening, Outline, Point};

    fn room(level: i32) -> Room {
        Room {
            id: format!("room{level}"),
            level,
            outline: Outline::rectangle(Point::new(0, 0), 400, 300).unwrap(),
            height: 250,
            openings: Vec::new(),
            furniture: Vec::new(),
        }
    }

    /// The area of a part's triangles in square metres.
    fn area(part: &Part) -> f32 {
        part.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let [a, b, c] = [0, 1, 2].map(|i| part.positions[t[i] as usize]);
                let (u, v) = (
                    [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                    [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
                );
                let cross = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                cross.iter().map(|x| x * x).sum::<f32>().sqrt() / 2.0
            })
            .sum()
    }

    fn part(model: &Model, color: [f32; 4]) -> &Part {
        model.parts.iter().find(|part| part.color == color).unwrap()
    }

    #[test]
    fn an_empty_room_is_a_floor_and_four_walls() {
        let model = model(
            &Plan {
                rooms: vec![room(0)],
            },
            None,
            None,
        );
        // The floor, the walls, and the cut along their tops.
        assert_eq!(model.parts.len(), 3);
        assert!((area(part(&model, FLOORS[0])) - 12.0).abs() < 1e-3);
        assert!((area(part(&model, WALL)) - 14.0 * 2.5).abs() < 1e-3);
        assert_eq!(
            model.bounds(),
            Some(([-0.05, 0.0, -0.05], [4.05, 2.5 + CUT_LIFT, 3.05]))
        );
    }

    #[test]
    fn walls_face_into_their_room() {
        let model = model(
            &Plan {
                rooms: vec![room(0)],
            },
            None,
            None,
        );
        let walls = part(&model, WALL);
        for (position, normal) in walls.positions.iter().zip(&walls.normals) {
            // A step along the normal from any wall leads towards the middle.
            let to_middle = [2.0 - position[0], 1.5 - position[2]];
            assert!(to_middle[0] * normal[0] + to_middle[1] * normal[2] > 0.0);
        }
        for t in walls.indices.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|i| walls.positions[t[i] as usize]);
            let n = walls.normals[t[0] as usize];
            let (u, v) = (
                [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
            );
            let facing = (u[1] * v[2] - u[2] * v[1]) * n[0]
                + (u[2] * v[0] - u[0] * v[2]) * n[1]
                + (u[0] * v[1] - u[1] * v[0]) * n[2];
            assert!(
                facing > 0.0,
                "a triangle is seen from the side its normal names"
            );
        }
    }

    #[test]
    fn doors_and_windows_take_their_piece_out_of_the_wall() {
        let mut room = room(0);
        let opening = |id: &str, wall, kind| Opening {
            id: id.to_owned(),
            wall,
            at: 150,
            width: 100,
            kind,
        };
        room.openings = vec![
            opening("door", 0, OpeningKind::Door),
            opening("window", 2, OpeningKind::Window),
            // On a wall the room no longer has: left out.
            opening("lost", 7, OpeningKind::Door),
        ];
        let model = model(&Plan { rooms: vec![room] }, None, None);
        let hole = 1.0 * 2.0 + 1.0 * 1.2;
        assert!((area(part(&model, WALL)) - (35.0 - hole)).abs() < 1e-3);
        assert!((area(part(&model, GLASS)) - 1.2).abs() < 1e-3);
    }

    #[test]
    fn storeys_stand_on_each_other_and_can_be_shown_alone() {
        let mut upstairs = room(1);
        upstairs.furniture.push(Furniture {
            id: "bed".to_owned(),
            shape: "bed".to_owned(),
            at: Point::new(200, 150),
            width: 200,
            depth: 160,
            height: 50,
            turn: 90,
        });
        let plan = Plan {
            rooms: vec![room(0), upstairs],
        };
        let whole = model(&plan, None, None);
        assert!((whole.bounds().unwrap().1[1] - (2.8 + 2.5 + CUT_LIFT)).abs() < 1e-4);
        let top = model(&plan, Some(1), None);
        assert_eq!(top.bounds().unwrap().0[1], 2.8);
        // Turned a quarter, the bed is 1.6 m along x and 2 m along z, its
        // head towards the side that the turn put at the right.
        let wood = blocks("bed")[0].color;
        let xs = part(&top, wood).positions.iter().map(|p| p[0]);
        let (left, right) = (
            xs.clone().fold(f32::MAX, f32::min),
            xs.fold(f32::MIN, f32::max),
        );
        assert!(
            (left - 1.2).abs() < 1e-3 && (right - 2.816).abs() < 1e-3,
            "{left} {right}"
        );
    }

    #[test]
    fn what_is_looked_for_stands_out() {
        let mut room = room(0);
        room.furniture.push(Furniture {
            id: "shelf".to_owned(),
            shape: "shelf".to_owned(),
            at: Point::new(100, 100),
            width: 80,
            depth: 40,
            height: 200,
            turn: 0,
        });
        let plan = Plan { rooms: vec![room] };
        assert!(
            model(&plan, None, None)
                .parts
                .iter()
                .all(|p| p.color != HIGHLIGHT)
        );
        let shelf = model(&plan, None, Some("shelf"));
        let marked = part(&shelf, HIGHLIGHT);
        // The shelf and its marker, which floats above it.
        let top = marked
            .positions
            .iter()
            .map(|p| p[1])
            .fold(f32::MIN, f32::max);
        assert!((top - (2.0 + 0.25 + 0.6)).abs() < 1e-4);
        let floor = model(&plan, None, Some("room0"));
        assert!(part(&floor, HIGHLIGHT).normals.iter().any(|n| n[1] == 1.0));
    }
}
