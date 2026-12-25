//! What a finger on the plan means: what it touches, and where a dragged
//! corner, wall or room comes to rest.

use crate::{GRID, Outline, Plan, Point, Room};

/// What is at a point of the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    Corner {
        room: String,
        corner: usize,
    },
    Opening {
        room: String,
        id: String,
    },
    Furniture {
        room: String,
        id: String,
    },
    /// A wall, and how far along it from its first corner.
    Wall {
        room: String,
        wall: usize,
        at: i32,
    },
    Room {
        room: String,
    },
    Nothing,
}

/// The point of the wall from `a` to `b` nearest to `p`: how far along the
/// wall it is, and how far from `p`.
fn nearest_on(a: Point, b: Point, p: Point) -> (f64, f64) {
    let (dx, dy) = (f64::from(b.x - a.x), f64::from(b.y - a.y));
    let length = dx.hypot(dy);
    let along =
        ((f64::from(p.x - a.x) * dx + f64::from(p.y - a.y) * dy) / length).clamp(0.0, length);
    let (x, y) = (
        f64::from(a.x) + dx / length * along,
        f64::from(a.y) + dy / length * along,
    );
    (along, (f64::from(p.x) - x).hypot(f64::from(p.y) - y))
}

fn point_on(a: Point, b: Point, along: f64) -> Point {
    let t = along / a.distance(b);
    Point::new(
        (f64::from(a.x) + t * f64::from(b.x - a.x)).round() as i32,
        (f64::from(a.y) + t * f64::from(b.y - a.y)).round() as i32,
    )
}

/// The wall of a room nearest to a point: its number, how far along it,
/// and how far away it is.
pub fn nearest_wall(outline: &Outline, point: Point) -> (usize, i32, f64) {
    (0..outline.len())
        .map(|wall| {
            let (a, b) = outline.wall(wall);
            let (along, away) = nearest_on(a, b, point);
            (wall, along.round() as i32, away)
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .expect("an outline has walls")
}

/// Where on a wall an opening of some width fits, nearest to where it is
/// wanted: its middle and its width, or nothing when the wall is too short
/// for any opening.
pub fn fit_opening(outline: &Outline, wall: usize, at: i32, width: i32) -> Option<(i32, i32)> {
    const EDGE: i32 = 5;
    const NARROWEST: i32 = 40;
    if wall >= outline.len() {
        return None;
    }
    let length = outline.wall_length(wall).floor() as i32;
    let width = width.min(length - 2 * EDGE);
    if width < NARROWEST {
        return None;
    }
    let half = width / 2;
    Some((at.clamp(EDGE + half, length - EDGE - (width - half)), width))
}

/// What is at `point` on a storey, within `reach`. Corners come before
/// doors and windows, those before furniture, walls and floors. Where two
/// rooms share a corner or a wall, the room in `prefer` wins. Inside a room
/// the reach ends at a quarter of its narrower side: the middle of a small
/// room on a small screen is the room, not one of its walls.
pub fn hit(plan: &Plan, level: i32, point: Point, reach: i32, prefer: Option<&str>) -> Hit {
    let mut rooms: Vec<&Room> = plan
        .rooms
        .iter()
        .filter(|room| room.level == level)
        .collect();
    rooms.sort_by_key(|room| Some(room.id.as_str()) != prefer);
    let reach = rooms
        .iter()
        .find(|room| room.outline.contains(point))
        .map_or(f64::from(reach), |room| {
            let (from, to) = room.outline.bounds();
            f64::from(reach).min(f64::from((to.x - from.x).min(to.y - from.y)) / 4.0)
        });
    // `min_by` keeps the first of equals, which is the preferred room's.
    let corner = rooms
        .iter()
        .flat_map(|room| {
            room.outline
                .points()
                .iter()
                .enumerate()
                .map(move |(corner, at)| (room, corner, at.distance(point)))
        })
        .filter(|(_, _, away)| *away <= reach)
        .min_by(|a, b| a.2.total_cmp(&b.2));
    if let Some((room, corner, _)) = corner {
        return Hit::Corner {
            room: room.id.clone(),
            corner,
        };
    }
    for room in &rooms {
        for opening in &room.openings {
            if opening.wall >= room.outline.len() {
                continue;
            }
            let (a, b) = room.outline.wall(opening.wall);
            let (along, away) = nearest_on(a, b, point);
            if away <= reach
                && (along - f64::from(opening.at)).abs() <= f64::from(opening.width) / 2.0
            {
                return Hit::Opening {
                    room: room.id.clone(),
                    id: opening.id.clone(),
                };
            }
        }
    }
    for room in &rooms {
        // The last placed lies on top.
        if let Some(furniture) = room.furniture.iter().rev().find(|f| f.covers(point)) {
            return Hit::Furniture {
                room: room.id.clone(),
                id: furniture.id.clone(),
            };
        }
    }
    let wall = rooms
        .iter()
        .map(|room| (room, nearest_wall(&room.outline, point)))
        .filter(|(_, (_, _, away))| *away <= reach)
        .min_by(|a, b| a.1.2.total_cmp(&b.1.2));
    if let Some((room, (wall, at, _))) = wall {
        return Hit::Wall {
            room: room.id.clone(),
            wall,
            at,
        };
    }
    rooms
        .iter()
        .find(|room| room.outline.contains(point))
        .map_or(Hit::Nothing, |room| Hit::Room {
            room: room.id.clone(),
        })
}

fn to_grid(value: i32) -> i32 {
    (f64::from(value) / f64::from(GRID)).round() as i32 * GRID
}

/// The other rooms of the storey that `room` is on.
fn neighbours<'a>(plan: &'a Plan, room: &'a Room) -> impl Iterator<Item = &'a Room> + Clone {
    plan.rooms
        .iter()
        .filter(move |other| other.level == room.level && other.id != room.id)
}

/// The candidate nearest to `value` within `reach`, or the grid.
fn settle(value: i32, candidates: impl Iterator<Item = i32>, reach: i32) -> i32 {
    candidates
        .filter(|c| (c - value).abs() <= reach)
        .min_by_key(|c| (c - value).abs())
        .unwrap_or_else(|| to_grid(value))
}

/// Where a dragged corner comes to rest. It jumps onto a corner of another
/// room, else onto another room's wall, else each of its coordinates lines
/// up with a corner nearby (its own room's too, which makes right angles),
/// else it takes the grid.
pub fn snap_corner(plan: &Plan, room: &str, corner: usize, to: Point, reach: i32) -> Point {
    let Some(room) = plan.room(room) else {
        return to;
    };
    let others = neighbours(plan, room);
    let nearest = others
        .clone()
        .flat_map(|other| other.outline.points().iter().copied())
        .map(|p| (p, p.distance(to)))
        .filter(|(_, away)| *away <= f64::from(reach))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((point, _)) = nearest {
        return point;
    }
    let own = room
        .outline
        .points()
        .iter()
        .enumerate()
        .filter(move |(i, _)| *i != corner)
        .map(|(_, p)| *p);
    let lined = Point::new(
        settle(to.x, own.clone().map(|p| p.x), reach),
        settle(to.y, own.clone().map(|p| p.y), reach),
    );
    // A corner that makes right angles with its own room stays there and
    // only slides onto the other room's wall along the free direction.
    let on_wall = others
        .clone()
        .flat_map(|other| (0..other.outline.len()).map(move |wall| other.outline.wall(wall)))
        .map(|(a, b)| {
            let (along, away) = nearest_on(a, b, lined);
            (point_on(a, b, along), away)
        })
        .filter(|(_, away)| *away <= f64::from(reach))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((point, _)) = on_wall {
        return point;
    }
    let all = others
        .flat_map(|other| other.outline.points().iter().copied())
        .chain(own);
    Point::new(
        settle(to.x, all.clone().map(|p| p.x), reach),
        settle(to.y, all.map(|p| p.y), reach),
    )
}

/// How far a dragged wall moves. A wall moves square to itself; an upright
/// or level wall lines up with corners nearby or takes the grid.
pub fn snap_wall(plan: &Plan, room: &str, wall: usize, dx: i32, dy: i32, reach: i32) -> (i32, i32) {
    let Some(room) = plan.room(room) else {
        return (0, 0);
    };
    if wall >= room.outline.len() {
        return (0, 0);
    }
    let (a, b) = room.outline.wall(wall);
    let n = room.outline.len();
    let corners = neighbours(plan, room)
        .flat_map(|other| other.outline.points().iter().copied())
        .chain(
            room.outline
                .points()
                .iter()
                .enumerate()
                .filter(move |(i, _)| *i != wall && *i != (wall + 1) % n)
                .map(|(_, p)| *p),
        );
    if a.x == b.x {
        (settle(a.x + dx, corners.map(|p| p.x), reach) - a.x, 0)
    } else if a.y == b.y {
        (0, settle(a.y + dy, corners.map(|p| p.y), reach) - a.y)
    } else {
        let (nx, ny) = room.outline.inward(wall);
        let step = f64::from(dx) * nx + f64::from(dy) * ny;
        ((step * nx).round() as i32, (step * ny).round() as i32)
    }
}

/// How far a dragged room moves. One of its corners jumps onto a corner of
/// another room; else its corners line up with corners nearby, each
/// direction by itself; else the room takes the grid.
pub fn snap_room(plan: &Plan, room: &str, dx: i32, dy: i32, reach: i32) -> (i32, i32) {
    let Some(room) = plan.room(room) else {
        return (0, 0);
    };
    let others: Vec<Point> = neighbours(plan, room)
        .flat_map(|other| other.outline.points().iter().copied())
        .collect();
    let moved: Vec<Point> = room
        .outline
        .points()
        .iter()
        .map(|p| Point::new(p.x + dx, p.y + dy))
        .collect();
    let pairs = || {
        moved
            .iter()
            .flat_map(|m| others.iter().map(move |o| (*m, *o)))
    };
    let onto = pairs()
        .map(|(m, o)| (m, o, m.distance(o)))
        .filter(|(_, _, away)| *away <= f64::from(reach))
        .min_by(|a, b| a.2.total_cmp(&b.2));
    if let Some((m, o, _)) = onto {
        return (dx + o.x - m.x, dy + o.y - m.y);
    }
    let first = moved[0];
    let line_up = |pick: fn(Point) -> i32| {
        pairs()
            .map(|(m, o)| pick(o) - pick(m))
            .filter(|step| step.abs() <= reach)
            .min_by_key(|step| step.abs())
            .unwrap_or_else(|| to_grid(pick(first)) - pick(first))
    };
    (dx + line_up(|p| p.x), dy + line_up(|p| p.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Furniture, Opening, OpeningKind};

    fn room(id: &str, x: i32, y: i32, width: i32, depth: i32) -> Room {
        Room {
            id: id.to_owned(),
            level: 0,
            outline: Outline::rectangle(Point::new(x, y), width, depth).unwrap(),
            height: 250,
            openings: Vec::new(),
            furniture: Vec::new(),
        }
    }

    fn two_rooms() -> Plan {
        let mut kitchen = room("kitchen", 0, 0, 400, 300);
        kitchen.openings.push(Opening {
            id: "door".to_owned(),
            wall: 2,
            at: 200,
            width: 90,
            kind: OpeningKind::Door,
        });
        kitchen.furniture.push(Furniture {
            id: "table".to_owned(),
            shape: "table".to_owned(),
            at: Point::new(100, 100),
            width: 120,
            depth: 80,
            height: 75,
            turn: 90,
        });
        Plan {
            rooms: vec![kitchen, room("hall", 400, 0, 200, 300)],
        }
    }

    #[test]
    fn a_touch_finds_what_is_under_it() {
        let plan = two_rooms();
        let at = |x, y, prefer| hit(&plan, 0, Point::new(x, y), 15, prefer);
        assert_eq!(
            at(5, 5, None),
            Hit::Corner {
                room: "kitchen".into(),
                corner: 0
            }
        );
        // The corner that both rooms have belongs to the one in hand.
        assert_eq!(
            at(400, 0, Some("hall")),
            Hit::Corner {
                room: "hall".into(),
                corner: 0
            }
        );
        assert_eq!(
            at(400, 0, None),
            Hit::Corner {
                room: "kitchen".into(),
                corner: 1
            }
        );
        assert_eq!(
            at(210, 295, None),
            Hit::Opening {
                room: "kitchen".into(),
                id: "door".into()
            }
        );
        // The table is turned: 80 wide and 120 deep on the plan.
        assert_eq!(
            at(135, 150, None),
            Hit::Furniture {
                room: "kitchen".into(),
                id: "table".into()
            }
        );
        assert_eq!(
            at(150, 135, None),
            Hit::Room {
                room: "kitchen".into()
            }
        );
        assert_eq!(
            at(50, 290, None),
            Hit::Wall {
                room: "kitchen".into(),
                wall: 2,
                at: 350
            }
        );
        assert_eq!(
            at(500, 150, None),
            Hit::Room {
                room: "hall".into()
            }
        );
        // Zoomed out a finger reaches a metre: the middle of the hall, two
        // metres wide, is the hall all the same, and its edge still a wall.
        let far = |x, y| hit(&plan, 0, Point::new(x, y), 100, None);
        assert_eq!(
            far(500, 150),
            Hit::Room {
                room: "hall".into()
            }
        );
        assert!(matches!(far(570, 150), Hit::Wall { room, .. } if room == "hall"));
        assert!(matches!(far(690, 150), Hit::Wall { room, .. } if room == "hall"));
        assert_eq!(at(900, 900, None), Hit::Nothing);
        assert_eq!(hit(&plan, 1, Point::new(200, 150), 15, None), Hit::Nothing);
    }

    #[test]
    fn a_dragged_corner_finds_its_place() {
        let mut plan = two_rooms();
        plan.rooms.push(room("bath", 0, 400, 300, 200));
        // Onto another room's corner.
        assert_eq!(
            snap_corner(&plan, "bath", 1, Point::new(390, 310), 20),
            Point::new(400, 300)
        );
        // Onto another room's wall, keeping its own right angle.
        assert_eq!(
            snap_corner(&plan, "bath", 1, Point::new(308, 310), 20),
            Point::new(300, 300)
        );
        // In line with its own neighbours.
        assert_eq!(
            snap_corner(&plan, "hall", 2, Point::new(790, 290), 20),
            Point::new(790, 300)
        );
        // On the grid when nothing is near.
        assert_eq!(
            snap_corner(&plan, "hall", 2, Point::new(793, 448), 20),
            Point::new(795, 450)
        );
    }

    #[test]
    fn a_dragged_wall_moves_square_to_itself() {
        let plan = two_rooms();
        // The hall's right wall, pulled out and a little down.
        assert_eq!(snap_wall(&plan, "hall", 1, 97, 30, 20), (95, 0));
        // The kitchen's bottom wall lines up with nothing and takes the grid.
        assert_eq!(snap_wall(&plan, "kitchen", 2, 40, 52, 20), (0, 50));
    }

    #[test]
    fn a_dragged_room_docks_onto_its_neighbour() {
        let mut plan = two_rooms();
        plan.rooms.push(room("bath", 1000, 1000, 300, 200));
        // Its top left corner comes near the kitchen's bottom left one.
        assert_eq!(snap_room(&plan, "bath", -990, -712, 20), (-1000, -700));
        // Far from everything: the grid.
        assert_eq!(snap_room(&plan, "bath", 502, 3, 20), (500, 5));
    }

    #[test]
    fn an_opening_stays_on_its_wall() {
        let outline = Outline::rectangle(Point::new(0, 0), 400, 100).unwrap();
        assert_eq!(fit_opening(&outline, 0, 200, 90), Some((200, 90)));
        assert_eq!(fit_opening(&outline, 0, 0, 90), Some((50, 90)));
        assert_eq!(fit_opening(&outline, 0, 999, 90), Some((350, 90)));
        // A wide window on a short wall gets narrower.
        assert_eq!(fit_opening(&outline, 1, 50, 150), Some((50, 90)));
        assert_eq!(fit_opening(&outline, 9, 50, 90), None);
        let closet = Outline::rectangle(Point::new(0, 0), 400, 45).unwrap();
        assert_eq!(fit_opening(&closet, 1, 20, 90), None);
    }
}
