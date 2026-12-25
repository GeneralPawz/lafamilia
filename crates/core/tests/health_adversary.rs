//! A randomised adversary for the health vaults: a small household of real
//! cores on the real test server, a transport between them that a hostile
//! server controls, and a seeded generator that mixes what people do with
//! what the server does. After every step four invariants are checked
//! against a plain model:
//!
//! 1. SECRECY: what a phone sends for a vault after it has learned that
//!    somebody was taken out never opens with a key that person, or the
//!    server, holds.
//! 2. KEYS: nobody whose key was checked is replaced by another key without
//!    `Changed` or `Newcomer`, and nothing is shared with a key the person
//!    has not accepted.
//! 3. NO SILENT LOSS: what a phone showed as saved stays readable on it, and
//!    once the server is honest again and everybody has synced, every phone
//!    that should see it reads it or shows a problem on the vault.
//! 4. LIVENESS: a sync ends after a bounded number of requests.
//!
//! The limits that `docs/health-vaults.md` accepts are expressed where they
//! are applied: the hostile side only goes for what a phone has seen before
//! (section 7, first contact), a removal counts from the moment a phone has
//! learned it (section 7, "a removal that has not reached a phone"), entries
//! are judged by what their phone knew when it sealed them (section 7,
//! "edits sealed offline before the change"), nobody forges entries with a
//! former reader's key (section 7, "forging entries, since they hold the
//! key": the generator does not do it), and what only a lost phone held is
//! not expected (section 2, "Losing everything", and section 7, "the data is
//! gone"). The server that deletes everything is generated (`Wipe`), and
//! the phones are expected to bring the vaults back.
//!
//! Run it: `cargo test -p lafamilia-core --test health_adversary`.
//! `LAFAMILIA_ADVERSARY_SEEDS=200` runs more seeds, `LAFAMILIA_ADVERSARY_FIRST`
//! starts at another one, `LAFAMILIA_ADVERSARY_STEPS=30` makes the runs longer, `LAFAMILIA_ADVERSARY_SHRINK=0` skips shrinking.
//! A failure prints its seed and the shortest list of steps it found; the
//! list can be replayed with `replay`.

mod common;
#[path = "health_adversary/hostile.rs"]
mod hostile;
#[path = "health_adversary/model.rs"]
mod model;
#[path = "health_adversary/steps.rs"]
mod steps;
#[path = "health_adversary/world.rs"]
mod world;

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use hostile::Swap;
use lafamilia_core::HealthProblem;
use model::{Model, Violation};
use steps::{P, Spec, Step, Who, accept};
use world::{ALMA, BEN, RITA, ROSA, TOM, World};

// --- doing a run -----------------------------------------------------------

type Failure = (usize, Violation);

async fn after(world: &mut World, m: &mut Model, step: Option<&Step>) -> Result<(), Violation> {
    let also = step
        .and_then(Step::phone)
        .and_then(|phone| steps::phone_of(world, phone));
    let acted = m.touched(world, also);
    m.harvest(world).await;
    m.learn(world, &acted);
    m.scan_sends(world)?;
    m.check_trust(world, &acted)?;
    m.accept_shown(world, &acted);
    m.check_kept(world, &acted)
}

/// The server is honest again, everybody syncs, and a phone that shows a
/// problem does what the documents say: accepts the key, brings the vault
/// back. Then every phone must read what it should.
async fn finish(world: &mut World, m: &mut Model) -> Result<(), Violation> {
    for ph in &world.phones {
        ph.gate.arm(None);
    }
    for _ in 0..3 {
        for p in world.live() {
            world.phones[p].gate.reset();
            let ph = &world.phones[p];
            let _ = ph.core.health_unlock();
            // Opening the health page: it also repairs what another phone
            // brought back from an older state in the round before.
            let _ = ph.core.refresh_households().await;
            let _ = ph.core.health_refresh().await;
            let _ = ph.core.sync().await;
            if let Ok(members) = ph.core.health_members() {
                for member in members {
                    accept(world, m, p, &member.person_id).await;
                }
            }
            let ph = &world.phones[p];
            let missing: Vec<String> = ph
                .core
                .health_vaults()
                .map(|all| {
                    all.into_iter()
                        .filter(|v| v.problem == Some(HealthProblem::Missing))
                        .map(|v| v.person_id)
                        .collect()
                })
                .unwrap_or_default();
            for person in missing {
                let _ = ph.core.health_restore_vaults(person).await;
            }
            after(world, m, None).await?;
        }
    }
    m.check_everywhere(world).await
}

/// Adds what the hostile server was doing to the report of a violation.
fn armed(world: &World, mut v: Violation) -> Violation {
    let active: Vec<String> = world
        .phones
        .iter()
        .enumerate()
        .filter_map(|(p, ph)| {
            let attack = ph
                .gate
                .state
                .lock()
                .unwrap()
                .attack
                .as_ref()
                .map(hostile::Attack::name)?;
            Some(format!("{}: {attack}", model::who(world, p)))
        })
        .collect();
    if !active.is_empty() {
        v.detail = format!("{} [hostile: {}]", v.detail, active.join(", "));
    }
    v
}

async fn execute(steps: &[Step]) -> Result<usize, Failure> {
    let trace = std::env::var("LAFAMILIA_ADVERSARY_TRACE").is_ok();
    let started = Instant::now();
    let mut world = World::start().await;
    let mut m = Model::default();
    let _ = after(&mut world, &mut m, None).await;
    if trace {
        eprintln!("world {:.2} s", started.elapsed().as_secs_f32());
    }
    for (i, step) in steps.iter().enumerate() {
        let at = Instant::now();
        if let Err(v) = step.run(&mut world, &mut m).await {
            return Err((i, armed(&world, v)));
        }
        let ran = at.elapsed().as_secs_f32();
        if let Err(v) = after(&mut world, &mut m, Some(step)).await {
            return Err((i, armed(&world, v)));
        }
        if trace {
            eprintln!(
                "{i:2} {ran:.2} + {:.2} s {step:?}",
                at.elapsed().as_secs_f32() - ran
            );
            for p in world.live() {
                let ph = &world.phones[p];
                if let Ok(all) = ph.core.health_vaults() {
                    let all: Vec<String> = all
                        .iter()
                        .filter(|v| v.person_id == world.people[0].id)
                        .map(|v| {
                            format!(
                                "{:?}:{:?}/r{}/u{}",
                                v.area.map(|a| format!("{a:?}")[..2].to_owned()),
                                v.problem,
                                v.readers.len(),
                                v.unreadable
                            )
                        })
                        .collect();
                    eprintln!("      {}: {}", model::who(&world, p), all.join(" "));
                }
            }
        }
    }
    if let Err(v) = finish(&mut world, &mut m).await {
        return Err((steps.len(), armed(&world, v)));
    }
    Ok(steps.len())
}

/// Runs the steps on a world of their own, on a thread of their own: a
/// panic of the core is a failure like any other.
fn run(steps: &[Step]) -> Result<usize, Failure> {
    let steps = steps.to_vec();
    let handle = std::thread::Builder::new()
        .stack_size(32 << 20)
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime");
            rt.block_on(execute(&steps))
        })
        .expect("a thread");
    handle.join().unwrap_or_else(|panic| {
        let text = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_default();
        Err((
            usize::MAX,
            Violation {
                invariant: "PANIC",
                detail: text,
            },
        ))
    })
}

// --- the generator -----------------------------------------------------------

/// `LAFAMILIA_ADVERSARY_WITHOUT=forge,fork,swap,erased,burst` leaves a kind
/// of attack out, to look past a hole that is known and not fixed yet.
fn without(kind: &str) -> bool {
    std::env::var("LAFAMILIA_ADVERSARY_WITHOUT")
        .is_ok_and(|list| list.split(',').any(|k| k == kind))
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        Self((z ^ (z >> 31)) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11
    }

    fn below(&mut self, n: u64) -> u8 {
        (self.next() % n) as u8
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[(self.next() % of.len() as u64) as usize]
    }

    fn phone(&mut self) -> P {
        (self.pick(&[0, 0, 0, 1, 1, 2, 3]), self.below(2))
    }

    /// Mostly Rosa's, Tom's and Ben's vaults.
    fn subject(&mut self) -> u8 {
        self.pick(&[0, 0, 0, 1, 1, 2, 3, 4, 4, 4])
    }

    fn area(&mut self) -> u8 {
        self.pick(&[1, 1, 1, 0, 2, 3])
    }

    fn who(&mut self) -> Who {
        match self.below(4) {
            0 => Who::Server,
            1 => Who::Person(self.pick(&[1, 2, 0])),
            2 => Who::Stolen(self.pick(&[1, 0, 2])),
            _ => Who::Person(1),
        }
    }

    fn spec(&mut self) -> Spec {
        loop {
            let spec = self.any_spec();
            let kind = match spec {
                Spec::Forge { .. } => "forge",
                Spec::Fork { .. } => "fork",
                Spec::Swap { .. } => "swap",
                Spec::Hide { erased: true, .. } => "erased",
                _ => "",
            };
            if kind.is_empty() || !without(kind) {
                return spec;
            }
        }
    }

    fn any_spec(&mut self) -> Spec {
        let (subject, area) = (self.subject(), self.area());
        match self.below(11) {
            0 => Spec::Hide {
                subject,
                area,
                erased: false,
            },
            1 => Spec::Hide {
                subject,
                area,
                erased: true,
            },
            2 => Spec::Withhold { subject, area },
            3 => Spec::Garble { subject, area },
            4 => Spec::Older { subject, area },
            5 | 6 => Spec::Forge {
                subject,
                area,
                signer: self.who(),
            },
            7 => Spec::Fork {
                subject,
                area,
                depth: self.below(3),
                signer: self.who(),
                second: self.chance(50),
            },
            8 => Spec::Swap {
                person: self.pick(&[1, 1, 2, 3, 0]),
                how: self.pick(&[Swap::Key, Swap::Name, Swap::IdKey, Swap::IdKey]),
            },
            9 => Spec::Drop,
            _ => Spec::Generation,
        }
    }

    fn step(&mut self) -> Step {
        let (phone, subject, area) = (self.phone(), self.subject(), self.area());
        match self.below(100) {
            0..=17 => Step::Write {
                phone,
                subject,
                area,
            },
            18..=33 => Step::Sync {
                phone,
                full: self.chance(60),
            },
            34..=39 => Step::Share {
                phone,
                subject,
                area,
                with: self.below(4),
            },
            40..=46 => Step::Unshare {
                phone,
                subject,
                area,
                with: self.below(4),
            },
            47..=49 => Step::Lock { phone },
            50..=53 => Step::Unlock { phone },
            54..=56 => Step::Delete {
                phone,
                nth: self.below(8),
            },
            57 if !without("burst") => Step::Burst {
                phone,
                subject,
                area,
            },
            58..=59 => Step::Erase {
                phone,
                subject,
                area,
            },
            60..=62 => Step::SetUpChild {
                phone,
                with: self.below(3),
            },
            63..=64 => Step::SetUp {
                person: self.pick(&[2, 3]),
            },
            65..=66 => Step::Link {
                person: self.pick(&[0, 0, 1]),
            },
            67 => Step::StartOver {
                person: self.pick(&[1, 1, 0, 2]),
            },
            68..=69 => Step::Remove {
                by: self.below(2),
                person: self.pick(&[1, 1, 2, 3]),
                leave: self.chance(30),
            },
            70..=71 => Step::ReAdd {
                person: self.pick(&[1, 2, 3]),
            },
            72..=75 => Step::BringBack { phone, subject },
            76..=79 => Step::Accept {
                phone,
                person: self.below(4),
            },
            80..=83 => Step::Verify {
                a: phone,
                b: self.phone(),
            },
            84 if self.chance(50) => Step::EraseStranded { phone, subject },
            84 => Step::Forget { phone, subject },
            85..=86 => Step::Backup,
            87..=88 => Step::Restore,
            89 => Step::Wipe,
            90..=96 => Step::Hostile {
                phone,
                spec: self.spec(),
            },
            57 => Step::Write {
                phone,
                subject,
                area,
            },
            _ => Step::Honest { phone },
        }
    }

    /// A short story that needs several steps to go the right way, with
    /// the details chosen at random. Random steps alone find these only
    /// after very many runs.
    fn block(&mut self, out: &mut Vec<Step>) {
        let r = (ROSA as u8, 0);
        let r2 = (ROSA as u8, 1);
        let b = (BEN as u8, 0);
        let area = self.pick(&[1, 1, 2, 2, 3, 0]);
        let sync = |phone, full| Step::Sync { phone, full };
        let only = std::env::var("LAFAMILIA_ADVERSARY_ONLY")
            .ok()
            .and_then(|n| n.parse::<u8>().ok());
        let mut which = only.unwrap_or_else(|| self.below(12));
        while only.is_none()
            && ((which == 0 && without("forge"))
                || (which == 1 && without("swap"))
                || (which == 2 && without("erased"))
                || (which == 5 && without("burst"))
                || (which == 6 && without("fork")))
        {
            which = self.below(12);
        }
        match which {
            // A guardian is taken out of one area of the child's vaults, a
            // vault of the server's making appears, and "bring back".
            0 => {
                let signer = self.who();
                out.extend([
                    Step::SetUpChild { phone: r, with: 1 },
                    sync(r, true),
                    sync(b, true),
                    Step::Unshare {
                        phone: r,
                        subject: TOM as u8,
                        area,
                        with: BEN as u8,
                    },
                    Step::Write {
                        phone: r,
                        subject: TOM as u8,
                        area,
                    },
                    sync(r, false),
                    Step::Hostile {
                        phone: r,
                        spec: Spec::Forge {
                            subject: TOM as u8,
                            area,
                            signer,
                        },
                    },
                    sync(r, true),
                    Step::BringBack {
                        phone: r,
                        subject: TOM as u8,
                    },
                    sync(r, true),
                    Step::Honest { phone: r },
                ]);
            }
            // A checked person is swapped for the server's.
            1 => {
                let how = self.pick(&[Swap::IdKey, Swap::IdKey, Swap::Key, Swap::Name]);
                out.extend([
                    Step::Verify { a: r, b },
                    Step::Hostile {
                        phone: r,
                        spec: Spec::Swap {
                            person: BEN as u8,
                            how,
                        },
                    },
                    sync(r, true),
                    Step::Share {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                        with: BEN as u8,
                    },
                    Step::Honest { phone: r },
                ]);
            }
            // The server hides a vault and says it was erased, then "bring back".
            2 => {
                let subject = self.pick(&[ROSA as u8, ROSA as u8, TOM as u8]);
                let phone = if subject == TOM as u8 { b } else { r };
                out.extend([
                    Step::SetUpChild { phone: r, with: 1 },
                    Step::Write {
                        phone,
                        subject,
                        area,
                    },
                    sync(phone, false),
                    Step::Hostile {
                        phone,
                        spec: Spec::Hide {
                            subject,
                            area,
                            erased: true,
                        },
                    },
                    sync(phone, true),
                    Step::BringBack { phone, subject },
                    Step::Honest { phone },
                    sync(phone, true),
                ]);
            }
            // A phone that knows of a removal is not handed the new key.
            3 => {
                let with = self.pick(&[BEN as u8, BEN as u8, BEN as u8, ALMA as u8]);
                let attack = self.pick(&[
                    Spec::Withhold {
                        subject: ROSA as u8,
                        area,
                    },
                    Spec::Garble {
                        subject: ROSA as u8,
                        area,
                    },
                    Spec::Older {
                        subject: ROSA as u8,
                        area,
                    },
                ]);
                out.extend([
                    Step::Link { person: 0 },
                    Step::Share {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                        with,
                    },
                    sync(r2, true),
                    Step::Hostile {
                        phone: r2,
                        spec: attack,
                    },
                    Step::Unshare {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                        with,
                    },
                    sync(r2, true),
                    Step::Write {
                        phone: r2,
                        subject: ROSA as u8,
                        area,
                    },
                    sync(r2, false),
                    Step::Lock { phone: r2 },
                    sync(r2, false),
                    Step::Unlock { phone: r2 },
                    Step::Honest { phone: r2 },
                ]);
            }
            // Two phones, one locked, an area erased and made anew, "bring back".
            4 => {
                out.extend([
                    Step::Link { person: 0 },
                    sync(r2, true),
                    Step::Lock { phone: r2 },
                    Step::Share {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                        with: BEN as u8,
                    },
                    Step::Write {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                    },
                    sync(r, false),
                    sync(r2, false),
                    Step::Erase {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                    },
                    sync(r, true),
                    sync(r2, false),
                    Step::Unlock { phone: r2 },
                    sync(r2, true),
                    Step::BringBack {
                        phone: r2,
                        subject: ROSA as u8,
                    },
                    sync(r2, true),
                ]);
            }
            // A reader's phone after an honest restore.
            5 => out.extend([
                Step::Share {
                    phone: r,
                    subject: ROSA as u8,
                    area,
                    with: BEN as u8,
                },
                Step::Burst {
                    phone: r,
                    subject: ROSA as u8,
                    area,
                },
                sync(r, false),
                sync(b, true),
                Step::Backup,
                Step::Restore,
                sync(b, false),
                sync(b, false),
            ]),
            // A guardian who started over, and the key he left behind.
            6 => {
                let signer = self.pick(&[Who::Stolen(BEN as u8), Who::Stolen(BEN as u8)]);
                out.extend([
                    Step::SetUpChild { phone: r, with: 1 },
                    sync(b, true),
                    Step::Verify { a: r, b },
                    Step::StartOver { person: BEN as u8 },
                    sync(r, true),
                    Step::Verify { a: r, b },
                    Step::Hostile {
                        phone: r,
                        spec: Spec::Fork {
                            subject: TOM as u8,
                            area,
                            depth: 0,
                            signer,
                            second: true,
                        },
                    },
                    sync(r, true),
                    sync(r, true),
                    Step::Write {
                        phone: r,
                        subject: TOM as u8,
                        area,
                    },
                    sync(r, false),
                    Step::Honest { phone: r },
                ]);
            }
            // A person leaves the household while vaults are shared.
            7 => {
                let person = self.pick(&[BEN as u8, ALMA as u8, RITA as u8]);
                out.extend([
                    Step::SetUpChild { phone: r, with: 1 },
                    Step::Share {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                        with: person,
                    },
                    sync(r, true),
                    Step::Remove {
                        by: 0,
                        person,
                        leave: self.chance(30),
                    },
                    sync(r, true),
                    Step::Write {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                    },
                    sync(r, true),
                    Step::ReAdd { person },
                    sync(r, true),
                ]);
            }
            // The server loses what it holds and is restored from before.
            8 => {
                out.extend([
                    Step::Write {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                    },
                    sync(r, false),
                    Step::Backup,
                    Step::Write {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                    },
                    Step::Share {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                        with: BEN as u8,
                    },
                    sync(r, false),
                    self.pick(&[Step::Restore, Step::Wipe, Step::Wipe]),
                    sync(r, true),
                ]);
                // The answer to "bring back" may be lost, and a new phone asks.
                let lost = self.chance(50);
                if lost {
                    out.push(Step::Hostile {
                        phone: r,
                        spec: Spec::Drop,
                    });
                }
                out.extend([
                    Step::BringBack {
                        phone: r,
                        subject: ROSA as u8,
                    },
                    Step::Honest { phone: r },
                    sync(r, true),
                    sync(b, true),
                    Step::Link { person: 0 },
                    sync(r2, true),
                ]);
            }
            // An answer is lost after the server acted.
            9 => {
                let step = self.pick(&[
                    Step::Share {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                        with: BEN as u8,
                    },
                    Step::Unshare {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                        with: BEN as u8,
                    },
                    Step::BringBack {
                        phone: r,
                        subject: ROSA as u8,
                    },
                    Step::Erase {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                    },
                ]);
                out.extend([
                    Step::Write {
                        phone: r,
                        subject: ROSA as u8,
                        area,
                    },
                    Step::Hostile {
                        phone: r,
                        spec: Spec::Drop,
                    },
                    step,
                    sync(r, true),
                    Step::Honest { phone: r },
                    sync(r, true),
                    sync(b, true),
                ]);
            }
            // A phone that saw a removal while locked, and a server that goes back.
            11 => out.extend([
                Step::Link { person: 0 },
                Step::Backup,
                Step::Share {
                    phone: r,
                    subject: ROSA as u8,
                    area,
                    with: BEN as u8,
                },
                sync(r2, true),
                Step::Lock { phone: r2 },
                Step::Unshare {
                    phone: r,
                    subject: ROSA as u8,
                    area,
                    with: BEN as u8,
                },
                sync(r2, false),
                Step::Restore,
                sync(r2, false),
                Step::Unlock { phone: r2 },
                sync(r2, true),
                sync(r, true),
                sync(r, true),
                sync(r2, true),
            ]),
            // The data gets another name over and over.
            _ => out.extend([
                Step::Write {
                    phone: r,
                    subject: ROSA as u8,
                    area,
                },
                Step::Hostile {
                    phone: b,
                    spec: Spec::Generation,
                },
                sync(b, true),
                sync(r, true),
                Step::Honest { phone: b },
            ]),
        }
    }
}

fn generate(seed: u64) -> Vec<Step> {
    let mut rng = Rng::new(seed);
    let base = env_number("LAFAMILIA_ADVERSARY_STEPS", 14) as usize;
    let target = base + rng.next() as usize % base;
    let mut steps = Vec::new();
    let only = std::env::var("LAFAMILIA_ADVERSARY_ONLY").is_ok();
    while steps.len() < target {
        if rng.chance(if only { 100 } else { 30 }) {
            rng.block(&mut steps);
        } else {
            steps.push(rng.step());
        }
    }
    steps
}

// --- shrinking and reporting -------------------------------------------------

/// Drops steps while the run still fails with the same invariant: halves
/// first, then single steps. `budget` is the number of runs it may spend.
fn shrink(steps: Vec<Step>, failure: &Failure, mut budget: usize) -> Vec<Step> {
    let mut steps = steps;
    steps.truncate((failure.0 + 1).min(steps.len()));
    let mut size = steps.len().div_ceil(2);
    while size >= 1 && budget > 0 {
        let mut at = 0;
        let mut dropped = false;
        while at < steps.len() && budget > 0 {
            let end = (at + size).min(steps.len());
            let mut trial = steps.clone();
            trial.drain(at..end);
            budget -= 1;
            if let Err((i, v)) = run(&trial)
                && v.invariant == failure.1.invariant
            {
                trial.truncate((i + 1).min(trial.len()));
                steps = trial;
                dropped = true;
            } else {
                at = end;
            }
        }
        if size == 1 && !dropped {
            break;
        }
        size = if dropped && size > 1 { size } else { size / 2 };
        if size == 0 {
            break;
        }
    }
    steps
}

fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Runs seeds `first..first + count` on a few threads and reports the
/// failures, each with its shortest step list.
fn search(first: u64, count: u64, threads: u64, shrink_budget: usize) -> Vec<String> {
    let next = AtomicU64::new(0);
    let found = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    if n >= count {
                        break;
                    }
                    let seed = first + n;
                    let steps = generate(seed);
                    let started = Instant::now();
                    if let Err(failure) = run(&steps) {
                        let found_in = started.elapsed().as_secs_f32();
                        let short = if shrink_budget > 0 {
                            shrink(steps.clone(), &failure, shrink_budget)
                        } else {
                            steps[..(failure.0 + 1).min(steps.len())].to_vec()
                        };
                        let mut text = format!(
                            "seed {seed}: {} after {} of {} steps ({found_in:.1} s): {}\nshortest list of {} steps:\n",
                            failure.1.invariant,
                            failure.0.min(steps.len()),
                            steps.len(),
                            failure.1.detail,
                            short.len()
                        );
                        for (i, step) in short.iter().enumerate() {
                            text.push_str(&format!("  {i:2} {step:?}\n"));
                        }
                        found.lock().unwrap().push(text);
                    }
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap();
    found.sort();
    found
}

/// The fixed run of `make test`: some seeds in about twenty seconds.
/// A seed costs about thirty seconds of one core in a debug build, so the
/// default is few; `LAFAMILIA_ADVERSARY_SEEDS` runs as many as there is time
/// for.
#[test]
fn the_adversary_finds_no_hole() {
    let seeds = env_number("LAFAMILIA_ADVERSARY_SEEDS", 16);
    let first = env_number("LAFAMILIA_ADVERSARY_FIRST", 1);
    let threads = env_number("LAFAMILIA_ADVERSARY_THREADS", 3);
    let shrink = env_number("LAFAMILIA_ADVERSARY_SHRINK", 40) as usize;
    let started = Instant::now();
    let found = search(first, seeds, threads, shrink);
    eprintln!(
        "{seeds} seeds from {first}, {} failed, {:.1} s",
        found.len(),
        started.elapsed().as_secs_f32()
    );
    assert!(found.is_empty(), "\n{}", found.join("\n"));
}

/// The harness itself: an honest world with no hostile step has no
/// violation, so a violation above is the code's and not the checker's.
#[test]
fn an_honest_run_violates_nothing() {
    let r = (ROSA as u8, 0);
    let b = (BEN as u8, 0);
    let sync = |phone| Step::Sync { phone, full: true };
    let steps = vec![
        Step::Write {
            phone: r,
            subject: ROSA as u8,
            area: 1,
        },
        Step::Share {
            phone: r,
            subject: ROSA as u8,
            area: 1,
            with: BEN as u8,
        },
        sync(r),
        sync(b),
        Step::Write {
            phone: r,
            subject: ROSA as u8,
            area: 2,
        },
        Step::SetUpChild { phone: r, with: 1 },
        Step::Write {
            phone: b,
            subject: TOM as u8,
            area: 2,
        },
        Step::Verify { a: r, b },
        Step::Unshare {
            phone: r,
            subject: ROSA as u8,
            area: 1,
            with: BEN as u8,
        },
        Step::Write {
            phone: r,
            subject: ROSA as u8,
            area: 1,
        },
        sync(r),
        sync(b),
        Step::Link { person: 0 },
        sync((ROSA as u8, 1)),
    ];
    if let Err((at, v)) = run(&steps) {
        panic!("step {at}: {} {}", v.invariant, v.detail);
    }
}

/// Replays the steps of a failure that was printed: paste them as a list.
#[test]
#[ignore = "a helper: edit the list, then run it with --ignored"]
fn replay() {
    let steps: Vec<Step> = Vec::new();
    if let Err((at, v)) = run(&steps) {
        panic!("step {at}: {} {}", v.invariant, v.detail);
    }
}
