//! The home on one phone: drawing its plan and keeping it running. No
//! server is needed; that the records reach the others is `family.rs`'s
//! business.

mod common;

use std::sync::Arc;

use common::Phone;
use lafamilia_core::{
    Core, CoreError, FurnitureInfo, MaintenanceState, ManualInfo, OpeningType, PlanHit, PlanPoint,
    RoomInfo, plan_drag_corner, plan_drag_room, plan_drag_wall, plan_hit, plan_opening_spot,
};

const SPACE: &str = "home";

fn space() -> String {
    SPACE.to_owned()
}

fn p(x: i32, y: i32) -> PlanPoint {
    PlanPoint { x, y }
}

struct Home {
    _phone: Phone,
    core: Arc<Core>,
}

impl Home {
    fn new() -> Self {
        let phone = Phone::new();
        let core = phone.start();
        Self {
            _phone: phone,
            core,
        }
    }

    fn add(&self, name: &str, level: i32, preset: &str) -> String {
        self.core
            .add_room(space(), name.to_owned(), level, preset.to_owned())
            .unwrap()
    }

    fn room(&self, id: &str) -> RoomInfo {
        let plan = self.core.home_plan(space()).unwrap();
        plan.rooms.into_iter().find(|room| room.id == id).unwrap()
    }

    fn set(&self, record: &str, field: &str, value: serde_json::Value) {
        self.core
            .set_field(
                space(),
                record.to_owned(),
                field.to_owned(),
                value.to_string(),
            )
            .unwrap();
    }
}

#[test]
fn rooms_are_added_wall_to_wall() {
    let home = Home::new();
    let kitchen = home.add("Küche", 0, "medium");
    let hall = home.add("Flur", 0, "hall");
    let attic = home.add("Dachboden", 1, "l_shape");
    let plan = home.core.home_plan(space()).unwrap();
    assert_eq!(plan.levels, [0, 1]);
    let names: Vec<_> = plan.rooms.iter().map(|room| room.name.as_str()).collect();
    assert_eq!(names, ["Flur", "Küche", "Dachboden"]);

    assert_eq!(
        home.room(&kitchen).outline,
        [p(0, 0), p(400, 0), p(400, 350), p(0, 350)]
    );
    assert_eq!(home.room(&kitchen).area, 14.0);
    // The hall stands against the kitchen's right wall; the attic starts its own storey.
    assert_eq!(home.room(&hall).outline[0], p(400, 0));
    assert_eq!(home.room(&attic).outline[0], p(0, 0));
    assert_eq!(home.room(&attic).outline.len(), 6);

    assert!(matches!(
        home.core
            .add_room(space(), "  ".to_owned(), 0, "small".to_owned()),
        Err(CoreError::Invalid { .. })
    ));
    assert!(matches!(
        home.core
            .add_room(space(), "Bad".to_owned(), 0, "castle".to_owned()),
        Err(CoreError::Invalid { .. })
    ));
}

#[test]
fn a_drag_is_worked_out_first_and_written_when_it_ends() {
    let home = Home::new();
    let kitchen = home.add("Küche", 0, "medium");
    let hall = home.add("Flur", 0, "hall");
    let plan = home.core.home_plan(space()).unwrap();

    assert_eq!(
        plan_hit(plan.clone(), 0, p(398, 4), 15, Some(hall.clone())),
        PlanHit::Corner {
            room: hall.clone(),
            corner: 0
        }
    );
    assert_eq!(
        plan_hit(plan.clone(), 0, p(200, 345), 15, None),
        PlanHit::Wall {
            room: kitchen.clone(),
            wall: 2,
            at: 200
        }
    );

    // The hall's bottom right corner, pulled down to the kitchen's depth.
    let dragged = plan_drag_corner(plan.clone(), hall.clone(), 2, p(548, 357), 20);
    assert!(dragged.valid);
    assert_eq!(dragged.outline[2], p(550, 350));
    // Pulled across the room, the walls would cross.
    assert!(!plan_drag_corner(plan.clone(), hall.clone(), 2, p(450, -200), 20).valid);
    // Nothing is written until the finger lifts.
    assert_eq!(home.room(&hall).outline[2], p(550, 400));
    home.core
        .set_outline(space(), hall.clone(), dragged.outline)
        .unwrap();
    assert_eq!(home.room(&hall).outline[2], p(550, 350));
    assert!(matches!(
        home.core.set_outline(
            space(),
            hall.clone(),
            vec![p(0, 0), p(300, 300), p(300, 0), p(0, 300)]
        ),
        Err(CoreError::Invalid { .. })
    ));

    let wider = plan_drag_wall(plan.clone(), kitchen.clone(), 3, -98, 40, 20);
    assert!(wider.valid);
    assert_eq!(
        (wider.outline[3], wider.outline[0]),
        (p(-100, 350), p(-100, 0))
    );

    // A room dragged near another docks onto it.
    assert_eq!(plan_drag_room(plan, hall, 7, -4, 20), p(0, 0));
}

#[test]
fn doors_windows_and_furniture_follow_their_room() {
    let home = Home::new();
    let room = home.add("Wohnzimmer", 0, "large");
    let door = home
        .core
        .add_opening(space(), room.clone(), 0, 400, OpeningType::Door)
        .unwrap();
    let window = home
        .core
        .add_opening(space(), room.clone(), 2, 0, OpeningType::Window)
        .unwrap();
    let opening = |id: &str| {
        let room = home.room(&room);
        room.openings
            .into_iter()
            .find(|opening| opening.id == id)
            .unwrap()
    };
    // The window was wanted in the corner and sits as near to it as it fits.
    assert_eq!((opening(&window).at, opening(&window).width), (65, 120));

    // A new corner left of the door: the door is on the next wall now, the window one further.
    home.core.add_corner(space(), room.clone(), 0, 300).unwrap();
    assert_eq!((opening(&door).wall, opening(&door).at), (1, 100));
    assert_eq!(opening(&window).wall, 3);
    assert_eq!(home.room(&room).area, 24.75);

    // Sliding the door to a point near the left wall puts it there.
    let plan = home.core.home_plan(space()).unwrap();
    let spot = plan_opening_spot(plan, room.clone(), p(10, 200), 90).unwrap();
    assert_eq!((spot.wall, spot.at), (4, 250));
    home.core
        .set_opening(space(), door.clone(), spot.wall, spot.at, 100)
        .unwrap();
    assert_eq!((opening(&door).wall, opening(&door).width), (4, 100));

    // Without that corner again, what was in its two walls is gone.
    home.core
        .set_opening(space(), door.clone(), 1, 100, 90)
        .unwrap();
    home.core.remove_corner(space(), room.clone(), 1).unwrap();
    let left = home.room(&room);
    assert_eq!(left.outline.len(), 4);
    assert_eq!(left.openings.len(), 1);
    assert_eq!(
        (left.openings[0].id.as_str(), left.openings[0].wall),
        (window.as_str(), 2)
    );

    let sofa = home
        .core
        .add_furniture(space(), room.clone(), "sofa".to_owned())
        .unwrap();
    let placed = home.room(&room).furniture.remove(0);
    assert_eq!((placed.x, placed.y, placed.width), (275, 225, 200));
    // Two quick taps count twice, whatever the screen showed in between.
    for _ in 0..2 {
        home.core.turn_furniture(space(), sofa.clone(), 45).unwrap();
        home.core
            .widen_opening(space(), window.clone(), 10)
            .unwrap();
    }
    assert_eq!(home.room(&room).furniture[0].turn, 90);
    assert_eq!(
        home.room(&room).openings[0].width,
        left.openings[0].width + 20
    );
    home.core
        .turn_furniture(space(), sofa.clone(), 300)
        .unwrap();
    assert_eq!(home.room(&room).furniture[0].turn, 30);
    home.core
        .set_furniture(
            space(),
            FurnitureInfo {
                name: " Omas Sofa ".to_owned(),
                turn: 450,
                ..placed
            },
        )
        .unwrap();
    home.core
        .move_room(space(), room.clone(), 100, -50)
        .unwrap();
    let moved = home.room(&room);
    assert_eq!(moved.outline[0], p(100, -50));
    let sofa_now = &moved.furniture[0];
    assert_eq!(
        (
            sofa_now.id.as_str(),
            sofa_now.name.as_str(),
            sofa_now.x,
            sofa_now.y,
            sofa_now.turn
        ),
        (sofa.as_str(), "Omas Sofa", 375, 175, 90)
    );

    let model = home.core.home_model(space(), None, None).unwrap();
    assert_eq!(&model[0..4], b"glTF");
    assert!(home.core.home_model(space(), Some(3), None).unwrap().len() < model.len());

    home.core.delete_room(space(), room).unwrap();
    assert!(home.core.home_plan(space()).unwrap().rooms.is_empty());
    assert!(home.core.records(space()).unwrap().is_empty());
}

#[test]
fn jobs_that_come_round_say_when_they_are_due() {
    let home = Home::new();
    let cellar = home.add("Keller", -1, "small");
    let save = |name: &str, room: Option<String>, every| {
        home.core
            .save_maintenance(space(), None, name.to_owned(), String::new(), room, every)
            .unwrap()
    };
    let filter = save("Filter der Dunstabzugshaube", None, 90);
    let boiler = save("Heizung warten", Some(cellar), 365);
    let smoke = save("Rauchmelder prüfen", None, 30);
    let day = 24 * 60 * 60 * 1000_i64;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    // The boiler was serviced 360 days ago, the smoke alarms 40 days ago.
    home.set(&boiler, "done", (now - 360 * day).into());
    home.set(&smoke, "done", (now - 40 * day).into());

    let jobs = home.core.maintenance(space()).unwrap();
    let seen: Vec<_> = jobs
        .iter()
        .map(|job| (job.id.as_str(), job.state, job.days_left))
        .collect();
    assert_eq!(
        seen,
        [
            (filter.as_str(), MaintenanceState::Due, None),
            (smoke.as_str(), MaintenanceState::Due, Some(-10)),
            (boiler.as_str(), MaintenanceState::Soon, Some(5)),
        ]
    );
    assert_eq!(jobs[2].room_name.as_deref(), Some("Keller"));

    home.core.maintenance_done(space(), filter.clone()).unwrap();
    let jobs = home.core.maintenance(space()).unwrap();
    let done = jobs.last().unwrap();
    assert_eq!(
        (done.id.as_str(), done.state, done.days_left),
        (filter.as_str(), MaintenanceState::Fine, Some(90))
    );

    assert!(matches!(
        home.core
            .save_maintenance(space(), None, "Nie".to_owned(), String::new(), None, 0),
        Err(CoreError::Invalid { .. })
    ));
    assert!(matches!(
        home.core.maintenance_done(space(), "nothing".to_owned()),
        Err(CoreError::Invalid { .. })
    ));
}

#[test]
fn meters_say_what_was_used() {
    let home = Home::new();
    let power = home
        .core
        .save_meter(
            space(),
            None,
            "Strom".to_owned(),
            "kWh".to_owned(),
            "1ESY-42".to_owned(),
        )
        .unwrap();
    let day = 24 * 60 * 60 * 1000_i64;
    let first = home
        .core
        .add_reading(space(), power.clone(), 1000.0)
        .unwrap();
    let second = home
        .core
        .add_reading(space(), power.clone(), 1070.0)
        .unwrap();
    let third = home.core.add_reading(space(), power.clone(), 12.5).unwrap();
    // Read thirty days ago, ten days ago, and today from a new meter.
    let now = home.core.meters(space()).unwrap()[0].readings[0].at;
    home.set(&first, "at", (now - 30 * day).into());
    home.set(&second, "at", (now - 10 * day).into());
    home.set(&third, "at", now.into());

    let meter = home.core.meters(space()).unwrap().remove(0);
    assert_eq!((meter.name.as_str(), meter.unit.as_str()), ("Strom", "kWh"));
    let used: Vec<_> = meter.readings.iter().map(|r| (r.value, r.used)).collect();
    assert_eq!(used, [(12.5, None), (1070.0, Some(70.0)), (1000.0, None)]);
    assert_eq!(meter.per_day, None);

    home.core.delete_record(space(), third).unwrap();
    assert_eq!(home.core.meters(space()).unwrap()[0].per_day, Some(3.5));
    assert!(matches!(
        home.core.add_reading(space(), power.clone(), f64::NAN),
        Err(CoreError::Invalid { .. })
    ));

    home.core.delete_meter(space(), power).unwrap();
    assert!(home.core.records(space()).unwrap().is_empty());
}

#[test]
fn the_manual_is_sorted_by_topic_and_knows_the_wifi() {
    let home = Home::new();
    let entry = |topic: &str, title: &str, network: &str, password: &str| ManualInfo {
        id: String::new(),
        topic: topic.to_owned(),
        title: title.to_owned(),
        text: String::new(),
        network: network.to_owned(),
        password: password.to_owned(),
        wifi_code: None,
    };
    home.core
        .save_manual(space(), entry("water", "Haupthahn", "", ""))
        .unwrap();
    let wifi = home
        .core
        .save_manual(
            space(),
            entry("wifi", "Gäste-WLAN", "Hopper-Gast", "kaffee;kuchen"),
        )
        .unwrap();
    home.core
        .save_manual(space(), entry("emergency", "Notruf", "ignored", ""))
        .unwrap();
    let manual = home.core.manual(space()).unwrap();
    let titles: Vec<_> = manual.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, ["Notruf", "Gäste-WLAN", "Haupthahn"]);
    assert_eq!(manual[0].wifi_code, None);
    assert_eq!(
        manual[1].wifi_code.as_deref(),
        Some(r"WIFI:T:WPA;S:Hopper-Gast;P:kaffee\;kuchen;;")
    );

    let changed = ManualInfo {
        title: "WLAN für Gäste".to_owned(),
        ..manual[1].clone()
    };
    assert_eq!(home.core.save_manual(space(), changed).unwrap(), wifi);
    assert_eq!(home.core.manual(space()).unwrap().len(), 3);
    assert!(matches!(
        home.core
            .save_manual(space(), entry("garden", "Beet", "", "")),
        Err(CoreError::Invalid { .. })
    ));
}
