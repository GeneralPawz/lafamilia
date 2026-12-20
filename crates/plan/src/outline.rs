//! A room's outline: its corners in order, and the walls between them.

use crate::{LIMIT, PlanError, Point};

/// The shortest wall, in centimetres.
pub const MIN_WALL: i32 = 20;

/// The most corners a room has.
pub const MAX_CORNERS: usize = 64;

/// Twice the area of the triangle `o`, `a`, `b`; its sign says which way
/// the three turn.
pub(crate) fn cross(o: Point, a: Point, b: Point) -> i64 {
    i64::from(a.x - o.x) * i64::from(b.y - o.y) - i64::from(a.y - o.y) * i64::from(b.x - o.x)
}

fn within(a: Point, b: Point, p: Point) -> bool {
    p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x) && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y)
}

/// Whether two walls have any point in common.
fn touch(a: Point, b: Point, c: Point, d: Point) -> bool {
    let (d1, d2, d3, d4) = (
        cross(c, d, a),
        cross(c, d, b),
        cross(a, b, c),
        cross(a, b, d),
    );
    if d1.signum() * d2.signum() < 0 && d3.signum() * d4.signum() < 0 {
        return true;
    }
    (d1 == 0 && within(c, d, a))
        || (d2 == 0 && within(c, d, b))
        || (d3 == 0 && within(a, b, c))
        || (d4 == 0 && within(a, b, d))
}

/// Whether two walls that meet in `shared` run back over each other, `a`
/// and `d` being their far ends.
fn folded(a: Point, shared: Point, d: Point) -> bool {
    let dot = i64::from(a.x - shared.x) * i64::from(d.x - shared.x)
        + i64::from(a.y - shared.y) * i64::from(d.y - shared.y);
    cross(shared, a, d) == 0 && dot > 0
}

/// The corners of a room, in order around it. Always a simple shape: at
/// least three corners, no wall shorter than [`MIN_WALL`], no wall crossing
/// or touching another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outline(Vec<Point>);

impl Outline {
    pub fn new(points: Vec<Point>) -> Result<Self, PlanError> {
        let n = points.len();
        if !(3..=MAX_CORNERS).contains(&n) {
            return Err(PlanError::Corners);
        }
        if points
            .iter()
            .any(|p| p.x.abs() > LIMIT || p.y.abs() > LIMIT)
        {
            return Err(PlanError::TooFar);
        }
        let outline = Self(points);
        for i in 0..n {
            let (a, b) = outline.wall(i);
            if a.distance(b) < f64::from(MIN_WALL) {
                return Err(PlanError::ShortWall);
            }
            for j in i + 1..n {
                let (c, d) = outline.wall(j);
                let crossing = if j == i + 1 {
                    // Neighbours share the corner `b`; they may not fold back onto each other.
                    folded(a, b, d)
                } else if i == 0 && j == n - 1 {
                    folded(b, a, c)
                } else {
                    touch(a, b, c, d)
                };
                if crossing {
                    return Err(PlanError::Crossing);
                }
            }
        }
        if outline.area2() == 0 {
            return Err(PlanError::Flat);
        }
        Ok(outline)
    }

    /// A rectangle with its top left corner at `origin`.
    pub fn rectangle(origin: Point, width: i32, depth: i32) -> Result<Self, PlanError> {
        let Point { x, y } = origin;
        Self::new(vec![
            Point::new(x, y),
            Point::new(x + width, y),
            Point::new(x + width, y + depth),
            Point::new(x, y + depth),
        ])
    }

    /// A rectangle with a piece cut out of its bottom right corner.
    pub fn l_shape(
        origin: Point,
        width: i32,
        depth: i32,
        cut_width: i32,
        cut_depth: i32,
    ) -> Result<Self, PlanError> {
        let Point { x, y } = origin;
        Self::new(vec![
            Point::new(x, y),
            Point::new(x + width, y),
            Point::new(x + width, y + depth - cut_depth),
            Point::new(x + width - cut_width, y + depth - cut_depth),
            Point::new(x + width - cut_width, y + depth),
            Point::new(x, y + depth),
        ])
    }

    pub fn points(&self) -> &[Point] {
        &self.0
    }

    /// How many corners, which is also how many walls.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Wall `i`: from corner `i` to the next one.
    pub fn wall(&self, i: usize) -> (Point, Point) {
        (self.0[i % self.0.len()], self.0[(i + 1) % self.0.len()])
    }

    pub fn wall_length(&self, i: usize) -> f64 {
        let (a, b) = self.wall(i);
        a.distance(b)
    }

    /// Twice the area, positive when the corners run clockwise on the plan.
    pub(crate) fn area2(&self) -> i64 {
        (0..self.0.len())
            .map(|i| {
                let (a, b) = self.wall(i);
                i64::from(a.x) * i64::from(b.y) - i64::from(b.x) * i64::from(a.y)
            })
            .sum()
    }

    /// The floor's area in square metres.
    pub fn area(&self) -> f64 {
        self.area2().unsigned_abs() as f64 / 20_000.0
    }

    /// The smallest upright rectangle around the room: its top left and
    /// bottom right corners.
    pub fn bounds(&self) -> (Point, Point) {
        let xs = || self.0.iter().map(|p| p.x);
        let ys = || self.0.iter().map(|p| p.y);
        (
            Point::new(xs().min().unwrap_or(0), ys().min().unwrap_or(0)),
            Point::new(xs().max().unwrap_or(0), ys().max().unwrap_or(0)),
        )
    }

    /// A point well inside the room, for its name: the middle of the widest
    /// stretch of floor along the line through the room's centre of area.
    pub fn middle(&self) -> Point {
        let a2 = self.area2() as f64;
        let (mut cx, mut cy) = (0.0, 0.0);
        for i in 0..self.0.len() {
            let (a, b) = self.wall(i);
            let (ax, ay, bx, by) = (
                f64::from(a.x),
                f64::from(a.y),
                f64::from(b.x),
                f64::from(b.y),
            );
            let f = ax * by - bx * ay;
            cx += (ax + bx) * f;
            cy += (ay + by) * f;
        }
        let centre = Point::new(
            (cx / (3.0 * a2)).round() as i32,
            (cy / (3.0 * a2)).round() as i32,
        );
        // Where the horizontal line through the centre crosses the walls.
        let y = f64::from(centre.y) + 0.5;
        let mut cuts: Vec<f64> = (0..self.0.len())
            .filter_map(|i| {
                let (a, b) = self.wall(i);
                let (ay, by) = (f64::from(a.y), f64::from(b.y));
                ((ay > y) != (by > y))
                    .then(|| f64::from(a.x) + (y - ay) / (by - ay) * f64::from(b.x - a.x))
            })
            .collect();
        cuts.sort_by(f64::total_cmp);
        cuts.as_chunks::<2>()
            .0
            .iter()
            .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
            .map_or(centre, |widest| {
                Point::new(((widest[0] + widest[1]) / 2.0).round() as i32, centre.y)
            })
    }

    /// Whether a point is on the room's floor.
    pub fn contains(&self, point: Point) -> bool {
        let (x, y) = (f64::from(point.x), f64::from(point.y));
        let mut inside = false;
        for i in 0..self.0.len() {
            let (a, b) = self.wall(i);
            let (ax, ay, bx, by) = (
                f64::from(a.x),
                f64::from(a.y),
                f64::from(b.x),
                f64::from(b.y),
            );
            if (ay > y) != (by > y) && x < ax + (y - ay) / (by - ay) * (bx - ax) {
                inside = !inside;
            }
        }
        inside
    }

    /// The direction from wall `i` into the room, one unit long.
    pub fn inward(&self, i: usize) -> (f64, f64) {
        let (a, b) = self.wall(i);
        let (dx, dy) = (f64::from(b.x - a.x), f64::from(b.y - a.y));
        let length = dx.hypot(dy);
        let side = if self.area2() > 0 { 1.0 } else { -1.0 };
        (-dy / length * side, dx / length * side)
    }

    /// The same room somewhere else.
    pub fn moved(&self, dx: i32, dy: i32) -> Result<Self, PlanError> {
        Self::new(
            self.0
                .iter()
                .map(|p| Point::new(p.x + dx, p.y + dy))
                .collect(),
        )
    }

    /// The room with one corner somewhere else.
    pub fn with_corner(&self, corner: usize, to: Point) -> Result<Self, PlanError> {
        let mut points = self.0.clone();
        *points.get_mut(corner).ok_or(PlanError::NoSuch)? = to;
        Self::new(points)
    }

    /// The room with one wall pushed in or pulled out: both its corners
    /// move by the same step.
    pub fn with_wall_moved(&self, wall: usize, dx: i32, dy: i32) -> Result<Self, PlanError> {
        let n = self.0.len();
        if wall >= n {
            return Err(PlanError::NoSuch);
        }
        let mut points = self.0.clone();
        for i in [wall, (wall + 1) % n] {
            points[i] = Point::new(points[i].x + dx, points[i].y + dy);
        }
        Self::new(points)
    }

    /// The room with a new corner on a wall, `at` centimetres from the
    /// wall's first corner. The new corner is number `wall + 1`.
    pub fn with_corner_added(&self, wall: usize, at: i32) -> Result<Self, PlanError> {
        if wall >= self.0.len() {
            return Err(PlanError::NoSuch);
        }
        let (a, b) = self.wall(wall);
        let t = f64::from(at) / a.distance(b);
        let corner = Point::new(
            (f64::from(a.x) + t * f64::from(b.x - a.x)).round() as i32,
            (f64::from(a.y) + t * f64::from(b.y - a.y)).round() as i32,
        );
        let mut points = self.0.clone();
        points.insert(wall + 1, corner);
        Self::new(points)
    }

    /// The room without one of its corners.
    pub fn without_corner(&self, corner: usize) -> Result<Self, PlanError> {
        if corner >= self.0.len() {
            return Err(PlanError::NoSuch);
        }
        let mut points = self.0.clone();
        points.remove(corner);
        Self::new(points)
    }

    /// The floor as triangles: corner numbers in threes.
    pub fn triangles(&self) -> Vec<[usize; 3]> {
        let side = self.area2().signum();
        let mut left: Vec<usize> = (0..self.0.len()).collect();
        let mut triangles = Vec::with_capacity(left.len().saturating_sub(2));
        // Cuts off one corner whose triangle holds no other corner, again
        // and again. A corner on a straight wall has no triangle and goes.
        let mut tries = 0;
        while left.len() > 3 && tries < 4 * MAX_CORNERS * MAX_CORNERS {
            tries += 1;
            let n = left.len();
            let cut = (0..n).find(|&k| {
                let (p, c, q) = (
                    self.0[left[(k + n - 1) % n]],
                    self.0[left[k]],
                    self.0[left[(k + 1) % n]],
                );
                let turn = cross(p, c, q) * side;
                if turn == 0 {
                    return true;
                }
                turn > 0
                    && !left.iter().any(|&other| {
                        let o = self.0[other];
                        o != p
                            && o != c
                            && o != q
                            && cross(p, c, o) * side >= 0
                            && cross(c, q, o) * side >= 0
                            && cross(q, p, o) * side >= 0
                    })
            });
            let Some(k) = cut else { break };
            let (p, c, q) = (left[(k + n - 1) % n], left[k], left[(k + 1) % n]);
            if cross(self.0[p], self.0[c], self.0[q]) != 0 {
                triangles.push([p, c, q]);
            }
            left.remove(k);
        }
        if left.len() == 3 && cross(self.0[left[0]], self.0[left[1]], self.0[left[2]]) != 0 {
            triangles.push([left[0], left[1], left[2]]);
        }
        triangles
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn p(x: i32, y: i32) -> Point {
        Point::new(x, y)
    }

    #[test]
    fn a_rectangle_knows_its_size_and_its_inside() {
        let room = Outline::rectangle(p(100, 200), 400, 300).unwrap();
        assert_eq!(room.area(), 12.0);
        assert_eq!(room.bounds(), (p(100, 200), p(500, 500)));
        assert_eq!(room.middle(), p(300, 350));
        assert!(room.contains(p(101, 201)) && !room.contains(p(99, 300)));
        assert_eq!(room.wall_length(1), 300.0);
    }

    #[test]
    fn walls_point_into_the_room_whichever_way_the_corners_run() {
        let clockwise = Outline::rectangle(p(0, 0), 400, 300).unwrap();
        let mut reversed = clockwise.points().to_vec();
        reversed.reverse();
        let counter = Outline::new(reversed).unwrap();
        for outline in [clockwise, counter] {
            for wall in 0..outline.len() {
                let (a, b) = outline.wall(wall);
                let (nx, ny) = outline.inward(wall);
                let inside = p(
                    (a.x + b.x) / 2 + (nx * 10.0) as i32,
                    (a.y + b.y) / 2 + (ny * 10.0) as i32,
                );
                assert!(outline.contains(inside), "wall {wall}");
            }
        }
    }

    #[test]
    fn shapes_that_are_no_room_are_refused() {
        assert_eq!(
            Outline::new(vec![p(0, 0), p(100, 0)]),
            Err(PlanError::Corners)
        );
        // A bow tie.
        assert_eq!(
            Outline::new(vec![p(0, 0), p(300, 300), p(300, 0), p(0, 300)]),
            Err(PlanError::Crossing)
        );
        // A wall that runs back over the one before it.
        assert_eq!(
            Outline::new(vec![p(0, 0), p(300, 0), p(100, 0), p(100, 300)]),
            Err(PlanError::Crossing)
        );
        assert_eq!(
            Outline::new(vec![p(0, 0), p(10, 0), p(10, 300), p(0, 300)]),
            Err(PlanError::ShortWall)
        );
        assert_eq!(
            Outline::new(vec![p(0, 0), p(100, 0), p(200, 0)]),
            Err(PlanError::Crossing)
        );
        assert_eq!(
            Outline::rectangle(p(crate::LIMIT, 0), 300, 300),
            Err(PlanError::TooFar)
        );
    }

    #[test]
    fn corners_come_and_go() {
        let room = Outline::rectangle(p(0, 0), 400, 300).unwrap();
        let more = room.with_corner_added(0, 150).unwrap();
        assert_eq!(more.len(), 5);
        assert_eq!(more.points()[1], p(150, 0));
        assert_eq!(more.area(), room.area());
        assert_eq!(more.without_corner(1).unwrap(), room);
        assert_eq!(room.with_corner(9, p(0, 0)), Err(PlanError::NoSuch));
        // Pulling a corner across the room makes the walls cross.
        assert_eq!(room.with_corner(0, p(300, 500)), Err(PlanError::Crossing));
        let wider = room.with_wall_moved(1, 100, 0).unwrap();
        assert_eq!(wider.area(), 15.0);
    }

    #[test]
    fn an_l_shaped_room_puts_its_name_on_its_floor() {
        let room = Outline::l_shape(p(0, 0), 500, 500, 300, 300).unwrap();
        assert_eq!(room.area(), 16.0);
        assert!(room.contains(room.middle()));
    }

    proptest! {
        /// However a rectangle's corners are pulled about: whatever is
        /// still a room is covered by its triangles exactly once.
        #[test]
        fn triangles_cover_the_floor(
            moves in proptest::collection::vec((0usize..8, -150i32..150, -150i32..150), 0..12),
            extra in proptest::collection::vec((0usize..8, 30i32..200), 0..4),
        ) {
            let mut room = Outline::rectangle(p(0, 0), 600, 400).unwrap();
            for (wall, at) in extra {
                if let Ok(next) = room.with_corner_added(wall % room.len(), at) { room = next; }
            }
            for (corner, dx, dy) in moves {
                let corner = corner % room.len();
                let from = room.points()[corner];
                if let Ok(next) = room.with_corner(corner, p(from.x + dx, from.y + dy)) { room = next; }
            }
            let covered: i64 = room
                .triangles()
                .iter()
                .map(|t| cross(room.points()[t[0]], room.points()[t[1]], room.points()[t[2]]).abs())
                .sum();
            prop_assert_eq!(covered, room.area2().abs());
        }
    }
}
