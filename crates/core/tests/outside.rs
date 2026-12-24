//! Calendars of others on a phone: subscribing to an address, fetching it
//! through the platform's transport, and showing its entries among the
//! family's, read only, also offline.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::family::Family;
use common::{Http, Phone};
use lafamilia_core::{
    AgendaKind, Core, CoreError, HttpHeader, HttpRequest, HttpResponse, MemberRole, OutsideDraft,
    OutsideProblem, outside_icons,
};
use lafamilia_model::Day;

const SPACE: &str = "home";
const TODAY: &str = "2026-12-24";
const BERLIN: &str = "Europe/Berlin";
const WASTE_URL: &str = "https://abfall.example/kalender.ics";

const WASTE: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Abfuhr\r\n\
    BEGIN:VEVENT\r\nUID:rest-1\r\nDTSTART;VALUE=DATE:20261229\r\n\
    DTEND;VALUE=DATE:20261230\r\nSUMMARY:Restm\u{fc}ll\r\nLOCATION:Hof\r\nEND:VEVENT\r\n\
    BEGIN:VEVENT\r\nUID:ferien\r\nDTSTART;VALUE=DATE:20261228\r\n\
    DTEND;VALUE=DATE:20261231\r\nSUMMARY:Winterferien\r\nEND:VEVENT\r\n\
    BEGIN:VEVENT\r\nUID:chor\r\nDTSTART;TZID=Europe/Berlin:20261230T190000\r\n\
    DTEND;TZID=Europe/Berlin:20261230T203000\r\nRRULE:FREQ=WEEKLY;COUNT=3\r\n\
    SUMMARY:Training\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

/// The open internet, played by the test: pages by address, and what was
/// asked for.
#[derive(Default)]
struct Web {
    pages: Mutex<HashMap<String, HttpResponse>>,
    sent: Mutex<Vec<HttpRequest>>,
}

impl Web {
    /// Answers every `https` address for `http`; the server of the test is
    /// plain `http` and goes on to the network.
    fn on(http: &Http) -> Arc<Self> {
        let web = Arc::new(Self::default());
        let again = web.clone();
        *http.web.lock().unwrap() = Some(Box::new(move |request| {
            if !request.url.starts_with("https://") {
                return None;
            }
            again.sent.lock().unwrap().push(request.clone());
            Some(
                again
                    .pages
                    .lock()
                    .unwrap()
                    .get(&request.url)
                    .cloned()
                    .unwrap_or_else(|| answer(404, &[], b"")),
            )
        }));
        web
    }

    fn serve(&self, url: &str, response: HttpResponse) {
        self.pages.lock().unwrap().insert(url.to_owned(), response);
    }

    fn calendar(&self, url: &str, text: &str) {
        self.serve(
            url,
            answer(
                200,
                &[
                    ("Content-Type", "text/calendar; charset=utf-8"),
                    ("ETag", "\"v1\""),
                    ("Last-Modified", "Tue, 22 Dec 2026 08:00:00 GMT"),
                ],
                text.as_bytes(),
            ),
        );
    }

    fn asked(&self) -> Vec<String> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .map(|request| request.url.clone())
            .collect()
    }

    fn header_of(&self, n: usize, name: &str) -> Option<String> {
        self.sent.lock().unwrap()[n]
            .headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(name))
            .map(|h| h.value.clone())
    }
}

fn answer(status: u16, headers: &[(&str, &str)], body: &[u8]) -> HttpResponse {
    HttpResponse {
        status,
        headers: headers
            .iter()
            .map(|(name, value)| HttpHeader {
                name: (*name).to_owned(),
                value: (*value).to_owned(),
            })
            .collect(),
        body: body.to_vec(),
    }
}

fn draft(name: &str, url: &str) -> OutsideDraft {
    OutsideDraft {
        id: String::new(),
        name: name.to_owned(),
        url: url.to_owned(),
        icon: "waste".to_owned(),
        who: Vec::new(),
        remind: Vec::new(),
        hidden: false,
    }
}

struct Outside {
    _phone: Phone,
    core: Arc<Core>,
    web: Arc<Web>,
}

impl Outside {
    fn new() -> Self {
        let phone = Phone::new();
        let web = Web::on(&phone.http);
        let core = phone.start();
        Self {
            _phone: phone,
            core,
            web,
        }
    }

    /// A subscription to the waste calendar, fetched.
    async fn subscribed() -> (Self, String) {
        let outside = Self::new();
        outside.web.calendar(WASTE_URL, WASTE);
        let id = outside.save(draft("Abfall", WASTE_URL));
        outside.refresh(true).await;
        (outside, id)
    }

    fn save(&self, draft: OutsideDraft) -> String {
        self.core
            .save_outside_calendar(SPACE.to_owned(), draft)
            .unwrap()
    }

    async fn refresh(&self, force: bool) -> u32 {
        self.core
            .refresh_outside_calendars(SPACE.to_owned(), force)
            .await
            .unwrap()
    }

    fn info(&self, id: &str) -> lafamilia_core::OutsideInfo {
        self.core
            .outside_calendars(SPACE.to_owned())
            .unwrap()
            .into_iter()
            .find(|info| info.id == id)
            .unwrap()
    }

    fn agenda(&self, from: &str, to: &str, zone: &str) -> Vec<lafamilia_core::AgendaDay> {
        agenda(&self.core, SPACE, from, to, zone)
    }

    fn titles(&self, from: &str, to: &str) -> Vec<(String, Vec<String>)> {
        self.agenda(from, to, BERLIN)
            .into_iter()
            .map(|d| (d.day, d.entries.into_iter().map(|e| e.title).collect()))
            .collect()
    }
}

fn agenda(
    core: &Core,
    space: &str,
    from: &str,
    to: &str,
    zone: &str,
) -> Vec<lafamilia_core::AgendaDay> {
    core.agenda(
        space.to_owned(),
        from.to_owned(),
        to.to_owned(),
        TODAY.to_owned(),
        zone.to_owned(),
    )
    .unwrap()
}

fn ms(day: &str, hour: i64, minute: i64) -> i64 {
    let day: Day = day.parse().unwrap();
    day.epoch_days() * 86_400_000 + (hour * 60 + minute) * 60_000
}

fn reason(error: CoreError) -> String {
    match error {
        CoreError::Invalid { reason } => reason,
        other => panic!("not an Invalid: {other:?}"),
    }
}

#[test]
fn a_subscription_is_checked_when_it_is_saved() {
    let outside = Outside::new();
    let id = outside.save(draft("Abfall", "webcal://abfall.example/kalender.ics#top"));
    // The address that is kept is an https address.
    let info = outside.info(&id);
    assert_eq!(info.url, WASTE_URL);
    assert_eq!(
        (info.fetched_ms, info.problem, info.events),
        (None, None, 0)
    );

    let save = |draft: OutsideDraft| outside.core.save_outside_calendar(SPACE.to_owned(), draft);
    assert_eq!(
        save(draft("x", "http://abfall.example/k.ics")).unwrap_err(),
        CoreError::Insecure
    );
    assert_eq!(
        save(draft("x", "ftp://abfall.example/k.ics")).unwrap_err(),
        CoreError::BadAddress
    );
    assert_eq!(
        save(draft("x", "not an address")).unwrap_err(),
        CoreError::BadAddress
    );
    for device in [
        "https://192.168.1.5/k.ics",
        "https://localhost/k.ics",
        "https://nas/k.ics",
        "https://abfall.example:8443/k.ics",
        "https://user:pw@abfall.example/k.ics",
        "webcal://printer.lan/k.ics",
    ] {
        assert!(
            matches!(save(draft("x", device)), Err(CoreError::Invalid { .. })),
            "{device}"
        );
    }
    assert!(save(draft("  ", WASTE_URL)).is_err());
    assert!(
        save(OutsideDraft {
            icon: "ufo".into(),
            ..draft("x", WASTE_URL)
        })
        .is_err()
    );
    assert!(
        save(OutsideDraft {
            remind: vec![0; 3].into_iter().chain(1..=9).collect(),
            ..draft("x", WASTE_URL)
        })
        .is_err()
    );
    assert!(
        save(OutsideDraft {
            who: vec![String::new()],
            ..draft("x", WASTE_URL)
        })
        .is_err()
    );
    assert_eq!(
        outside
            .core
            .outside_calendars(SPACE.to_owned())
            .unwrap()
            .len(),
        1
    );
    assert_eq!(outside_icons()[0], "waste");
    assert_eq!(outside_icons().len(), 6);
}

#[test]
fn a_subscription_comes_back_as_it_was_saved_and_changes_only_what_differs() {
    let outside = Outside::new();
    let mut form = draft("Verein", WASTE_URL);
    form.icon = "sport".to_owned();
    form.who = vec!["rosa".to_owned(), "ben".to_owned(), "rosa".to_owned()];
    form.remind = vec![60, 10, 10];
    let id = outside.save(form.clone());
    let info = outside.info(&id);
    assert_eq!(
        (info.name.as_str(), info.icon.as_str(), info.hidden),
        ("Verein", "sport", false)
    );
    assert_eq!(info.who, ["ben", "rosa"]);
    assert_eq!(info.remind, [10, 60]);

    form.id = id.clone();
    form.hidden = true;
    form.name = "Sportverein".to_owned();
    assert_eq!(outside.save(form), id);
    let info = outside.info(&id);
    assert_eq!((info.name.as_str(), info.hidden), ("Sportverein", true));
    assert_eq!(
        outside
            .core
            .outside_calendars(SPACE.to_owned())
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_fetched_calendar_shows_among_the_entries_read_only() {
    let (outside, id) = Outside::subscribed().await;
    let info = outside.info(&id);
    assert!(info.fetched_ms.is_some());
    assert_eq!((info.problem, info.events, info.simplified), (None, 3, 0));

    assert_eq!(
        outside.titles("2026-12-24", "2027-01-20"),
        [
            ("2026-12-28".to_owned(), vec!["Winterferien".to_owned()]),
            (
                "2026-12-29".to_owned(),
                vec!["Winterferien".to_owned(), "Restm\u{fc}ll".to_owned()]
            ),
            (
                "2026-12-30".to_owned(),
                vec!["Winterferien".to_owned(), "Training".to_owned()]
            ),
            ("2027-01-06".to_owned(), vec!["Training".to_owned()]),
            ("2027-01-13".to_owned(), vec!["Training".to_owned()]),
        ]
    );
    let days = outside.agenda("2026-12-29", "2026-12-30", BERLIN);
    let rest = &days[0].entries[1];
    assert_eq!(rest.kind, AgendaKind::Outside);
    assert_eq!(rest.id, id);
    assert_eq!(rest.place, "Hof");
    assert_eq!(rest.series_day, "rest-1:2026-12-29");
    assert!(rest.all_day && !rest.repeats && !rest.done);
    assert!(rest.who.is_empty());
    let holiday = &days[0].entries[0];
    assert_eq!(
        (holiday.first_day.as_str(), holiday.last_day.as_str()),
        ("2026-12-28", "2026-12-30")
    );
    let training = &days[1].entries[1];
    assert_eq!(training.series_day, "chor:2026-12-30");
    assert!(training.repeats && !training.all_day);
    assert_eq!(
        (training.starts.as_deref(), training.ends.as_deref()),
        (Some("19:00"), Some("20:30"))
    );
    assert_eq!(training.start_ms, ms("2026-12-30", 18, 0));

    // In New York the same moment is early afternoon.
    let new_york = outside.agenda("2026-12-30", "2026-12-30", "America/New_York");
    let training = new_york[0]
        .entries
        .iter()
        .find(|e| e.title == "Training")
        .unwrap();
    assert_eq!(training.starts.as_deref(), Some("13:00"));

    // Hidden ones stay out of the agenda.
    let mut form = draft("Abfall", WASTE_URL);
    form.id = id.clone();
    form.hidden = true;
    outside.save(form);
    assert!(outside.titles("2026-12-24", "2027-01-20").is_empty());
}

#[tokio::test]
async fn nothing_shows_before_a_calendar_is_fetched_and_it_stays_when_offline() {
    let outside = Outside::new();
    outside.web.calendar(WASTE_URL, WASTE);
    outside.save(draft("Abfall", WASTE_URL));
    assert!(outside.titles("2026-12-24", "2027-01-20").is_empty());
    assert_eq!(outside.refresh(false).await, 1);
    assert_eq!(outside.titles("2026-12-24", "2027-01-20").len(), 5);

    // Starting the app again, with no network: what was fetched is there.
    let phone = &outside._phone;
    phone
        .http
        .offline
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let again = phone.start();
    assert_eq!(
        agenda(&again, SPACE, "2026-12-24", "2027-01-20", BERLIN).len(),
        5
    );
}

#[tokio::test]
async fn an_unchanged_file_costs_a_304_and_a_fresh_one_is_not_asked_again() {
    let (outside, id) = Outside::subscribed().await;
    let first = outside.info(&id).fetched_ms.unwrap();
    // Not due yet: no request.
    assert_eq!(outside.refresh(false).await, 0);
    assert_eq!(outside.web.asked().len(), 1);

    outside.web.serve(WASTE_URL, answer(304, &[], b""));
    assert_eq!(outside.refresh(true).await, 0);
    assert_eq!(outside.web.asked().len(), 2);
    assert_eq!(outside.web.header_of(0, "If-None-Match"), None);
    assert_eq!(
        outside.web.header_of(1, "If-None-Match").as_deref(),
        Some("\"v1\"")
    );
    assert_eq!(
        outside.web.header_of(1, "If-Modified-Since").as_deref(),
        Some("Tue, 22 Dec 2026 08:00:00 GMT")
    );
    let info = outside.info(&id);
    assert!(info.fetched_ms.unwrap() >= first);
    assert_eq!(info.problem, None);
    assert_eq!(outside.titles("2026-12-24", "2027-01-20").len(), 5);

    // A changed file replaces the entries.
    outside
        .web
        .calendar(WASTE_URL, &WASTE.replace("Restm\u{fc}ll", "Biotonne"));
    assert_eq!(outside.refresh(true).await, 1);
    assert!(
        outside.titles("2026-12-29", "2026-12-29")[0]
            .1
            .contains(&"Biotonne".to_owned())
    );
}

#[tokio::test]
async fn redirects_are_followed_a_few_times_and_stay_on_https() {
    let outside = Outside::new();
    outside.web.serve(
        WASTE_URL,
        answer(301, &[("Location", "https://abfall.example/neu.ics")], b""),
    );
    outside.web.serve(
        "https://abfall.example/neu.ics",
        answer(302, &[("Location", "/final.ics")], b""),
    );
    outside
        .web
        .calendar("https://abfall.example/final.ics", WASTE);
    let id = outside.save(draft("Abfall", WASTE_URL));
    assert_eq!(outside.refresh(true).await, 1);
    assert_eq!(
        outside.web.asked(),
        [
            WASTE_URL,
            "https://abfall.example/neu.ics",
            "https://abfall.example/final.ics"
        ]
    );
    assert_eq!(outside.info(&id).problem, None);

    // To plain http, to a device, or on and on: refused, and the device is
    // not even asked.
    for (target, problem) in [
        ("http://abfall.example/k.ics", OutsideProblem::Insecure),
        ("https://192.168.0.1/admin", OutsideProblem::Refused),
    ] {
        let outside = Outside::new();
        outside
            .web
            .serve(WASTE_URL, answer(307, &[("location", target)], b""));
        let id = outside.save(draft("Abfall", WASTE_URL));
        assert_eq!(outside.refresh(true).await, 0);
        assert_eq!(outside.info(&id).problem, Some(problem), "{target}");
        assert_eq!(outside.web.asked(), [WASTE_URL], "{target}");
    }
    let outside = Outside::new();
    for n in 0..7 {
        outside.web.serve(
            &format!("https://abfall.example/{n}"),
            answer(
                302,
                &[("location", &format!("https://abfall.example/{}", n + 1))],
                b"",
            ),
        );
    }
    let id = outside.save(draft("Abfall", "https://abfall.example/0"));
    outside.refresh(true).await;
    assert_eq!(outside.info(&id).problem, Some(OutsideProblem::Redirects));
    assert_eq!(outside.web.asked().len(), 6);
}

#[tokio::test]
async fn a_failed_fetch_keeps_the_old_entries_and_says_what_went_wrong() {
    let (outside, id) = Outside::subscribed().await;
    let before = outside.titles("2026-12-24", "2027-01-20");
    let fetched = outside.info(&id).fetched_ms;

    outside.web.serve(WASTE_URL, answer(500, &[], b"oops"));
    assert_eq!(outside.refresh(true).await, 0);
    let info = outside.info(&id);
    assert_eq!(info.problem, Some(OutsideProblem::Answered { status: 500 }));
    assert_eq!(info.fetched_ms, fetched);
    assert_eq!(outside.titles("2026-12-24", "2027-01-20"), before);

    outside.web.serve(
        WASTE_URL,
        answer(200, &[], b"<html>Seite nicht gefunden</html>"),
    );
    outside.refresh(true).await;
    assert_eq!(
        outside.info(&id).problem,
        Some(OutsideProblem::NotACalendar)
    );
    assert_eq!(outside.titles("2026-12-24", "2027-01-20"), before);

    outside
        ._phone
        .http
        .offline
        .store(true, std::sync::atomic::Ordering::Relaxed);
    outside.refresh(true).await;
    assert_eq!(outside.info(&id).problem, Some(OutsideProblem::Unreachable));
    assert_eq!(outside.titles("2026-12-24", "2027-01-20"), before);

    outside
        ._phone
        .http
        .offline
        .store(false, std::sync::atomic::Ordering::Relaxed);
    let huge = vec![b'x'; 4 * 1024 * 1024 + 1];
    outside.web.serve(WASTE_URL, answer(200, &[], &huge));
    outside.refresh(true).await;
    assert_eq!(outside.info(&id).problem, Some(OutsideProblem::TooLarge));

    // A try that works clears the problem.
    outside.web.calendar(WASTE_URL, WASTE);
    outside.refresh(true).await;
    assert_eq!(outside.info(&id).problem, None);

    // Not asked again at once after a failure, unless forced.
    outside.web.serve(WASTE_URL, answer(503, &[], b""));
    outside.refresh(true).await;
    let asked = outside.web.asked().len();
    outside.refresh(false).await;
    assert_eq!(outside.web.asked().len(), asked);
}

#[tokio::test]
async fn a_calendar_that_failed_before_its_first_fetch_waits_a_while_unless_forced() {
    let outside = Outside::new();
    let id = outside.save(draft("Abfall", WASTE_URL));
    assert_eq!(outside.refresh(false).await, 0);
    let info = outside.info(&id);
    assert_eq!(info.problem, Some(OutsideProblem::Answered { status: 404 }));
    assert_eq!(info.fetched_ms, None);
    assert!(outside.titles("2026-12-24", "2027-01-20").is_empty());
    // The quarter of an hour has not passed; a forced refresh does not wait.
    outside.web.calendar(WASTE_URL, WASTE);
    assert_eq!(outside.refresh(false).await, 0);
    assert_eq!(outside.refresh(true).await, 1);
    assert_eq!(outside.info(&id).problem, None);
}

#[tokio::test]
async fn reminders_of_a_subscription_come_for_the_people_it_concerns() {
    let outside = Outside::new();
    outside.web.calendar(WASTE_URL, WASTE);
    let mut form = draft("Abfall", WASTE_URL);
    form.who = vec!["rosa".to_owned()];
    form.remind = vec![0, 1440, 60];
    let id = outside.save(form);
    outside.refresh(true).await;

    let reminders = |person: &str, from: i64, to: i64| {
        outside
            .core
            .reminders(
                SPACE.to_owned(),
                person.to_owned(),
                from,
                to,
                BERLIN.to_owned(),
            )
            .unwrap()
    };
    let (from, to) = (ms("2026-12-24", 0, 0), ms("2027-01-01", 0, 0));
    let found = reminders("rosa", from, to);
    let at = |key: &str| {
        found
            .iter()
            .find(|r| r.key == key)
            .unwrap_or_else(|| panic!("{key} in {found:#?}"))
    };
    // All-day: counted from 09:00 on the first day, 08:00 in UTC.
    let rest = at(&format!("outside:{id}:rest-1:2026-12-29:0"));
    assert_eq!(rest.at_ms, ms("2026-12-29", 8, 0));
    assert_eq!(
        (rest.kind, rest.id.as_str(), rest.title.as_str()),
        (AgendaKind::Outside, id.as_str(), "Restm\u{fc}ll")
    );
    assert!(rest.all_day);
    assert_eq!(
        at(&format!("outside:{id}:rest-1:2026-12-29:1440")).at_ms,
        ms("2026-12-28", 8, 0)
    );
    // Timed: before the start.
    let training = at(&format!("outside:{id}:chor:2026-12-30:60"));
    assert_eq!(training.at_ms, ms("2026-12-30", 17, 0));
    assert_eq!(training.start_ms, ms("2026-12-30", 18, 0));
    assert!(!training.all_day);
    // The same key again, so that a phone does not double a notification.
    let again = reminders("rosa", from, to);
    assert_eq!(found, again);
    // Somebody it does not concern gets none, nor does a hidden one.
    assert!(reminders("ben", from, to).is_empty());
    let mut form = draft("Abfall", WASTE_URL);
    form.id = id;
    form.who = vec!["rosa".to_owned()];
    form.remind = vec![0];
    form.hidden = true;
    outside.save(form);
    assert!(reminders("rosa", from, to).is_empty());
}

#[tokio::test]
async fn a_new_address_or_a_delete_takes_what_was_fetched_with_it() {
    let (outside, id) = Outside::subscribed().await;
    assert_eq!(outside.titles("2026-12-24", "2027-01-20").len(), 5);

    // The same address: the text stays.
    let mut form = draft("Abfall neu", WASTE_URL);
    form.id = id.clone();
    outside.save(form.clone());
    assert_eq!(outside.titles("2026-12-24", "2027-01-20").len(), 5);

    // Another address: nothing until it is fetched.
    form.url = "https://schule.example/ferien.ics".to_owned();
    outside.save(form);
    assert!(outside.titles("2026-12-24", "2027-01-20").is_empty());
    let info = outside.info(&id);
    assert_eq!(
        (info.fetched_ms, info.problem, info.events),
        (None, None, 0)
    );
    outside.web.calendar(
        "https://schule.example/ferien.ics",
        &WASTE.replace("Winterferien", "Ferien"),
    );
    outside.refresh(true).await;
    assert_eq!(outside.titles("2026-12-24", "2027-01-20").len(), 5);

    outside
        .core
        .delete_outside_calendar(SPACE.to_owned(), id.clone())
        .unwrap();
    assert!(
        outside
            .core
            .outside_calendars(SPACE.to_owned())
            .unwrap()
            .is_empty()
    );
    assert!(outside.titles("2026-12-24", "2027-01-20").is_empty());
    // A new subscription to the same address has nothing of the old one.
    let again = outside.save(draft("Abfall", "https://schule.example/ferien.ics"));
    assert_ne!(again, id);
    assert!(outside.titles("2026-12-24", "2027-01-20").is_empty());
    assert_eq!(outside.info(&again).fetched_ms, None);
    assert!(
        outside
            .core
            .delete_outside_calendar(SPACE.to_owned(), id)
            .is_err()
    );
}

#[tokio::test]
async fn a_calendar_can_be_looked_at_before_it_is_subscribed_to() {
    let outside = Outside::new();
    // A weekly entry has no end, so there is always a next five.
    let file = "BEGIN:VCALENDAR\r\nX-WR-CALNAME:Chor\r\nBEGIN:VEVENT\r\nUID:a\r\n\
        DTSTART;TZID=Europe/Berlin:20200107T190000\r\nDTEND;TZID=Europe/Berlin:20200107T203000\r\n\
        RRULE:FREQ=WEEKLY\r\nSUMMARY:Probe\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:b\r\nDTSTART;VALUE=DATE:20200101\r\nSUMMARY:Alt\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:c\r\nDTSTART;VALUE=DATE:20200105\r\n\
        RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1\r\nSUMMARY:Letzter\r\nEND:VEVENT\r\n\
        END:VCALENDAR\r\n";
    outside
        .web
        .calendar("https://verein.example/chor.ics", file);
    let preview = outside
        .core
        .preview_outside_calendar("webcal://verein.example/chor.ics".to_owned())
        .await
        .unwrap();
    assert_eq!(preview.name, "Chor");
    assert_eq!((preview.count, preview.simplified), (3, 1));
    assert_eq!(preview.next.len(), 5);
    assert!(
        preview
            .next
            .iter()
            .all(|e| e.title == "Probe" && e.repeats && !e.all_day)
    );
    assert!(
        preview
            .next
            .windows(2)
            .all(|w| w[0].start_ms < w[1].start_ms)
    );
    // Nothing was saved.
    assert!(
        outside
            .core
            .outside_calendars(SPACE.to_owned())
            .unwrap()
            .is_empty()
    );

    assert_eq!(
        outside
            .core
            .preview_outside_calendar("http://verein.example/chor.ics".to_owned())
            .await
            .unwrap_err(),
        CoreError::Insecure
    );
    assert!(matches!(
        outside
            .core
            .preview_outside_calendar("https://192.168.1.2/chor.ics".to_owned())
            .await,
        Err(CoreError::Invalid { .. })
    ));
    outside.web.serve(
        "https://verein.example/seite",
        answer(200, &[], b"<html></html>"),
    );
    assert!(
        reason(
            outside
                .core
                .preview_outside_calendar("https://verein.example/seite".to_owned())
                .await
                .unwrap_err()
        )
        .contains("not a calendar")
    );
    assert!(
        reason(
            outside
                .core
                .preview_outside_calendar("https://verein.example/fehlt".to_owned())
                .await
                .unwrap_err()
        )
        .contains("404")
    );
}

#[tokio::test]
async fn two_phones_of_a_household_each_fetch_for_themselves() {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    let (rosa_web, ben_web) = (Web::on(&rosa.phone.http), Web::on(&ben.phone.http));
    rosa_web.calendar(WASTE_URL, WASTE);
    ben_web.calendar(WASTE_URL, &WASTE.replace("Restm\u{fc}ll", "Gelber Sack"));
    let space = rosa.core.households().unwrap().remove(0).shared_space;
    let id = rosa
        .core
        .save_outside_calendar(space.clone(), draft("Abfall", WASTE_URL))
        .unwrap();
    rosa.sync().await;
    ben.sync().await;

    // Ben knows the subscription, not yet what is behind it.
    let seen = ben.core.outside_calendars(space.clone()).unwrap();
    assert_eq!(
        (seen.len(), seen[0].id.as_str(), seen[0].fetched_ms),
        (1, id.as_str(), None)
    );
    let titles = |core: &Core| -> Vec<String> {
        agenda(core, &space, "2026-12-29", "2026-12-29", BERLIN)
            .into_iter()
            .flat_map(|d| d.entries.into_iter().map(|e| e.title))
            .collect()
    };
    assert!(titles(&ben.core).is_empty());

    assert_eq!(
        rosa.core
            .refresh_outside_calendars(space.clone(), false)
            .await
            .unwrap(),
        1
    );
    assert!(
        titles(&ben.core).is_empty(),
        "nothing travels through the server"
    );
    assert_eq!(rosa_web.asked().len(), 1);
    assert!(ben_web.asked().is_empty());
    assert_eq!(
        ben.core
            .refresh_outside_calendars(space.clone(), false)
            .await
            .unwrap(),
        1
    );
    assert_eq!(ben_web.asked().len(), 1);
    assert!(titles(&rosa.core).contains(&"Restm\u{fc}ll".to_owned()));
    assert!(titles(&ben.core).contains(&"Gelber Sack".to_owned()));

    // Ben deletes it; Rosa's phone drops her copy at its next refresh.
    ben.core.delete_outside_calendar(space.clone(), id).unwrap();
    ben.sync().await;
    rosa.sync().await;
    assert!(titles(&rosa.core).is_empty());
    assert_eq!(
        rosa.core
            .refresh_outside_calendars(space.clone(), true)
            .await
            .unwrap(),
        0
    );
    assert!(rosa.core.outside_calendars(space).unwrap().is_empty());
}
