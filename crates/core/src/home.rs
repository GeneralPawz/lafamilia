//! The home's plan: rooms with their walls, doors, windows and furniture.
//!
//! The plan is records like everything else the family shares: a `room`
//! with its outline, an `opening` or a `furniture` that names its room.
//! This module reads them into a [`HomePlan`], offers the editor's moves
//! as functions that only work something out (what a touch hits, where a
//! dragged corner comes to rest), and writes the outcome of a move as
//! edits. The geometry itself is `lafamilia-plan`'s.

use std::collections::HashMap;

use lafamilia_plan as plan;
use lafamilia_plan::{Outline, PlanError, Point};
use lafamilia_sync::{Change, Record};
use serde_json::{Value, json};

use crate::family::now_millis;
use crate::{Core, CoreError};

pub(crate) const KIND: &str = "kind";
const ROOM: &str = "room";
const OPENING: &str = "opening";
const FURNITURE: &str = "furniture";

const DEFAULT_HEIGHT: i32 = 250;
const DOOR_WIDTH: i32 = 90;
const WINDOW_WIDTH: i32 = 120;

/// The sizes a new room can start with: id, width, depth.
const ROOM_PRESETS: &[(&str, i32, i32)] = &[
    ("small", 300, 250),
    ("medium", 400, 350),
    ("large", 550, 450),
    ("hall", 150, 400),
    ("l_shape", 500, 450),
];

/// What can be put into a room: id, width, depth, height.
const SHAPES: &[(&str, i32, i32, i32)] = &[
    ("bed", 160, 200, 50),
    ("single_bed", 90, 200, 50),
    ("cot", 70, 140, 90),
    ("sofa", 200, 90, 80),
    ("armchair", 80, 80, 80),
    ("table", 160, 90, 75),
    ("desk", 140, 70, 75),
    ("chair", 45, 45, 90),
    ("wardrobe", 120, 60, 200),
    ("shelf", 80, 30, 180),
    ("dresser", 100, 45, 85),
    ("cupboard", 60, 60, 90),
    ("fridge", 60, 65, 180),
    ("stove", 60, 60, 90),
    ("dishwasher", 60, 60, 85),
    ("washer", 60, 60, 85),
    ("sink", 60, 45, 85),
    ("tub", 170, 75, 55),
    ("shower", 90, 90, 200),
    ("toilet", 40, 65, 40),
    ("tv", 120, 40, 50),
    ("plant", 40, 40, 100),
    ("box", 60, 40, 40),
];

impl From<PlanError> for CoreError {
    fn from(error: PlanError) -> Self {
        Self::Invalid {
            reason: error.to_string(),
        }
    }
}

pub(crate) fn text(record: &Record, field: &str) -> Option<String> {
    record.get(field)?.as_str().map(str::to_owned)
}

pub(crate) fn number(record: &Record, field: &str) -> Option<f64> {
    record
        .get(field)?
        .as_f64()
        .filter(|value| value.is_finite())
}

pub(crate) fn int(record: &Record, field: &str) -> Option<i32> {
    number(record, field).map(|value| value.round() as i32)
}

/// A name as a person typed it: trimmed, one to eighty characters.
pub(crate) fn named(name: &str) -> Result<String, CoreError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(CoreError::Invalid {
            reason: "a name has 1 to 80 characters".to_owned(),
        });
    }
    Ok(name.to_owned())
}

fn no_such(what: &str) -> CoreError {
    CoreError::Invalid {
        reason: format!("there is no such {what}"),
    }
}

impl Core {
    /// The records of one kind in a space.
    pub(crate) fn of_kind(
        &self,
        space: &str,
        kind: &str,
    ) -> Result<Vec<(String, Record)>, CoreError> {
        let mut records = self.local.records(space)?;
        records.retain(|(_, record)| text(record, KIND).as_deref() == Some(kind));
        Ok(records)
    }

    /// One record, which has to be of the given kind.
    pub(crate) fn one(&self, space: &str, kind: &str, id: &str) -> Result<Record, CoreError> {
        self.of_kind(space, kind)?
            .into_iter()
            .find(|(found, _)| found == id)
            .map(|(_, record)| record)
            .ok_or_else(|| no_such(kind))
    }

    /// Sets fields of a record.
    pub(crate) fn put(
        &self,
        space: &str,
        record: &str,
        fields: Vec<(&str, Value)>,
    ) -> Result<(), CoreError> {
        let changes = fields
            .into_iter()
            .map(|(field, value)| Change::Set {
                field: field.to_owned(),
                value,
            })
            .collect();
        self.local.edit_all(space, record, changes, now_millis())
    }

    /// Makes a record of a kind and returns its id.
    pub(crate) fn create(
        &self,
        space: &str,
        kind: &str,
        mut fields: Vec<(&str, Value)>,
    ) -> Result<String, CoreError> {
        let id = self.new_record_id()?;
        fields.insert(0, (KIND, json!(kind)));
        self.put(space, &id, fields)?;
        Ok(id)
    }

    pub(crate) fn remove(&self, space: &str, record: &str) -> Result<(), CoreError> {
        self.local.edit(space, record, Change::Delete, now_millis())
    }
}

/// A point on the plan, in centimetres; `y` grows downwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PlanPoint {
    pub x: i32,
    pub y: i32,
}

impl From<Point> for PlanPoint {
    fn from(point: Point) -> Self {
        Self {
            x: point.x,
            y: point.y,
        }
    }
}

impl From<PlanPoint> for Point {
    fn from(point: PlanPoint) -> Self {
        Self::new(point.x, point.y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum OpeningType {
    Door,
    Window,
}

/// A door or a window in a wall.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OpeningInfo {
    pub id: String,
    /// The wall from corner `wall` to the next one.
    pub wall: u32,
    /// From the wall's first corner to the opening's middle.
    pub at: i32,
    pub width: i32,
    pub kind: OpeningType,
}

/// A piece of furniture: a box on the floor.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FurnitureInfo {
    pub id: String,
    /// The family's own name for it; empty when the shape says enough.
    pub name: String,
    /// What it is, one of [`furniture_shapes`].
    pub shape: String,
    /// The middle of the box.
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub depth: i32,
    pub height: i32,
    /// Turned clockwise, in degrees.
    pub turn: i32,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RoomInfo {
    pub id: String,
    pub name: String,
    /// The storey; 0 is the ground floor.
    pub level: i32,
    /// The corners in order. Wall `i` runs from corner `i` to the next.
    pub outline: Vec<PlanPoint>,
    /// Floor to ceiling, in centimetres.
    pub height: i32,
    /// The floor's area in square metres.
    pub area: f64,
    /// A point on the floor to write the room's name at.
    pub middle: PlanPoint,
    pub openings: Vec<OpeningInfo>,
    pub furniture: Vec<FurnitureInfo>,
}

/// The home as the phone knows it.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HomePlan {
    pub rooms: Vec<RoomInfo>,
    /// The storeys that have rooms, lowest first; the ground floor always.
    pub levels: Vec<i32>,
}

/// What a touch on the plan hits.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PlanHit {
    Corner {
        room: String,
        corner: u32,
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
        wall: u32,
        at: i32,
    },
    Room {
        room: String,
    },
    Nothing,
}

/// A room's outline while one of its corners or walls is being dragged.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DraggedOutline {
    pub outline: Vec<PlanPoint>,
    /// Whether the room may stay like this. If not, letting go changes nothing.
    pub valid: bool,
}

/// A place for an opening on a wall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OpeningSpot {
    pub wall: u32,
    pub at: i32,
    pub width: i32,
}

/// A size that a room or a piece of furniture starts with.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SizePreset {
    pub id: String,
    pub width: i32,
    pub depth: i32,
    pub height: i32,
}

/// The rooms a new room can be started from. Their names are the texts
/// `home_preset_<id>`.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn room_presets() -> Vec<SizePreset> {
    ROOM_PRESETS
        .iter()
        .map(|(id, width, depth)| SizePreset {
            id: (*id).to_owned(),
            width: *width,
            depth: *depth,
            height: DEFAULT_HEIGHT,
        })
        .collect()
}

/// What can be put into a room. The names are the texts `home_shape_<id>`.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn furniture_shapes() -> Vec<SizePreset> {
    SHAPES
        .iter()
        .map(|(id, width, depth, height)| SizePreset {
            id: (*id).to_owned(),
            width: *width,
            depth: *depth,
            height: *height,
        })
        .collect()
}

fn outline_of(points: &[PlanPoint]) -> Result<Outline, PlanError> {
    Outline::new(points.iter().map(|p| Point::from(*p)).collect())
}

fn points_of(outline: &Outline) -> Vec<PlanPoint> {
    outline
        .points()
        .iter()
        .map(|p| PlanPoint::from(*p))
        .collect()
}

/// The plan as the geometry sees it. A room whose outline is no room
/// (two phones can each make a fine change that together are none) is
/// left out.
fn geometry(home: &HomePlan) -> plan::Plan {
    let rooms = home
        .rooms
        .iter()
        .filter_map(|room| {
            Some(plan::Room {
                id: room.id.clone(),
                level: room.level,
                outline: outline_of(&room.outline).ok()?,
                height: room.height,
                openings: room
                    .openings
                    .iter()
                    .map(|opening| plan::Opening {
                        id: opening.id.clone(),
                        wall: opening.wall as usize,
                        at: opening.at,
                        width: opening.width,
                        kind: match opening.kind {
                            OpeningType::Door => plan::OpeningKind::Door,
                            OpeningType::Window => plan::OpeningKind::Window,
                        },
                    })
                    .collect(),
                furniture: room
                    .furniture
                    .iter()
                    .map(|furniture| plan::Furniture {
                        id: furniture.id.clone(),
                        shape: furniture.shape.clone(),
                        at: Point::new(furniture.x, furniture.y),
                        width: furniture.width,
                        depth: furniture.depth,
                        height: furniture.height,
                        turn: furniture.turn,
                    })
                    .collect(),
            })
        })
        .collect();
    plan::Plan { rooms }
}

/// What is at a point of a storey, within `reach` centimetres. Where rooms
/// share a corner or a wall, the room in `prefer` wins.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn plan_hit(
    home: HomePlan,
    level: i32,
    at: PlanPoint,
    reach: i32,
    prefer: Option<String>,
) -> PlanHit {
    match plan::hit(&geometry(&home), level, at.into(), reach, prefer.as_deref()) {
        plan::Hit::Corner { room, corner } => PlanHit::Corner {
            room,
            corner: corner as u32,
        },
        plan::Hit::Opening { room, id } => PlanHit::Opening { room, id },
        plan::Hit::Furniture { room, id } => PlanHit::Furniture { room, id },
        plan::Hit::Wall { room, wall, at } => PlanHit::Wall {
            room,
            wall: wall as u32,
            at,
        },
        plan::Hit::Room { room } => PlanHit::Room { room },
        plan::Hit::Nothing => PlanHit::Nothing,
    }
}

fn dragged(
    home: &HomePlan,
    room: &str,
    change: impl FnOnce(&plan::Plan, &mut Vec<Point>),
) -> DraggedOutline {
    let Some(now) = home.rooms.iter().find(|found| found.id == room) else {
        return DraggedOutline {
            outline: Vec::new(),
            valid: false,
        };
    };
    let mut points: Vec<Point> = now.outline.iter().map(|p| Point::from(*p)).collect();
    change(&geometry(home), &mut points);
    DraggedOutline {
        valid: Outline::new(points.clone()).is_ok(),
        outline: points.into_iter().map(PlanPoint::from).collect(),
    }
}

/// The room's outline with one corner dragged to `to`, or to what `to`
/// snaps onto within `reach`.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn plan_drag_corner(
    home: HomePlan,
    room: String,
    corner: u32,
    to: PlanPoint,
    reach: i32,
) -> DraggedOutline {
    dragged(&home, &room, |geometry, points| {
        if let Some(point) = points.get_mut(corner as usize) {
            *point = plan::snap_corner(geometry, &room, corner as usize, to.into(), reach);
        }
    })
}

/// The room's outline with one wall dragged by a step. A wall moves square
/// to itself.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn plan_drag_wall(
    home: HomePlan,
    room: String,
    wall: u32,
    dx: i32,
    dy: i32,
    reach: i32,
) -> DraggedOutline {
    dragged(&home, &room, |geometry, points| {
        let (dx, dy) = plan::snap_wall(geometry, &room, wall as usize, dx, dy, reach);
        let n = points.len();
        if (wall as usize) < n {
            for i in [wall as usize, (wall as usize + 1) % n] {
                points[i] = Point::new(points[i].x + dx, points[i].y + dy);
            }
        }
    })
}

/// How far a room dragged by a step really moves: it docks onto its
/// neighbours' corners.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn plan_drag_room(home: HomePlan, room: String, dx: i32, dy: i32, reach: i32) -> PlanPoint {
    let (x, y) = plan::snap_room(&geometry(&home), &room, dx, dy, reach);
    PlanPoint { x, y }
}

/// Where on the room's walls an opening of some width goes when it is
/// dragged to a point: on the nearest wall, or nowhere when that wall is
/// too short.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn plan_opening_spot(
    home: HomePlan,
    room: String,
    to: PlanPoint,
    width: i32,
) -> Option<OpeningSpot> {
    let room = home.rooms.iter().find(|found| found.id == room)?;
    let outline = outline_of(&room.outline).ok()?;
    let (wall, at, _) = plan::nearest_wall(&outline, to.into());
    let (at, width) = plan::fit_opening(&outline, wall, at, width)?;
    Some(OpeningSpot {
        wall: wall as u32,
        at,
        width,
    })
}

fn room_outline(record: &Record) -> Option<Outline> {
    let points = record
        .get("outline")?
        .as_array()?
        .iter()
        .map(|point| {
            let pair = point.as_array()?;
            Some(Point::new(
                pair.first()?.as_f64()?.round() as i32,
                pair.get(1)?.as_f64()?.round() as i32,
            ))
        })
        .collect::<Option<Vec<Point>>>()?;
    Outline::new(points).ok()
}

fn outline_value(outline: &Outline) -> Value {
    Value::Array(outline.points().iter().map(|p| json!([p.x, p.y])).collect())
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// The home's plan as this phone knows it.
    pub fn home_plan(&self, space: String) -> Result<HomePlan, CoreError> {
        let records = self.local.records(&space)?;
        let mut openings: HashMap<String, Vec<OpeningInfo>> = HashMap::new();
        let mut furniture: HashMap<String, Vec<FurnitureInfo>> = HashMap::new();
        for (id, record) in &records {
            let (Some(kind), Some(room)) = (text(record, KIND), text(record, "room")) else {
                continue;
            };
            if kind == OPENING {
                openings.entry(room).or_default().push(OpeningInfo {
                    id: id.clone(),
                    wall: int(record, "wall").unwrap_or(0).max(0) as u32,
                    at: int(record, "at").unwrap_or(0),
                    width: int(record, "width").unwrap_or(DOOR_WIDTH),
                    kind: if text(record, "type").as_deref() == Some("window") {
                        OpeningType::Window
                    } else {
                        OpeningType::Door
                    },
                });
            } else if kind == FURNITURE {
                furniture.entry(room).or_default().push(FurnitureInfo {
                    id: id.clone(),
                    name: text(record, "name").unwrap_or_default(),
                    shape: text(record, "shape").unwrap_or_else(|| "box".to_owned()),
                    x: int(record, "x").unwrap_or(0),
                    y: int(record, "y").unwrap_or(0),
                    width: int(record, "width").unwrap_or(60).clamp(5, 1000),
                    depth: int(record, "depth").unwrap_or(40).clamp(5, 1000),
                    height: int(record, "height").unwrap_or(40).clamp(1, 500),
                    turn: int(record, "turn").unwrap_or(0).rem_euclid(360),
                });
            }
        }
        let mut rooms: Vec<RoomInfo> = records
            .iter()
            .filter(|(_, record)| text(record, KIND).as_deref() == Some(ROOM))
            .filter_map(|(id, record)| {
                let outline = room_outline(record)?;
                Some(RoomInfo {
                    id: id.clone(),
                    name: text(record, "name").unwrap_or_default(),
                    level: int(record, "level").unwrap_or(0).clamp(-9, 99),
                    height: int(record, "height")
                        .unwrap_or(DEFAULT_HEIGHT)
                        .clamp(150, 600),
                    area: (outline.area() * 100.0).round() / 100.0,
                    middle: outline.middle().into(),
                    outline: points_of(&outline),
                    openings: openings.remove(id).unwrap_or_default(),
                    furniture: furniture.remove(id).unwrap_or_default(),
                })
            })
            .collect();
        rooms.sort_by(|a, b| {
            (a.level, a.name.to_lowercase(), &a.id).cmp(&(b.level, b.name.to_lowercase(), &b.id))
        });
        let mut levels: Vec<i32> = rooms.iter().map(|room| room.level).chain([0]).collect();
        levels.sort_unstable();
        levels.dedup();
        Ok(HomePlan { rooms, levels })
    }

    /// Adds a room from one of [`room_presets`], next to what the storey
    /// already has, and returns its id.
    pub fn add_room(
        &self,
        space: String,
        name: String,
        level: i32,
        preset: String,
    ) -> Result<String, CoreError> {
        let name = named(&name)?;
        let (_, width, depth) = ROOM_PRESETS
            .iter()
            .find(|(id, ..)| *id == preset)
            .ok_or_else(|| no_such("room preset"))?;
        let spot = geometry(&self.home_plan(space.clone())?).free_spot(level);
        let outline = if preset == "l_shape" {
            Outline::l_shape(spot, *width, *depth, width / 2, depth / 2)?
        } else {
            Outline::rectangle(spot, *width, *depth)?
        };
        self.create(
            &space,
            ROOM,
            vec![
                ("name", json!(name)),
                ("level", json!(level.clamp(-9, 99))),
                ("height", json!(DEFAULT_HEIGHT)),
                ("outline", outline_value(&outline)),
            ],
        )
    }

    pub fn rename_room(&self, space: String, room: String, name: String) -> Result<(), CoreError> {
        self.one(&space, ROOM, &room)?;
        self.put(&space, &room, vec![("name", json!(named(&name)?))])
    }

    /// Sets a room's height from floor to ceiling, in centimetres.
    pub fn set_room_height(
        &self,
        space: String,
        room: String,
        height: i32,
    ) -> Result<(), CoreError> {
        self.one(&space, ROOM, &room)?;
        self.put(
            &space,
            &room,
            vec![("height", json!(height.clamp(150, 600)))],
        )
    }

    /// Gives a room a new outline, as a drag has left it.
    pub fn set_outline(
        &self,
        space: String,
        room: String,
        outline: Vec<PlanPoint>,
    ) -> Result<(), CoreError> {
        let before = room_outline(&self.one(&space, ROOM, &room)?);
        let outline = outline_of(&outline)?;
        if before.is_some_and(|before| before.len() != outline.len()) {
            // Doors and windows hang on their wall's number.
            return Err(CoreError::Invalid {
                reason: "corners come and go through add_corner and remove_corner".to_owned(),
            });
        }
        self.put(&space, &room, vec![("outline", outline_value(&outline))])
    }

    /// Moves a room, with its furniture.
    pub fn move_room(
        &self,
        space: String,
        room: String,
        dx: i32,
        dy: i32,
    ) -> Result<(), CoreError> {
        let outline = room_outline(&self.one(&space, ROOM, &room)?).ok_or_else(|| no_such(ROOM))?;
        let moved = outline.moved(dx, dy)?;
        self.put(&space, &room, vec![("outline", outline_value(&moved))])?;
        for (id, record) in self.of_kind(&space, FURNITURE)? {
            if text(&record, "room").as_deref() == Some(&room) {
                let (x, y) = (
                    int(&record, "x").unwrap_or(0),
                    int(&record, "y").unwrap_or(0),
                );
                self.put(
                    &space,
                    &id,
                    vec![("x", json!(x + dx)), ("y", json!(y + dy))],
                )?;
            }
        }
        Ok(())
    }

    /// Puts a new corner on a wall, `at` centimetres from the wall's first
    /// corner. Doors and windows stay where they are.
    pub fn add_corner(
        &self,
        space: String,
        room: String,
        wall: u32,
        at: i32,
    ) -> Result<(), CoreError> {
        let outline = room_outline(&self.one(&space, ROOM, &room)?).ok_or_else(|| no_such(ROOM))?;
        let next = outline.with_corner_added(wall as usize, at)?;
        for (id, record) in self.of_kind(&space, OPENING)? {
            if text(&record, "room").as_deref() != Some(&room) {
                continue;
            }
            let (on, along) = (
                int(&record, "wall").unwrap_or(0),
                int(&record, "at").unwrap_or(0),
            );
            if on == wall as i32 && along > at {
                self.put(
                    &space,
                    &id,
                    vec![("wall", json!(on + 1)), ("at", json!(along - at))],
                )?;
            } else if on > wall as i32 {
                self.put(&space, &id, vec![("wall", json!(on + 1))])?;
            }
        }
        self.put(&space, &room, vec![("outline", outline_value(&next))])
    }

    /// Takes a corner away. The two walls that met in it become one, and
    /// what was in them goes.
    pub fn remove_corner(&self, space: String, room: String, corner: u32) -> Result<(), CoreError> {
        let outline = room_outline(&self.one(&space, ROOM, &room)?).ok_or_else(|| no_such(ROOM))?;
        let next = outline.without_corner(corner as usize)?;
        let (corner, n) = (corner as i32, outline.len() as i32);
        let before = (corner + n - 1) % n;
        for (id, record) in self.of_kind(&space, OPENING)? {
            if text(&record, "room").as_deref() != Some(&room) {
                continue;
            }
            let on = int(&record, "wall").unwrap_or(0);
            if on == corner || on == before {
                self.remove(&space, &id)?;
            } else if on > corner {
                self.put(&space, &id, vec![("wall", json!(on - 1))])?;
            }
        }
        self.put(&space, &room, vec![("outline", outline_value(&next))])
    }

    /// Deletes a room and everything in it.
    pub fn delete_room(&self, space: String, room: String) -> Result<(), CoreError> {
        self.one(&space, ROOM, &room)?;
        for kind in [OPENING, FURNITURE] {
            for (id, record) in self.of_kind(&space, kind)? {
                if text(&record, "room").as_deref() == Some(&room) {
                    self.remove(&space, &id)?;
                }
            }
        }
        self.remove(&space, &room)
    }

    /// Puts a door or a window into a wall, as near to `at` as it fits,
    /// and returns its id.
    pub fn add_opening(
        &self,
        space: String,
        room: String,
        wall: u32,
        at: i32,
        kind: OpeningType,
    ) -> Result<String, CoreError> {
        let outline = room_outline(&self.one(&space, ROOM, &room)?).ok_or_else(|| no_such(ROOM))?;
        let (type_name, width) = match kind {
            OpeningType::Door => ("door", DOOR_WIDTH),
            OpeningType::Window => ("window", WINDOW_WIDTH),
        };
        let (at, width) =
            plan::fit_opening(&outline, wall as usize, at, width).ok_or_else(|| {
                CoreError::Invalid {
                    reason: "the wall is too short for an opening".to_owned(),
                }
            })?;
        self.create(
            &space,
            OPENING,
            vec![
                ("room", json!(room)),
                ("type", json!(type_name)),
                ("wall", json!(wall)),
                ("at", json!(at)),
                ("width", json!(width)),
            ],
        )
    }

    /// Moves a door or a window to a place on its room's walls, or changes
    /// its width.
    pub fn set_opening(
        &self,
        space: String,
        opening: String,
        wall: u32,
        at: i32,
        width: i32,
    ) -> Result<(), CoreError> {
        let record = self.one(&space, OPENING, &opening)?;
        let room = text(&record, "room").ok_or_else(|| no_such(ROOM))?;
        let outline = room_outline(&self.one(&space, ROOM, &room)?).ok_or_else(|| no_such(ROOM))?;
        let (at, width) = plan::fit_opening(&outline, wall as usize, at, width.clamp(40, 600))
            .ok_or_else(|| CoreError::Invalid {
                reason: "the wall is too short for an opening".to_owned(),
            })?;
        self.put(
            &space,
            &opening,
            vec![
                ("wall", json!(wall)),
                ("at", json!(at)),
                ("width", json!(width)),
            ],
        )
    }

    /// Makes a door or a window wider by so much, or narrower: from what it
    /// is now, so that two quick taps count twice.
    pub fn widen_opening(&self, space: String, opening: String, by: i32) -> Result<(), CoreError> {
        let record = self.one(&space, OPENING, &opening)?;
        let now = |field: &str| int(&record, field).ok_or_else(|| no_such(OPENING));
        let (wall, at, width) = (now("wall")?, now("at")?, now("width")?);
        let wall = u32::try_from(wall).map_err(|_| no_such(OPENING))?;
        self.set_opening(space, opening, wall, at, width.saturating_add(by))
    }

    /// Turns a piece of furniture by so many degrees from how it stands now.
    pub fn turn_furniture(
        &self,
        space: String,
        furniture: String,
        by: i32,
    ) -> Result<(), CoreError> {
        let record = self.one(&space, FURNITURE, &furniture)?;
        let turn = int(&record, "turn").unwrap_or(0).saturating_add(by);
        self.put(
            &space,
            &furniture,
            vec![("turn", json!(turn.rem_euclid(360)))],
        )
    }

    /// Puts a piece of furniture of one of [`furniture_shapes`] into the
    /// middle of a room and returns its id.
    pub fn add_furniture(
        &self,
        space: String,
        room: String,
        shape: String,
    ) -> Result<String, CoreError> {
        let outline = room_outline(&self.one(&space, ROOM, &room)?).ok_or_else(|| no_such(ROOM))?;
        let (_, width, depth, height) = SHAPES
            .iter()
            .find(|(id, ..)| *id == shape)
            .ok_or_else(|| no_such("shape"))?;
        let middle = outline.middle();
        self.create(
            &space,
            FURNITURE,
            vec![
                ("room", json!(room)),
                ("shape", json!(shape)),
                ("x", json!(middle.x)),
                ("y", json!(middle.y)),
                ("width", json!(width)),
                ("depth", json!(depth)),
                ("height", json!(height)),
                ("turn", json!(0)),
            ],
        )
    }

    /// Changes a piece of furniture. Only what differs is written, so that
    /// somebody else's change to another property stands.
    pub fn set_furniture(&self, space: String, furniture: FurnitureInfo) -> Result<(), CoreError> {
        let record = self.one(&space, FURNITURE, &furniture.id)?;
        let name = furniture.name.trim();
        if name.chars().count() > 80 {
            return Err(CoreError::Invalid {
                reason: "a name has at most 80 characters".to_owned(),
            });
        }
        let mut fields = Vec::new();
        if text(&record, "name").unwrap_or_default() != name {
            fields.push(("name", json!(name)));
        }
        for (field, value) in [
            ("x", furniture.x.clamp(-plan::LIMIT, plan::LIMIT)),
            ("y", furniture.y.clamp(-plan::LIMIT, plan::LIMIT)),
            ("width", furniture.width.clamp(5, 1000)),
            ("depth", furniture.depth.clamp(5, 1000)),
            ("height", furniture.height.clamp(1, 500)),
            ("turn", furniture.turn.rem_euclid(360)),
        ] {
            if int(&record, field) != Some(value) {
                fields.push((field, json!(value)));
            }
        }
        self.put(&space, &furniture.id, fields)
    }

    /// The home as a 3D model, a binary glTF file: all of it, or one storey.
    /// `highlight` is a room, a piece of furniture, a box or a thing: the
    /// room or furniture it is in stands out.
    pub fn home_model(
        &self,
        space: String,
        level: Option<i32>,
        highlight: Option<String>,
    ) -> Result<Vec<u8>, CoreError> {
        let spot = match highlight {
            Some(place) => self.home_spot(&space, &place)?,
            None => None,
        };
        let home = self.home_plan(space)?;
        Ok(plan::glb(&plan::model(
            &geometry(&home),
            level,
            spot.as_deref(),
        )))
    }
}
