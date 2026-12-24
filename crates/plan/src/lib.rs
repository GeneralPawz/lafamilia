//! A home's floor plan.
//!
//! Lengths are whole centimetres. On the plan `x` grows to the right and
//! `y` downwards, as on a screen. A room is its outline; doors and windows
//! sit on the outline's walls; furniture stands in a room.
//!
//! Nothing here knows about records, screens or files: the core turns
//! records into a [`Plan`], the apps draw it, and [`model`] gives the same
//! plan as a 3D model.

mod edit;
mod glb;
mod mesh;
mod outline;
mod shapes;

pub use edit::{Hit, fit_opening, hit, nearest_wall, snap_corner, snap_room, snap_wall};
pub use glb::glb;
pub use mesh::{HIGHLIGHT, Model, Part, STOREY_GAP, model};
pub use outline::{MAX_CORNERS, MIN_WALL, Outline};

/// The grid that free points settle on, in centimetres.
pub const GRID: i32 = 5;

/// How far from zero a coordinate may be: a kilometre.
pub const LIMIT: i32 = 100_000;

/// A point on the plan, in centimetres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    pub(crate) fn distance(self, other: Self) -> f64 {
        f64::from(self.x - other.x).hypot(f64::from(self.y - other.y))
    }
}

/// Why an outline or an edit is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    #[error("a room has 3 to {MAX_CORNERS} corners")]
    Corners,
    #[error("a wall is at least {MIN_WALL} cm long")]
    ShortWall,
    #[error("a room's walls do not cross or touch each other")]
    Crossing,
    #[error("a room encloses an area")]
    Flat,
    #[error("the plan ends a kilometre from its middle")]
    TooFar,
    #[error("there is no such corner or wall")]
    NoSuch,
}

/// What an opening in a wall is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpeningKind {
    Door,
    Window,
}

/// A door or a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    pub id: String,
    /// The wall it sits on: the one from corner `wall` to the next.
    pub wall: usize,
    /// From the wall's first corner to the opening's middle.
    pub at: i32,
    pub width: i32,
    pub kind: OpeningKind,
}

/// A piece of furniture: a box standing on the floor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Furniture {
    pub id: String,
    /// Which kind of thing, as the apps' icons and the model's colours know it.
    pub shape: String,
    /// The middle of the box.
    pub at: Point,
    pub width: i32,
    pub depth: i32,
    pub height: i32,
    /// Turned clockwise on the plan, in degrees.
    pub turn: i32,
}

impl Furniture {
    /// The box's four corners on the plan.
    pub fn corners(&self) -> [(f64, f64); 4] {
        let (sin, cos) = f64::from(self.turn).to_radians().sin_cos();
        let (w, d) = (f64::from(self.width) / 2.0, f64::from(self.depth) / 2.0);
        [(-w, -d), (w, -d), (w, d), (-w, d)].map(|(x, y)| {
            (
                f64::from(self.at.x) + x * cos - y * sin,
                f64::from(self.at.y) + x * sin + y * cos,
            )
        })
    }

    /// Whether a point of the plan is on the box.
    pub fn covers(&self, point: Point) -> bool {
        let (sin, cos) = f64::from(self.turn).to_radians().sin_cos();
        let (x, y) = (
            f64::from(point.x - self.at.x),
            f64::from(point.y - self.at.y),
        );
        let (along, across) = (x * cos + y * sin, -x * sin + y * cos);
        along.abs() <= f64::from(self.width) / 2.0 && across.abs() <= f64::from(self.depth) / 2.0
    }
}

/// A room with what is in its walls and on its floor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    pub id: String,
    /// The storey: 0 is the ground floor.
    pub level: i32,
    pub outline: Outline,
    /// From floor to ceiling.
    pub height: i32,
    pub openings: Vec<Opening>,
    pub furniture: Vec<Furniture>,
}

/// Every room of a home.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    pub rooms: Vec<Room>,
}

impl Plan {
    pub fn room(&self, id: &str) -> Option<&Room> {
        self.rooms.iter().find(|room| room.id == id)
    }

    /// Where a new room of the given size goes on a storey: to the right
    /// of what is there, wall to wall, so that nothing has to be moved
    /// before it can be seen.
    pub fn free_spot(&self, level: i32) -> Point {
        let mut spot: Option<Point> = None;
        for room in self.rooms.iter().filter(|room| room.level == level) {
            let (min, max) = room.outline.bounds();
            let here = spot.get_or_insert(Point::new(max.x, min.y));
            here.x = here.x.max(max.x);
            here.y = here.y.min(min.y);
        }
        spot.unwrap_or_default()
    }
}
