//! Keeping the home running: recurring maintenance, meter readings and the
//! house manual.

use serde_json::json;

use crate::family::now_millis;
use crate::home::{int, named, number, text};
use crate::{Core, CoreError};

const MAINTENANCE: &str = "maintenance";
const METER: &str = "meter";
const READING: &str = "reading";
const MANUAL: &str = "manual";

const DAY: i64 = 24 * 60 * 60 * 1000;
/// How many days before it is due a job counts as coming up.
const SOON_DAYS: i64 = 7;

/// What the manual's entries are about, in the order they are shown. The
/// names are the texts `home_topic_<id>`.
const TOPICS: &[&str] = &[
    "emergency",
    "wifi",
    "water",
    "power",
    "gas",
    "heating",
    "waste",
    "other",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MaintenanceState {
    /// Due today, overdue, or never done.
    Due,
    /// Due within a week.
    Soon,
    Fine,
}

/// A job that comes round again: descale the kettle, service the boiler.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MaintenanceInfo {
    pub id: String,
    pub name: String,
    pub note: String,
    /// The room it belongs to, if any, and that room's name.
    pub room: Option<String>,
    pub room_name: Option<String>,
    pub every_days: u32,
    /// When it was last done, in milliseconds since 1970; `None`: never.
    pub last_done: Option<i64>,
    pub state: MaintenanceState,
    /// Days until it is due; negative when it is overdue. `None`: never done.
    pub days_left: Option<i32>,
}

/// One reading of a meter.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ReadingInfo {
    pub id: String,
    /// Milliseconds since 1970.
    pub at: i64,
    pub value: f64,
    /// What was used since the reading before. `None` for the first one,
    /// and when the meter shows less than before: it was replaced.
    pub used: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MeterInfo {
    pub id: String,
    pub name: String,
    /// What it counts in: kWh, m³.
    pub unit: String,
    /// The number on the device, for the supplier.
    pub number: String,
    /// Newest first.
    pub readings: Vec<ReadingInfo>,
    /// Use per day between the last two readings.
    pub per_day: Option<f64>,
}

/// An entry of the house manual.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ManualInfo {
    pub id: String,
    /// One of [`manual_topics`].
    pub topic: String,
    pub title: String,
    pub text: String,
    /// For the topic `wifi`: the network's name and password.
    pub network: String,
    pub password: String,
    /// What a phone's camera reads to join the network, to show as a QR
    /// code. `None` without a network name.
    pub wifi_code: Option<String>,
}

/// What the manual's entries can be about, in the order they are shown.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn manual_topics() -> Vec<String> {
    TOPICS.iter().map(|topic| (*topic).to_owned()).collect()
}

/// The text of a QR code that lets a phone join a wireless network.
fn wifi_code(network: &str, password: &str) -> Option<String> {
    if network.is_empty() {
        return None;
    }
    let escaped = |text: &str| {
        text.chars()
            .flat_map(|c| {
                matches!(c, '\\' | ';' | ',' | ':' | '"')
                    .then_some('\\')
                    .into_iter()
                    .chain([c])
            })
            .collect::<String>()
    };
    Some(if password.is_empty() {
        format!("WIFI:T:nopass;S:{};;", escaped(network))
    } else {
        format!(
            "WIFI:T:WPA;S:{};P:{};;",
            escaped(network),
            escaped(password)
        )
    })
}

fn short(text: &str, most: usize, what: &str) -> Result<String, CoreError> {
    let text = text.trim();
    if text.chars().count() > most {
        return Err(CoreError::Invalid {
            reason: format!("{what} has at most {most} characters"),
        });
    }
    Ok(text.to_owned())
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// The home's recurring jobs: what is due first, then what comes up.
    pub fn maintenance(&self, space: String) -> Result<Vec<MaintenanceInfo>, CoreError> {
        let now = now_millis() as i64;
        let rooms = self.home_plan(space.clone())?.rooms;
        let mut jobs: Vec<MaintenanceInfo> = self
            .of_kind(&space, MAINTENANCE)?
            .into_iter()
            .map(|(id, record)| {
                let every_days = int(&record, "every_days").unwrap_or(30).clamp(1, 3650) as u32;
                let last_done = number(&record, "done").map(|done| done as i64);
                // By the calendar, not by the hour: done at noon today, a job
                // of every 30 days is due in 30 days, not in 29.
                let days_left = last_done.map(|done| {
                    (done.div_euclid(DAY) + i64::from(every_days) - now.div_euclid(DAY)) as i32
                });
                let room = text(&record, "room").filter(|room| !room.is_empty());
                MaintenanceInfo {
                    id,
                    name: text(&record, "name").unwrap_or_default(),
                    note: text(&record, "note").unwrap_or_default(),
                    room_name: room.as_ref().and_then(|room| {
                        rooms.iter().find(|r| &r.id == room).map(|r| r.name.clone())
                    }),
                    room,
                    every_days,
                    last_done,
                    state: match days_left {
                        None => MaintenanceState::Due,
                        Some(days) if days <= 0 => MaintenanceState::Due,
                        Some(days) if i64::from(days) <= SOON_DAYS => MaintenanceState::Soon,
                        Some(_) => MaintenanceState::Fine,
                    },
                    days_left,
                }
            })
            .collect();
        jobs.sort_by(|a, b| {
            (a.days_left.unwrap_or(i32::MIN), &a.name, &a.id).cmp(&(
                b.days_left.unwrap_or(i32::MIN),
                &b.name,
                &b.id,
            ))
        });
        Ok(jobs)
    }

    /// Makes a recurring job, or changes the one with `id`, and returns
    /// its id.
    pub fn save_maintenance(
        &self,
        space: String,
        id: Option<String>,
        name: String,
        note: String,
        room: Option<String>,
        every_days: u32,
    ) -> Result<String, CoreError> {
        if !(1..=3650).contains(&every_days) {
            return Err(CoreError::Invalid {
                reason: "a job comes round every 1 to 3650 days".to_owned(),
            });
        }
        let fields = vec![
            ("name", json!(named(&name)?)),
            ("note", json!(short(&note, 2000, "a note")?)),
            ("room", json!(room.unwrap_or_default())),
            ("every_days", json!(every_days)),
        ];
        match id {
            Some(id) => {
                self.one(&space, MAINTENANCE, &id)?;
                self.put(&space, &id, fields)?;
                Ok(id)
            }
            None => self.create(&space, MAINTENANCE, fields),
        }
    }

    /// Notes that a job was done just now.
    pub fn maintenance_done(&self, space: String, id: String) -> Result<(), CoreError> {
        self.one(&space, MAINTENANCE, &id)?;
        self.put(&space, &id, vec![("done", json!(now_millis()))])
    }

    /// The home's meters with their readings.
    pub fn meters(&self, space: String) -> Result<Vec<MeterInfo>, CoreError> {
        let readings = self.of_kind(&space, READING)?;
        let mut meters: Vec<MeterInfo> = self
            .of_kind(&space, METER)?
            .into_iter()
            .map(|(id, record)| {
                let mut own: Vec<ReadingInfo> = readings
                    .iter()
                    .filter(|(_, reading)| text(reading, "meter").as_deref() == Some(&id))
                    .filter_map(|(reading_id, reading)| {
                        Some(ReadingInfo {
                            id: reading_id.clone(),
                            at: number(reading, "at")? as i64,
                            value: number(reading, "value")?,
                            used: None,
                        })
                    })
                    .collect();
                own.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
                for i in 1..own.len() {
                    let used = own[i].value - own[i - 1].value;
                    own[i].used = (used >= 0.0).then_some(used);
                }
                let per_day = own.last().and_then(|last| {
                    let before = &own[own.len().checked_sub(2)?];
                    let days = (last.at - before.at) as f64 / DAY as f64;
                    (days > 0.0).then_some(last.used? / days)
                });
                own.reverse();
                MeterInfo {
                    id,
                    name: text(&record, "name").unwrap_or_default(),
                    unit: text(&record, "unit").unwrap_or_default(),
                    number: text(&record, "number").unwrap_or_default(),
                    readings: own,
                    per_day,
                }
            })
            .collect();
        meters.sort_by(|a, b| (a.name.to_lowercase(), &a.id).cmp(&(b.name.to_lowercase(), &b.id)));
        Ok(meters)
    }

    /// Makes a meter, or changes the one with `id`, and returns its id.
    pub fn save_meter(
        &self,
        space: String,
        id: Option<String>,
        name: String,
        unit: String,
        number: String,
    ) -> Result<String, CoreError> {
        let fields = vec![
            ("name", json!(named(&name)?)),
            ("unit", json!(short(&unit, 12, "a unit")?)),
            ("number", json!(short(&number, 40, "a meter's number")?)),
        ];
        match id {
            Some(id) => {
                self.one(&space, METER, &id)?;
                self.put(&space, &id, fields)?;
                Ok(id)
            }
            None => self.create(&space, METER, fields),
        }
    }

    /// Notes what a meter shows right now and returns the reading's id.
    pub fn add_reading(
        &self,
        space: String,
        meter: String,
        value: f64,
    ) -> Result<String, CoreError> {
        self.one(&space, METER, &meter)?;
        if !value.is_finite() || value < 0.0 {
            return Err(CoreError::Invalid {
                reason: "a reading is a number from zero up".to_owned(),
            });
        }
        self.create(
            &space,
            READING,
            vec![
                ("meter", json!(meter)),
                ("value", json!(value)),
                ("at", json!(now_millis())),
            ],
        )
    }

    /// Deletes a meter and its readings.
    pub fn delete_meter(&self, space: String, meter: String) -> Result<(), CoreError> {
        self.one(&space, METER, &meter)?;
        for (id, reading) in self.of_kind(&space, READING)? {
            if text(&reading, "meter").as_deref() == Some(&meter) {
                self.remove(&space, &id)?;
            }
        }
        self.remove(&space, &meter)
    }

    /// The house manual, by topic.
    pub fn manual(&self, space: String) -> Result<Vec<ManualInfo>, CoreError> {
        let mut entries: Vec<ManualInfo> = self
            .of_kind(&space, MANUAL)?
            .into_iter()
            .map(|(id, record)| {
                let topic = text(&record, "topic")
                    .filter(|topic| TOPICS.contains(&topic.as_str()))
                    .unwrap_or_else(|| "other".to_owned());
                let network = text(&record, "network").unwrap_or_default();
                let password = text(&record, "password").unwrap_or_default();
                ManualInfo {
                    id,
                    title: text(&record, "title").unwrap_or_default(),
                    text: text(&record, "text").unwrap_or_default(),
                    wifi_code: (topic == "wifi")
                        .then(|| wifi_code(&network, &password))
                        .flatten(),
                    topic,
                    network,
                    password,
                }
            })
            .collect();
        let order = |topic: &str| TOPICS.iter().position(|t| *t == topic);
        entries.sort_by(|a, b| {
            (order(&a.topic), a.title.to_lowercase(), &a.id).cmp(&(
                order(&b.topic),
                b.title.to_lowercase(),
                &b.id,
            ))
        });
        Ok(entries)
    }

    /// Makes an entry of the manual, or changes the one with `entry.id`
    /// (empty for a new one), and returns its id. `wifi_code` is worked
    /// out and not stored.
    pub fn save_manual(&self, space: String, entry: ManualInfo) -> Result<String, CoreError> {
        if !TOPICS.contains(&entry.topic.as_str()) {
            return Err(CoreError::Invalid {
                reason: "there is no such topic".to_owned(),
            });
        }
        let fields = vec![
            ("topic", json!(entry.topic)),
            ("title", json!(named(&entry.title)?)),
            ("text", json!(short(&entry.text, 8000, "a text")?)),
            (
                "network",
                json!(short(&entry.network, 64, "a network's name")?),
            ),
            (
                "password",
                json!(short(&entry.password, 128, "a password")?),
            ),
        ];
        if entry.id.is_empty() {
            self.create(&space, MANUAL, fields)
        } else {
            self.one(&space, MANUAL, &entry.id)?;
            self.put(&space, &entry.id, fields)?;
            Ok(entry.id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_network_becomes_a_code_that_phones_read() {
        assert_eq!(wifi_code("", "secret"), None);
        assert_eq!(
            wifi_code("Hopper", "x;y:z").as_deref(),
            Some(r"WIFI:T:WPA;S:Hopper;P:x\;y\:z;;")
        );
        assert_eq!(
            wifi_code("Gäste", "").as_deref(),
            Some("WIFI:T:nopass;S:Gäste;;")
        );
    }
}
