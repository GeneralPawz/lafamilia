//! One-line entries, read from German and English at the same time.
//!
//! The "add" sheet of the app takes a line such as `Zahnarzt morgen um halb
//! vier` and wants the text, the day, the time and the repeat out of it. The
//! reader is pure and deterministic: "today" is a parameter. Both languages
//! are understood whatever the app's language is, and a word that means
//! something in either is read.
//!
//! The rule is to prefer not reading over reading wrongly. A bare number is
//! never a time or a date (`Fahrrad 28 Zoll`, `Zimmer 12`), a word is read
//! only as a whole (`Montage` is no Monday, `Mai-Bowle` no May), and people
//! are assigned only by an explicit `@name`. Where a kind is found twice,
//! the last one wins and the others stay in the text.
//!
//! A hand-written tokenizer does the work instead of a regular-expression
//! engine: it keeps the phones' binary small. Every part that was read is
//! reported as a [`Found`] span in UTF-16 code units of the input, which is
//! what Android and iOS text views count in, so the app can highlight it.

use crate::day::days_in_month;
use crate::{Day, MAX_EVERY, Repeat, Time};

/// A member of the household that `@name` may point at.
#[derive(Debug, Clone, Copy)]
pub struct Person<'a> {
    pub id: &'a str,
    pub name: &'a str,
}

/// What was read from a line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Quick {
    /// The line without what was read, tidied. Never empty: if everything
    /// was read, it is the input itself and nothing else is set.
    pub text: String,
    pub day: Option<Day>,
    pub time: Option<Time>,
    pub end_time: Option<Time>,
    /// A stated duration (`2 Stunden`), in minutes. A range such as
    /// `19-21 Uhr` is `time` and `end_time` instead.
    pub minutes: Option<u32>,
    pub repeat: Repeat,
    /// Ids of the people named with `@`, in order, once each.
    pub people: Vec<String>,
    pub found: Vec<Found>,
}

/// A part of the input that was read: `start..end` in UTF-16 code units.
/// The spans are in order and do not overlap. A stated duration is read
/// and left out of `text`, but has no span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub what: What,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Day,
    Time,
    Repeat,
    Person,
}

/// Reads `input`. `today` is the day "today" means. `_now` is the clock of
/// the phone; nothing reads it yet, it is in the signature so that callers
/// need not change when "in 2 hours" is understood.
pub fn read(input: &str, today: Day, _now: Time, people: &[Person]) -> Quick {
    let reader = Reader {
        t: lex(input),
        today,
        people,
    };
    reader.assemble(input)
}

// ---------------------------------------------------------------------------
// Tokens

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Word,
    Num,
    Punct,
}

#[derive(Debug)]
struct Tok {
    kind: Kind,
    /// Lowercased.
    text: String,
    /// First character, for punctuation.
    c: char,
    /// Byte range in the input.
    b0: usize,
    b1: usize,
    /// UTF-16 range in the input.
    u0: usize,
    u1: usize,
    /// No space between this token and the one before.
    glued: bool,
}

/// Splits into words (letters), numbers (ASCII digits) and single other
/// characters; white space is dropped.
fn lex(input: &str) -> Vec<Tok> {
    let mut toks = Vec::new();
    let mut u = 0;
    let mut prev_end = None;
    let mut chars = input.char_indices().peekable();
    while let Some((b, c)) = chars.next() {
        let u0 = u;
        u += c.len_utf16();
        if c.is_whitespace() {
            continue;
        }
        let kind = if c.is_ascii_digit() {
            Kind::Num
        } else if c.is_alphabetic() {
            Kind::Word
        } else {
            Kind::Punct
        };
        let mut end = b + c.len_utf8();
        if kind != Kind::Punct {
            while let Some(&(b2, c2)) = chars.peek() {
                let same = if kind == Kind::Num {
                    c2.is_ascii_digit()
                } else {
                    c2.is_alphabetic()
                };
                if !same {
                    break;
                }
                end = b2 + c2.len_utf8();
                u += c2.len_utf16();
                chars.next();
            }
        }
        toks.push(Tok {
            kind,
            text: input[b..end].to_lowercase(),
            c,
            b0: b,
            b1: end,
            u0,
            u1: u,
            glued: prev_end == Some(b),
        });
        prev_end = Some(end);
    }
    toks
}

// ---------------------------------------------------------------------------
// Words

const WEEKDAYS: [(&[&str], u8); 7] = [
    (&["montag", "monday"], 1),
    (&["dienstag", "tuesday"], 2),
    (&["mittwoch", "wednesday"], 3),
    (&["donnerstag", "thursday"], 4),
    (&["freitag", "friday"], 5),
    (&["samstag", "sonnabend", "saturday"], 6),
    (&["sonntag", "sunday"], 7),
];

/// The ISO weekday a word names, and whether it is the adverb form
/// (`montags`, `mondays`).
fn weekday(w: &str) -> Option<(u8, bool)> {
    for (names, n) in WEEKDAYS {
        for name in names {
            if w == *name {
                return Some((n, false));
            }
            if w.strip_suffix('s') == Some(name) {
                return Some((n, true));
            }
        }
    }
    None
}

fn month(w: &str) -> Option<u8> {
    Some(match w {
        "januar" | "jänner" | "january" | "jan" => 1,
        "februar" | "february" | "feb" => 2,
        "märz" | "maerz" | "march" | "mar" => 3,
        "april" | "apr" => 4,
        "mai" | "may" => 5,
        "juni" | "june" | "jun" => 6,
        "juli" | "july" | "jul" => 7,
        "august" | "aug" => 8,
        "september" | "sept" | "sep" => 9,
        "oktober" | "october" | "okt" | "oct" => 10,
        "november" | "nov" => 11,
        "dezember" | "december" | "dez" | "dec" => 12,
        _ => return None,
    })
}

/// Small numbers written out, 1 to 12.
fn numword(w: &str) -> Option<u32> {
    Some(match w {
        "ein" | "eins" | "eine" | "einen" | "einem" | "einer" | "one" => 1,
        "zwei" | "two" => 2,
        "drei" | "three" => 3,
        "vier" | "four" => 4,
        "fünf" | "fuenf" | "five" => 5,
        "sechs" | "six" => 6,
        "sieben" | "seven" => 7,
        "acht" | "eight" => 8,
        "neun" | "nine" => 9,
        "zehn" | "ten" => 10,
        "elf" | "eleven" => 11,
        "zwölf" | "zwoelf" | "twelve" => 12,
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Day,
    Week,
    Month,
    Year,
}

fn unit(w: &str) -> Option<Unit> {
    Some(match w {
        "tag" | "tage" | "tagen" | "day" | "days" => Unit::Day,
        "woche" | "wochen" | "week" | "weeks" => Unit::Week,
        "monat" | "monate" | "monaten" | "month" | "months" => Unit::Month,
        "jahr" | "jahre" | "jahren" | "year" | "years" => Unit::Year,
        _ => return None,
    })
}

/// Minutes in one of this word, for durations.
fn duration_unit(w: &str) -> Option<f64> {
    Some(match w {
        "min" | "mins" | "minute" | "minuten" | "minutes" => 1.0,
        "h" | "std" | "stunde" | "stunden" | "hour" | "hours" | "hr" | "hrs" => 60.0,
        _ => return None,
    })
}

/// A word that, after a bare number, says the number is not a time.
fn counts_something(w: &str) -> bool {
    unit(w).is_some()
        || duration_unit(w).is_some()
        || matches!(
            w,
            "personen"
                | "people"
                | "persons"
                | "leute"
                | "mal"
                | "times"
                | "x"
                | "euro"
                | "eur"
                | "cent"
                | "stück"
                | "stk"
                | "kg"
                | "g"
                | "l"
                | "ml"
                | "zoll"
                | "grad"
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Am,
    Pm,
}

/// A part of the day, and the time it stands for when alone.
fn daypart(w: &str) -> Option<(Side, Time)> {
    let (side, h) = match w {
        "abend" | "abends" | "evening" | "tonight" => (Side::Pm, 19),
        "nachmittag" | "nachmittags" | "afternoon" => (Side::Pm, 15),
        "mittag" | "mittags" | "noon" | "midday" => (Side::Pm, 12),
        "morgens" | "früh" | "frueh" | "morning" => (Side::Am, 8),
        "vormittag" | "vormittags" => (Side::Am, 10),
        _ => return None,
    };
    Some((side, Time::new(h, 0).ok()?))
}

// ---------------------------------------------------------------------------
// Matches

enum Hit {
    /// The day, and the weekday it was named by.
    Day(Day, Option<u8>),
    Time(Time, Option<Time>),
    Minutes(u32),
    /// The rule, and the first day it falls on if it names one.
    Repeat(Repeat, Option<Day>),
    Person(String),
}

struct Match {
    from: usize,
    to: usize,
    hit: Hit,
}

type Rule = (usize, Repeat, Option<Day>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Bare,
    Colon,
    Uhr,
    Am,
    Pm,
}

struct Clock {
    h: u32,
    m: u32,
    mark: Mark,
    /// Written with a leading zero: a 24-hour time.
    zero: bool,
    to: usize,
}

struct Reader<'a> {
    t: Vec<Tok>,
    today: Day,
    people: &'a [Person<'a>],
}

impl Reader<'_> {
    /// The word at `i`, or `""`.
    fn word(&self, i: usize) -> &str {
        match self.t.get(i) {
            Some(k) if k.kind == Kind::Word => &k.text,
            _ => "",
        }
    }

    fn num(&self, i: usize) -> Option<u32> {
        match self.t.get(i) {
            Some(k) if k.kind == Kind::Num => k.text.parse().ok(),
            _ => None,
        }
    }

    fn num_len(&self, i: usize) -> usize {
        match self.t.get(i) {
            Some(k) if k.kind == Kind::Num => k.text.len(),
            _ => 0,
        }
    }

    fn is(&self, i: usize, c: char) -> bool {
        matches!(self.t.get(i), Some(k) if k.kind == Kind::Punct && k.c == c)
    }

    fn glued(&self, i: usize) -> bool {
        self.t.get(i).is_some_and(|k| k.glued)
    }

    /// A number as digits or as a word.
    fn count(&self, i: usize) -> Option<u32> {
        self.num(i).or_else(|| numword(self.word(i)))
    }

    /// An hour on a clock face, 1 to 12.
    fn hour_word(&self, i: usize) -> Option<u32> {
        self.count(i).filter(|h| (1..=12).contains(h))
    }

    // -- scanning ----------------------------------------------------------

    fn scan(&self) -> Vec<Match> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.t.len() {
            let candidates = [
                self.repeat(i),
                self.day(i),
                self.time(i),
                self.minutes(i),
                self.person(i),
            ];
            if let Some(m) = candidates
                .into_iter()
                .flatten()
                .find(|m| self.bounded(m.from, m.to))
            {
                i = m.to;
                out.push(m);
            } else {
                i += 1;
            }
        }
        out
    }

    /// A match must not be a piece of a longer thing: `Mai-Bowle`, `a@b`,
    /// `5Euro`.
    fn bounded(&self, from: usize, to: usize) -> bool {
        let before = from > 0
            && self.t[from].glued
            && !matches!(
                self.t[from - 1].c,
                '(' | '[' | '{' | '"' | '\'' | '„' | '“' | ',' | ';' | '!' | '?'
            );
        let after = to < self.t.len()
            && self.t[to].glued
            && !matches!(
                self.t[to].c,
                ')' | ']' | '}' | '"' | '\'' | '“' | ',' | ';' | '.' | '!' | '?' | ':'
            );
        !before && !after
    }

    fn assemble(&self, input: &str) -> Quick {
        let found = self.scan();
        let last = |f: &dyn Fn(&Hit) -> bool| found.iter().rposition(|m| f(&m.hit));
        let day = last(&|h| matches!(h, Hit::Day(..)));
        let rule = last(&|h| matches!(h, Hit::Repeat(..)));
        let time = last(&|h| matches!(h, Hit::Time(..)));
        let span = last(&|h| matches!(h, Hit::Minutes(_)));

        // A part of the day next to a day reads as a time: `heute Abend`.
        let covered = |k: usize| found.iter().any(|m| (m.from..m.to).contains(&k));
        let next_to = |k: usize| {
            [day, rule]
                .into_iter()
                .flatten()
                .any(|d| found[d].to == k || k + 1 == found[d].from)
        };
        let mut part = None;
        for k in 0..self.t.len() {
            let Some((_, at)) = daypart(self.word(k)) else {
                continue;
            };
            let always = self.word(k) == "tonight";
            if !covered(k) && (always || next_to(k)) && self.bounded(k, k + 1) {
                part = Some((k, at));
            }
        }
        let part = part.filter(|(k, _)| time.is_none_or(|t| found[t].from < *k));
        // a part of the day after the time replaces it
        let time = if part.is_some() { None } else { time };

        let mut keep: Vec<usize> = found
            .iter()
            .enumerate()
            .filter(|(k, m)| {
                matches!(m.hit, Hit::Person(_)) || [day, rule, time, span].contains(&Some(*k))
            })
            .map(|(k, _)| k)
            .collect();
        keep.sort_by_key(|k| found[*k].from);

        let mut quick = Quick::default();
        let mut cuts: Vec<(usize, usize)> = Vec::new();
        let mut spans: Vec<(usize, usize, What)> = Vec::new();
        let mut weekday_of_day = None;
        let mut implied = None;
        for k in keep {
            let m = &found[k];
            let what = match &m.hit {
                Hit::Day(d, wd) => {
                    quick.day = Some(*d);
                    weekday_of_day = *wd;
                    Some(What::Day)
                }
                Hit::Time(s, e) => {
                    quick.time = Some(*s);
                    quick.end_time = *e;
                    Some(What::Time)
                }
                Hit::Minutes(n) => {
                    quick.minutes = Some(*n);
                    None
                }
                Hit::Repeat(r, d) => {
                    quick.repeat = r.clone();
                    implied = *d;
                    Some(What::Repeat)
                }
                Hit::Person(id) => {
                    if !quick.people.contains(id) {
                        quick.people.push(id.clone());
                    }
                    Some(What::Person)
                }
            };
            cuts.push((self.t[m.from].b0, self.t[m.to - 1].b1));
            if let Some(what) = what {
                spans.push((self.t[m.from].u0, self.t[m.to - 1].u1, what));
            }
        }
        if let Some((k, at)) = part {
            quick.time = Some(at);
            quick.end_time = None;
            cuts.push((self.t[k].b0, self.t[k].b1));
            spans.push((self.t[k].u0, self.t[k].u1, What::Time));
        }
        if quick.day.is_none() {
            quick.day = implied;
        }
        if let (Repeat::Weeks { on, .. }, Some(wd)) = (&mut quick.repeat, weekday_of_day)
            && on.is_empty()
        {
            on.push(wd);
        }
        cuts.sort_unstable();
        spans.sort_unstable_by_key(|s| s.0);
        quick.found = spans
            .into_iter()
            .map(|(start, end, what)| Found { start, end, what })
            .collect();

        let mut text = String::new();
        let mut at = 0;
        for (a, b) in &cuts {
            text.push_str(&input[at..*a]);
            text.push(' ');
            at = *b;
        }
        text.push_str(&input[at..]);
        let text = if cuts.is_empty() {
            input.to_owned()
        } else {
            tidy(&text)
        };
        if text.is_empty() {
            return Quick {
                text: input.to_owned(),
                ..Quick::default()
            };
        }
        quick.text = text;
        quick
    }

    // -- days --------------------------------------------------------------

    fn next_weekday(&self, wd: u8, strict: bool) -> Option<Day> {
        let mut delta = i64::from((wd + 7 - self.today.weekday()) % 7);
        if strict && delta == 0 {
            delta = 7;
        }
        self.today.plus_days(delta)
    }

    /// The first `d`-th of a month that is not before today.
    fn next_monthly(&self, d: u32) -> Option<Day> {
        let d = u8::try_from(d).ok()?;
        for k in 0..14 {
            let idx = i32::from(self.today.month()) - 1 + k;
            let year = self.today.year() + idx.div_euclid(12);
            let m = u8::try_from(idx.rem_euclid(12) + 1).ok()?;
            if let Ok(c) = Day::new(year, m, d)
                && c >= self.today
            {
                return Some(c);
            }
        }
        None
    }

    /// `m`/`d` in `year`, or, with no year, the next one that is not past.
    fn date_of(&self, m: u32, d: u32, year: Option<i32>) -> Option<Day> {
        let (m, d) = (u8::try_from(m).ok()?, u8::try_from(d).ok()?);
        if let Some(y) = year {
            return Day::new(y, m, d).ok();
        }
        (self.today.year()..=self.today.year() + 8)
            .filter_map(|y| Day::new(y, m, d).ok())
            .find(|c| *c >= self.today)
    }

    fn add_months(&self, n: u32) -> Option<Day> {
        let idx =
            i64::from(self.today.year()) * 12 + i64::from(self.today.month()) - 1 + i64::from(n);
        let year = i32::try_from(idx.div_euclid(12)).ok()?;
        let m = u8::try_from(idx.rem_euclid(12) + 1).ok()?;
        Day::new(year, m, self.today.day().min(days_in_month(year, m))).ok()
    }

    fn day(&self, i: usize) -> Option<Match> {
        let mut j = i;
        let prep = matches!(self.word(j), "am" | "on");
        if prep {
            j += 1;
        }
        let (to, day, wd) = self.day_at(j, prep)?;
        Some(Match {
            from: i,
            to,
            hit: Hit::Day(day, wd),
        })
    }

    fn day_at(&self, j: usize, prep: bool) -> Option<(usize, Day, Option<u8>)> {
        if let Some((to, d)) = self.date(j) {
            return Some((to, d, None));
        }
        let relative = |n: i64, to: usize| Some((to, self.today.plus_days(n)?, None));
        match self.word(j) {
            "heute" | "today" => return relative(0, j + 1),
            "morgen" if !prep => return relative(1, j + 1),
            "tomorrow" => return relative(1, j + 1),
            "übermorgen" | "uebermorgen" => return relative(2, j + 1),
            "day" if self.word(j + 1) == "after" && self.word(j + 2) == "tomorrow" => {
                return relative(2, j + 3);
            }
            "in" if !prep => return self.in_a_while(j),
            _ => {}
        }
        let (strict, k) = match self.word(j) {
            "nächsten" | "nächste" | "nächstes" | "naechsten" | "naechste" | "next" => {
                (true, j + 1)
            }
            "diesen" | "dieses" | "diese" | "kommenden" | "kommende" | "this" => (false, j + 1),
            _ => (false, j),
        };
        match self.word(k) {
            "wochenende" | "weekend" => Some((k + 1, self.next_weekday(6, strict)?, None)),
            w => match weekday(w) {
                Some((wd, false)) => Some((k + 1, self.next_weekday(wd, strict)?, Some(wd))),
                _ => None,
            },
        }
    }

    /// `in 3 Tagen`, `in zwei Wochen`, `in a month`.
    fn in_a_while(&self, j: usize) -> Option<(usize, Day, Option<u8>)> {
        let n = match self.word(j + 1) {
            "a" | "an" => 1,
            _ => self.count(j + 1)?,
        };
        let u = unit(self.word(j + 2))?;
        let day = match u {
            Unit::Day if n <= MAX_EVERY => self.today.plus_days(i64::from(n))?,
            Unit::Week if n <= MAX_EVERY => self.today.plus_days(i64::from(n) * 7)?,
            Unit::Month if n <= 120 => self.add_months(n)?,
            _ => return None,
        };
        Some((j + 3, day, None))
    }

    /// A date written out: `12.1.`, `24.12.2027`, `2027-01-05`,
    /// `24. Dezember`, `Dec 24`.
    fn date(&self, j: usize) -> Option<(usize, Day)> {
        if let Some(m) = month(self.word(j)) {
            // Dec 24, December 24th, Dec 24 2027
            let d = self.num(j + 1).filter(|_| self.num_len(j + 1) <= 2)?;
            let mut k = j + 2;
            if matches!(self.word(k), "st" | "nd" | "rd" | "th") && self.glued(k) {
                k += 1;
            }
            if self.is(k, ',') && self.glued(k) && self.num_len(k + 1) == 4 {
                k += 1;
            }
            let (year, to) = self.year(k);
            return Some((to, self.date_of(u32::from(m), d, year)?));
        }
        let a = self.num(j)?;
        let len = self.num_len(j);
        if len == 4
            && self.is(j + 1, '-')
            && self.is(j + 3, '-')
            && (1..=4).all(|o| self.glued(j + o))
            && self.num_len(j + 2) == 2
            && self.num_len(j + 4) == 2
        {
            let day = Day::new(
                i32::try_from(a).ok()?,
                u8::try_from(self.num(j + 2)?).ok()?,
                u8::try_from(self.num(j + 4)?).ok()?,
            )
            .ok()?;
            return Some((j + 5, day));
        }
        if len > 2 {
            return None;
        }
        // 12.1. and 24.12.2027
        if self.is(j + 1, '.') && self.glued(j + 1) && (1..=2).contains(&self.num_len(j + 2)) {
            if !(self.glued(j + 2) && self.is(j + 3, '.') && self.glued(j + 3)) {
                return None;
            }
            let m = self.num(j + 2)?;
            if self.num_len(j + 4) == 4 && self.glued(j + 4) {
                let year = i32::try_from(self.num(j + 4)?).ok()?;
                return Some((j + 5, self.date_of(m, a, Some(year))?));
            }
            if self.glued(j + 4) && self.num_len(j + 4) > 0 {
                return None;
            }
            return Some((j + 4, self.date_of(m, a, None)?));
        }
        // 24. Dezember, 24 Dec, 24th of December, 24. Dezember 2027
        let mut k = j + 1;
        if (self.is(k, '.') || matches!(self.word(k), "st" | "nd" | "rd" | "th")) && self.glued(k) {
            k += 1;
        }
        if self.word(k) == "of" {
            k += 1;
        }
        let m = month(self.word(k))?;
        let (year, to) = self.year(k + 1);
        Some((to, self.date_of(u32::from(m), a, year)?))
    }

    /// An optional year after a date; where the date ends.
    fn year(&self, k: usize) -> (Option<i32>, usize) {
        match self.num(k) {
            Some(y) if self.num_len(k) == 4 && (1900..=2999).contains(&y) => {
                (i32::try_from(y).ok(), k + 1)
            }
            _ => (None, k),
        }
    }

    // -- repeats -----------------------------------------------------------

    fn repeat(&self, i: usize) -> Option<Match> {
        let (to, rule, day) = self
            .after_done(i)
            .or_else(|| self.monthly_on(i))
            .or_else(|| self.repeat_at(i))?;
        Some(Match {
            from: i,
            to,
            hit: Hit::Repeat(rule, day),
        })
    }

    fn every(unit: Unit, n: u32) -> Option<Repeat> {
        if !(1..=MAX_EVERY).contains(&n) {
            return None;
        }
        Some(match unit {
            Unit::Day => Repeat::Days { every: n },
            Unit::Week => Repeat::Weeks {
                every: n,
                on: Vec::new(),
            },
            Unit::Month => Repeat::Months { every: n },
            Unit::Year => Repeat::Years { every: n },
        })
    }

    /// `3 Tage nach Erledigung`, `3 days after done`.
    fn after_done(&self, i: usize) -> Option<Rule> {
        let n = self.count(i)?;
        let days = match unit(self.word(i + 1))? {
            Unit::Day => n,
            Unit::Week => n.checked_mul(7)?,
            _ => return None,
        };
        let mut j = i + 2;
        if !matches!(self.word(j), "nach" | "after") {
            return None;
        }
        j += 1;
        if matches!(self.word(j), "der" | "dem" | "the") {
            j += 1;
        }
        if !matches!(
            self.word(j),
            "erledigung" | "abschluss" | "done" | "completion" | "completed" | "finished"
        ) {
            return None;
        }
        if !(1..=MAX_EVERY).contains(&days) {
            return None;
        }
        Some((j + 1, Repeat::AfterDone { days }, None))
    }

    /// `jeden 1. im Monat`, `am 1. jeden Monats`, `every 1st of the month`.
    fn monthly_on(&self, i: usize) -> Option<Rule> {
        let mut j = i;
        let on = matches!(self.word(j), "am" | "on");
        if on {
            j += 1;
        }
        let every = matches!(self.word(j), "jeden" | "every" | "each");
        if every {
            j += 1;
        }
        if !(on || every) {
            return None;
        }
        let d = self.num(j).filter(|d| (1..=31).contains(d))?;
        j += 1;
        let marked =
            self.glued(j) && (self.is(j, '.') || matches!(self.word(j), "st" | "nd" | "rd" | "th"));
        if !marked {
            return None;
        }
        j += 1;
        if !matches!(
            self.word(j),
            "im" | "des" | "jeden" | "jedes" | "of" | "in" | "every"
        ) {
            return None;
        }
        j += 1;
        if matches!(self.word(j), "the" | "dem") {
            j += 1;
        }
        if !matches!(self.word(j), "monat" | "monats" | "month") {
            return None;
        }
        Some((j + 1, Repeat::Months { every: 1 }, self.next_monthly(d)))
    }

    /// Weekly, on these days; the first of them from today on.
    fn weekly(&self, to: usize, on: Vec<u8>) -> Option<Rule> {
        let day = on
            .iter()
            .filter_map(|wd| self.next_weekday(*wd, false))
            .min();
        Some((to, Repeat::Weeks { every: 1, on }, day))
    }

    /// `montags und donnerstags`, `jeden Dienstag, Mittwoch`.
    fn weekdays(&self, i: usize) -> Option<(usize, Vec<u8>)> {
        let (first, _) = weekday(self.word(i))?;
        let mut on = vec![first];
        let mut k = i + 1;
        loop {
            let mut m = k;
            if self.is(m, ',') {
                m += 1;
            }
            if matches!(self.word(m), "und" | "and") {
                m += 1;
            } else if m == k {
                break;
            }
            if matches!(self.word(m), "jeden" | "every" | "each" | "jede" | "jedes") {
                m += 1;
            }
            let Some((wd, _)) = weekday(self.word(m)) else {
                break;
            };
            on.push(wd);
            k = m + 1;
        }
        on.sort_unstable();
        on.dedup();
        Some((k, on))
    }

    fn repeat_at(&self, i: usize) -> Option<Rule> {
        let w = self.word(i);
        let one = |u: Unit| Some((i + 1, Self::every(u, 1)?, None));
        match w {
            "täglich" | "taeglich" | "daily" => return one(Unit::Day),
            "wöchentlich" | "woechentlich" | "weekly" => return one(Unit::Week),
            "monatlich" | "monthly" => return one(Unit::Month),
            "jährlich" | "jaehrlich" | "yearly" | "annually" => return one(Unit::Year),
            "werktags" | "werktäglich" | "weekdays" => {
                return self.weekly(i + 1, vec![1, 2, 3, 4, 5]);
            }
            "alle" => {
                let n = self.count(i + 1)?;
                let u = unit(self.word(i + 2))?;
                return Some((i + 3, Self::every(u, n)?, None));
            }
            "jeden" | "jede" | "jedes" | "every" | "each" => {}
            _ => {
                return match weekday(w) {
                    Some((_, true)) => {
                        let (to, on) = self.weekdays(i)?;
                        self.weekly(to, on)
                    }
                    _ => None,
                };
            }
        }
        let k = i + 1;
        let w = self.word(k);
        if weekday(w).is_some() {
            let (to, on) = self.weekdays(k)?;
            return self.weekly(to, on);
        }
        match w {
            "werktag" | "weekday" | "werktags" | "weekdays" => {
                return self.weekly(k + 1, vec![1, 2, 3, 4, 5]);
            }
            "wochenende" | "weekend" => return self.weekly(k + 1, vec![6, 7]),
            "other" | "zweite" | "zweiten" | "zweiter" | "zweites" => {
                let u = unit(self.word(k + 1))?;
                return Some((k + 2, Self::every(u, 2)?, None));
            }
            _ => {}
        }
        if let Some(u) = unit(w) {
            return Some((k + 1, Self::every(u, 1)?, None));
        }
        let n = self.num(k)?;
        let u = unit(self.word(k + 1))?;
        Some((k + 2, Self::every(u, n)?, None))
    }

    // -- times -------------------------------------------------------------

    fn time(&self, i: usize) -> Option<Match> {
        let mut j = i;
        let mut side = None;
        if let Some((s, _)) = daypart(self.word(j)) {
            side = Some(s);
            j += 1;
        }
        let prep = match self.word(j) {
            p @ ("um" | "at" | "von" | "from" | "ab") => {
                j += 1;
                p
            }
            _ => "",
        };
        let first = self.clock(j)?;
        let mut to = first.to;
        let mut second = None;
        let hyphen = |k: usize| matches!(self.t.get(k), Some(t) if t.kind == Kind::Punct && matches!(t.c, '-' | '–' | '—'));
        let joint = (hyphen(to) || matches!(self.word(to), "bis" | "to" | "until" | "till"))
            .then_some(to + 1);
        if let Some(k) = joint
            && let Some(c) = self.clock(k)
        {
            let both_bare = first.mark == Mark::Bare && c.mark == Mark::Bare;
            let proven = matches!(prep, "von" | "from")
                || (hyphen(to) && self.glued(to) && self.glued(to + 1));
            if !both_bare || proven {
                to = c.to;
                second = Some((c, both_bare));
            }
        }
        if second.is_none() && first.mark == Mark::Bare && !matches!(prep, "um" | "at" | "ab") {
            return None;
        }
        if side.is_none()
            && let Some((s, _)) = daypart(self.word(to))
        {
            side = Some(s);
            to += 1;
        }
        let (start, end) = match second {
            None => (self.resolve(&first, first.mark, side)?, None),
            Some((c, both_bare)) => {
                let inherited = if first.mark == Mark::Bare && matches!(c.mark, Mark::Am | Mark::Pm)
                {
                    c.mark
                } else {
                    first.mark
                };
                let s = self.resolve(&first, inherited, side)?;
                let mut e = self.resolve(&c, c.mark, side)?;
                if e <= s {
                    if both_bare || matches!(c.mark, Mark::Am | Mark::Pm) {
                        return None;
                    }
                    e = Time::new(e.hour() + 12, e.minute()).ok()?;
                    if e <= s {
                        return None;
                    }
                }
                (s, Some(e))
            }
        };
        Some(Match {
            from: i,
            to,
            hit: Hit::Time(start, end),
        })
    }

    /// The time a clock reading means. Without am or pm, 1 to 6 o'clock are
    /// the afternoon and 7 to 11 the morning, unless a part of the day or a
    /// leading zero says otherwise.
    fn resolve(&self, c: &Clock, mark: Mark, side: Option<Side>) -> Option<Time> {
        let mut h = c.h;
        match mark {
            Mark::Pm | Mark::Am if !(1..=12).contains(&h) => return None,
            Mark::Pm if h < 12 => h += 12,
            Mark::Am if h == 12 => h = 0,
            Mark::Pm | Mark::Am => {}
            _ => match side {
                Some(Side::Pm) if (1..12).contains(&h) => h += 12,
                Some(_) => {}
                None if (1..=6).contains(&h) && !c.zero => h += 12,
                None => {}
            },
        }
        Time::new(u8::try_from(h).ok()?, u8::try_from(c.m).ok()?).ok()
    }

    /// One clock reading: `15:30`, `15 Uhr 30`, `3pm`, `8`, `halb vier`,
    /// `Viertel nach 5`.
    fn clock(&self, j: usize) -> Option<Clock> {
        if let Some(c) = self.spoken_clock(j) {
            return Some(c);
        }
        let h = self.num(j)?;
        if self.num_len(j) > 2 || h > 23 {
            return None;
        }
        let zero = self.num_len(j) == 2 && self.t[j].text.starts_with('0');
        let mut to = j + 1;
        let mut m = 0;
        let mut mark = Mark::Bare;
        let minute = |k: usize| {
            (self.num_len(k) == 2 && self.glued(k))
                .then(|| self.num(k))
                .flatten()
                .filter(|m| *m < 60)
        };
        if self.is(to, ':') && self.glued(to) {
            m = minute(to + 1)?;
            to += 2;
            mark = Mark::Colon;
            if self.is(to, ':') && self.glued(to) && minute(to + 1).is_some() {
                to += 2;
            }
        } else if self.is(to, '.') && self.glued(to) && self.word(to + 2) == "uhr" {
            m = minute(to + 1)?;
            to += 2;
            mark = Mark::Colon;
        }
        match self.word(to) {
            "uhr" => {
                to += 1;
                if mark == Mark::Bare {
                    mark = Mark::Uhr;
                    if self.num_len(to) == 2
                        && let Some(n) = self.num(to).filter(|n| *n < 60)
                    {
                        m = n;
                        to += 1;
                    }
                }
            }
            "pm" => {
                to += 1;
                mark = Mark::Pm;
            }
            "am" if self.glued(to) => {
                to += 1;
                mark = Mark::Am;
            }
            _ => {}
        }
        if mark == Mark::Bare {
            // 8.5, 8,5 and 8 Personen are no times
            if h == 0
                || counts_something(self.word(to))
                || (matches!(self.t.get(to), Some(t) if t.glued && matches!(t.c, '.' | ',' | ':'))
                    && self.num_len(to + 1) > 0
                    && self.glued(to + 1))
            {
                return None;
            }
        }
        Some(Clock {
            h,
            m,
            mark,
            zero,
            to,
        })
    }

    fn spoken_clock(&self, j: usize) -> Option<Clock> {
        // The hour before this one: halb vier is 3:30.
        let before = |h: u32| if h == 1 { 12 } else { h - 1 };
        let (h, m, to) = match self.word(j) {
            "halb" => (before(self.hour_word(j + 1)?), 30, j + 2),
            "dreiviertel" => (before(self.hour_word(j + 1)?), 45, j + 2),
            "viertel" | "quarter" => match self.word(j + 1) {
                "nach" | "past" => (self.hour_word(j + 2)?, 15, j + 3),
                "vor" | "to" => (before(self.hour_word(j + 2)?), 45, j + 3),
                _ => return None,
            },
            "half" if self.word(j + 1) == "past" => (self.hour_word(j + 2)?, 30, j + 3),
            _ => return None,
        };
        Some(Clock {
            h,
            m,
            mark: Mark::Colon,
            zero: false,
            to,
        })
    }

    // -- durations ---------------------------------------------------------

    fn minutes(&self, i: usize) -> Option<Match> {
        let mut j = i;
        if matches!(self.word(j), "für" | "for") {
            j += 1;
        }
        // "in 2 Stunden" is a point in time, "alle 2 Stunden" a repeat
        if i > 0
            && matches!(
                self.word(i - 1),
                "in" | "alle"
                    | "every"
                    | "each"
                    | "jede"
                    | "jeden"
                    | "jedes"
                    | "nach"
                    | "after"
                    | "vor"
                    | "um"
                    | "at"
                    | "ab"
                    | "von"
                    | "from"
                    | "bis"
                    | "until"
                    | "to"
                    | "till"
            )
        {
            return None;
        }
        let (amount, k) = self.amount_of_time(j)?;
        let factor = duration_unit(self.word(k))?;
        let mut to = k + 1;
        if self.is(to, '.') && self.glued(to) {
            to += 1;
        }
        let minutes = (amount * factor).round();
        if !(1.0..=1440.0).contains(&minutes) {
            return None;
        }
        let minutes = minutes as u32;
        Some(Match {
            from: i,
            to,
            hit: Hit::Minutes(minutes),
        })
    }

    /// The number before a unit of time, as hours or minutes count it:
    /// `2`, `1,5`, `zwei`, `eine halbe`, `half an`, `anderthalb`.
    fn amount_of_time(&self, j: usize) -> Option<(f64, usize)> {
        match self.word(j) {
            "anderthalb" | "eineinhalb" => return Some((1.5, j + 1)),
            "half" if self.word(j + 1) == "an" => return Some((0.5, j + 2)),
            "halbe" | "halben" => return Some((0.5, j + 1)),
            "ein" | "eine" | "einer" if matches!(self.word(j + 1), "halbe" | "halben") => {
                return Some((0.5, j + 2));
            }
            _ => {}
        }
        let whole = self.count(j)?;
        if self.num_len(j) > 0
            && (self.is(j + 1, ',') || self.is(j + 1, '.'))
            && self.glued(j + 1)
            && (1..=2).contains(&self.num_len(j + 2))
            && self.glued(j + 2)
        {
            let frac = self.num(j + 2)?;
            let scale = 10f64.powi(i32::try_from(self.num_len(j + 2)).ok()?);
            return Some((f64::from(whole) + f64::from(frac) / scale, j + 3));
        }
        Some((f64::from(whole), j + 1))
    }

    // -- people ------------------------------------------------------------

    /// `@Grace`, `@Grace Hopper`: by full name or by first name, case
    /// ignored. A name that fits two people equally well is not read.
    fn person(&self, i: usize) -> Option<Match> {
        if !self.is(i, '@') || !self.glued(i + 1) {
            return None;
        }
        let mut best: Option<(usize, &str)> = None;
        let mut tied = false;
        for p in self.people {
            let first = p.name.split_whitespace().next().unwrap_or("");
            for name in [p.name, first] {
                let words = lex(name);
                let len = words.len();
                let fits = len > 0
                    && words[0].kind != Kind::Punct
                    && i + 1 + len <= self.t.len()
                    && words
                        .iter()
                        .zip(&self.t[i + 1..])
                        .all(|(a, b)| a.kind == b.kind && a.text == b.text);
                if !fits {
                    continue;
                }
                match best {
                    Some((l, id)) if l > len || (l == len && id == p.id) => {}
                    Some((l, _)) if l == len => tied = true,
                    _ => {
                        best = Some((len, p.id));
                        tied = false;
                    }
                }
            }
        }
        let (len, id) = best.filter(|_| !tied)?;
        Some(Match {
            from: i,
            to: i + 1 + len,
            hit: Hit::Person(id.to_owned()),
        })
    }
}

// ---------------------------------------------------------------------------
// Tidying

/// Words that, at the end of what is left, belonged to what was cut.
const DANGLING: [&str; 23] = [
    "am", "um", "an", "at", "on", "in", "jeden", "jede", "jedes", "alle", "every", "each", "von",
    "from", "bis", "to", "until", "ab", "für", "for", "of", "und", "and",
];

/// Single spaces, no comma left alone, no dangling connective at the ends.
fn tidy(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else if matches!(c, ',' | ';') {
            // a comma stands right after its word, and never twice
            while out.ends_with(' ') {
                out.pop();
            }
            if !out.is_empty() && !out.ends_with([',', ';']) {
                out.push(c);
            }
        } else {
            out.push(c);
        }
    }
    let edge = |c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-' | '–' | '—');
    let mut s = out.as_str();
    loop {
        s = s.trim_matches(edge);
        if let Some((head, last)) = s.rsplit_once(' ')
            && DANGLING.contains(&last.to_lowercase().as_str())
        {
            s = head;
        } else if let Some((first, tail)) = s.split_once(' ')
            && matches!(first.to_lowercase().as_str(), "und" | "and")
        {
            s = tail;
        } else {
            return s.to_owned();
        }
    }
}

// ---------------------------------------------------------------------------
// Amounts

/// A shopping line split into what, how many and in what unit.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Amount {
    /// The thing, without the amount. The input itself if no amount was read.
    pub text: String,
    pub quantity: Option<f64>,
    /// `l`, `ml`, `cl`, `dl`, `g`, `kg` as symbols, any other unit as typed
    /// (`Bund`, `Packungen`); empty for a plain count.
    pub unit: String,
}

/// Words that are a unit after a number. The measures give their symbol.
fn amount_unit(w: &str) -> Option<Option<&'static str>> {
    Some(match w {
        "l" | "liter" | "litre" | "litres" | "liters" => Some("l"),
        "ml" | "milliliter" => Some("ml"),
        "cl" => Some("cl"),
        "dl" => Some("dl"),
        "g" | "gramm" | "gram" | "grams" => Some("g"),
        "kg" | "kilo" | "kilos" | "kilogramm" | "kilogram" => Some("kg"),
        "stk" | "stück" | "stueck" | "pcs" | "pc" | "packung" | "packungen" | "pack" | "packs"
        | "packet" | "packets" | "päckchen" | "paket" | "pakete" | "dose" | "dosen" | "can"
        | "cans" | "flasche" | "flaschen" | "bottle" | "bottles" | "bund" | "bunch" | "bunches"
        | "glas" | "gläser" | "becher" | "tüte" | "tüten" | "bag" | "bags" | "kiste" | "kisten"
        | "box" | "boxes" | "kasten" | "karton" | "schachtel" | "schachteln" | "tafel"
        | "tafeln" | "rolle" | "rollen" | "scheibe" | "scheiben" | "prise" | "el" | "tl"
        | "tbsp" | "tsp" => None,
        _ => return None,
    })
}

/// Reads `2 l Milch`, `500g Mehl`, `Milch 2x`, `3 Packungen Nudeln`,
/// `ein Bund Petersilie`; a line with no amount is returned whole.
pub fn read_amount(input: &str) -> Amount {
    let toks = lex(input);
    let whole = || Amount {
        text: input.to_owned(),
        ..Amount::default()
    };
    let at = |i: usize| toks.get(i);
    let word = |i: usize| match at(i) {
        Some(t) if t.kind == Kind::Word => t.text.as_str(),
        _ => "",
    };
    // A number from `i`: digits with a decimal comma or point, or a word.
    let number = |i: usize| -> Option<(f64, usize)> {
        let t = at(i)?;
        if t.kind == Kind::Num {
            let mut text = t.text.clone();
            let mut to = i + 1;
            if let (Some(p), Some(f)) = (at(i + 1), at(i + 2))
                && p.glued
                && matches!(p.c, ',' | '.')
                && p.kind == Kind::Punct
                && f.kind == Kind::Num
                && f.glued
            {
                text = format!("{}.{}", t.text, f.text);
                to = i + 3;
            }
            let q: f64 = text.parse().ok()?;
            return (q > 0.0 && q <= 1_000_000.0).then_some((q, to));
        }
        let n = numword(word(i))?;
        Some((f64::from(n), i + 1))
    };
    let unit_at = |i: usize| -> Option<(String, usize, bool)> {
        let t = at(i).filter(|t| t.kind == Kind::Word)?;
        let kind = amount_unit(&t.text)?;
        let mut to = i + 1;
        if matches!(at(to), Some(d) if d.glued && d.c == '.' && d.kind == Kind::Punct) {
            to += 1;
        }
        let text = kind.map_or_else(|| input[t.b0..t.b1].to_owned(), str::to_owned);
        Some((text, to, kind.is_some()))
    };

    // leading: 2 l Milch, 500g Mehl, 2x Milch, 2 x Milch, ein Bund Petersilie
    if let Some((q, mut j)) = number(0) {
        let article = at(0).is_some_and(|t| t.kind == Kind::Word) && numword(word(0)) == Some(1);
        let mut unit = String::new();
        let mut measure = false;
        if word(j) == "x" {
            j += 1;
        } else if let Some((u, to, m)) = unit_at(j) {
            (unit, j, measure) = (u, to, m);
        } else if article {
            return whole();
        }
        let rest = at(j).map_or("", |t| input[t.b0..].trim());
        if !rest.is_empty() {
            return Amount {
                text: rest.to_owned(),
                quantity: Some(q),
                unit,
            };
        }
        if !unit.is_empty() && !measure {
            // `3 Packungen`: the pack is the thing
            return Amount {
                text: input[toks[j - 1].b0..toks[j - 1].b1].to_owned(),
                quantity: Some(q),
                unit: String::new(),
            };
        }
        return whole();
    }

    // trailing: Milch 2x, Milch 2 l, Milch 500g, Milch 2
    let n = toks.len();
    for start in n.saturating_sub(4)..n {
        let Some((q, mut j)) =
            number(start).filter(|_| at(start).is_some_and(|t| t.kind == Kind::Num))
        else {
            continue;
        };
        let mut unit = String::new();
        if word(j) == "x" {
            j += 1;
        } else if let Some((u, to, _)) = unit_at(j) {
            unit = u;
            j = to;
        }
        if j != n || start == 0 {
            continue;
        }
        let text = input[..toks[start].b0].trim();
        if text.is_empty() {
            return whole();
        }
        return Amount {
            text: text.to_owned(),
            quantity: Some(q),
            unit,
        };
    }
    whole()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// A Monday.
    fn today() -> Day {
        "2027-01-04".parse().unwrap()
    }

    fn now() -> Time {
        "09:00".parse().unwrap()
    }

    const GRACE: Person = Person {
        id: "grace",
        name: "Grace Hopper",
    };
    const ADA: Person = Person {
        id: "ada",
        name: "Ada",
    };

    fn quick(input: &str) -> Quick {
        read(input, today(), now(), &[GRACE, ADA])
    }

    fn weekly(on: &[u8]) -> Repeat {
        Repeat::Weeks {
            every: 1,
            on: on.to_vec(),
        }
    }

    type Row = (
        &'static str,
        &'static str,
        Option<&'static str>,
        Option<&'static str>,
        Option<&'static str>,
        Option<u32>,
        Repeat,
    );

    #[rustfmt::skip]
    fn table() -> Vec<Row> {
        use Repeat::{AfterDone, Days, Months, Never, Weeks, Years};
        vec![
            // times
            ("Zahnarzt morgen 15:30", "Zahnarzt", Some("2027-01-05"), Some("15:30"), None, None, Never),
            ("dentist tomorrow at 3pm", "dentist", Some("2027-01-05"), Some("15:00"), None, None, Never),
            ("Zahnarzt morgen um halb vier", "Zahnarzt", Some("2027-01-05"), Some("15:30"), None, None, Never),
            ("Zahnarzt um 8", "Zahnarzt", None, Some("08:00"), None, None, Never),
            ("Zahnarzt abends um 8", "Zahnarzt", None, Some("20:00"), None, None, Never),
            ("Essen um 3 Uhr", "Essen", None, Some("15:00"), None, None, Never),
            ("Essen 03:00", "Essen", None, Some("03:00"), None, None, Never),
            ("Anruf Viertel nach 5", "Anruf", None, Some("17:15"), None, None, Never),
            ("Anruf viertel vor 9", "Anruf", None, Some("08:45"), None, None, Never),
            ("call quarter to 9", "call", None, Some("08:45"), None, None, Never),
            ("Anruf halb eins", "Anruf", None, Some("12:30"), None, None, Never),
            ("Anruf 7 Uhr 30", "Anruf", None, Some("07:30"), None, None, Never),
            ("Anruf 7.30 Uhr", "Anruf", None, Some("07:30"), None, None, Never),
            ("call 12am", "call", None, Some("00:00"), None, None, Never),
            ("call 11:45 pm", "call", None, Some("23:45"), None, None, Never),
            ("Meeting 10-11", "Meeting", None, Some("10:00"), Some("11:00"), None, Never),
            ("Meeting 9-5 Uhr", "Meeting", None, Some("09:00"), Some("17:00"), None, Never),
            ("Meeting 3-5pm", "Meeting", None, Some("15:00"), Some("17:00"), None, Never),
            ("Meeting von 14 bis 16 Uhr", "Meeting", None, Some("14:00"), Some("16:00"), None, Never),
            ("Meeting 2 Stunden", "Meeting", None, None, None, Some(120), Never),
            ("Meeting 90 min", "Meeting", None, None, None, Some(90), Never),
            ("Meeting 1,5 Stunden", "Meeting", None, None, None, Some(90), Never),
            ("Meeting eine halbe Stunde", "Meeting", None, None, None, Some(30), Never),
            ("Meeting 2h", "Meeting", None, None, None, Some(120), Never),
            // days
            ("Elternabend 12.1. 19-21 Uhr", "Elternabend", Some("2027-01-12"), Some("19:00"), Some("21:00"), None, Never),
            ("Termin 24.12.2027", "Termin", Some("2027-12-24"), None, None, None, Never),
            ("Termin 24. Dezember", "Termin", Some("2027-12-24"), None, None, None, Never),
            ("Termin Dec 24", "Termin", Some("2027-12-24"), None, None, None, Never),
            ("Termin December 24th 2028", "Termin", Some("2028-12-24"), None, None, None, Never),
            ("Termin 2027-01-05", "Termin", Some("2027-01-05"), None, None, None, Never),
            ("Termin 3.1.", "Termin", Some("2028-01-03"), None, None, None, Never),
            ("Termin 29.2.", "Termin", Some("2028-02-29"), None, None, None, Never),
            ("Termin 4. Januar", "Termin", Some("2027-01-04"), None, None, None, Never),
            ("Termin nächsten Freitag", "Termin", Some("2027-01-08"), None, None, None, Never),
            ("Termin am Freitag", "Termin", Some("2027-01-08"), None, None, None, Never),
            ("Termin next friday", "Termin", Some("2027-01-08"), None, None, None, Never),
            ("Termin Montag", "Termin", Some("2027-01-04"), None, None, None, Never),
            ("Termin nächsten Montag", "Termin", Some("2027-01-11"), None, None, None, Never),
            ("Termin übermorgen", "Termin", Some("2027-01-06"), None, None, None, Never),
            ("Termin heute", "Termin", Some("2027-01-04"), None, None, None, Never),
            ("Termin heute Abend", "Termin", Some("2027-01-04"), Some("19:00"), None, None, Never),
            ("Termin in 3 Tagen", "Termin", Some("2027-01-07"), None, None, None, Never),
            ("Termin in zwei Wochen", "Termin", Some("2027-01-18"), None, None, None, Never),
            ("Termin in 2 months", "Termin", Some("2027-03-04"), None, None, None, Never),
            ("Termin am Wochenende", "Termin", Some("2027-01-09"), None, None, None, Never),
            ("Termin day after tomorrow", "Termin", Some("2027-01-06"), None, None, None, Never),
            ("Termin Freitag Abend", "Termin", Some("2027-01-08"), Some("19:00"), None, None, Never),
            ("Termin morgen Abend um 7", "Termin", Some("2027-01-05"), Some("19:00"), None, None, Never),
            // last day wins, the other stays
            ("Montag oder Freitag", "Montag oder", Some("2027-01-08"), None, None, None, Never),
            // repeats
            ("Müll rausbringen jeden Dienstag", "Müll rausbringen", Some("2027-01-05"), None, None, None, weekly(&[2])),
            ("Müll jeden Montag", "Müll", Some("2027-01-04"), None, None, None, weekly(&[1])),
            ("Bad putzen alle 2 Wochen am Samstag", "Bad putzen", Some("2027-01-09"), None, None, None, Weeks { every: 2, on: vec![6], }),
            ("Blumen gießen alle 3 Tage", "Blumen gießen", None, None, None, None, Days { every: 3 }),
            ("Miete jeden 1. im Monat", "Miete", Some("2027-02-01"), None, None, None, Months { every: 1 }),
            ("Miete am 1. jeden Monats", "Miete", Some("2027-02-01"), None, None, None, Months { every: 1 }),
            ("rent every 1st of the month", "rent", Some("2027-02-01"), None, None, None, Months { every: 1 }),
            ("Beitrag jeden 4. im Monat", "Beitrag", Some("2027-01-04"), None, None, None, Months { every: 1 }),
            ("Sport every weekday", "Sport", Some("2027-01-04"), None, None, None, weekly(&[1, 2, 3, 4, 5])),
            ("Sport werktags", "Sport", Some("2027-01-04"), None, None, None, weekly(&[1, 2, 3, 4, 5])),
            ("Sport montags und donnerstags", "Sport", Some("2027-01-04"), None, None, None, weekly(&[1, 4])),
            ("Sport jeden Mittwoch und Freitag", "Sport", Some("2027-01-06"), None, None, None, weekly(&[3, 5])),
            ("sport every tuesday and thursday", "sport", Some("2027-01-05"), None, None, None, weekly(&[2, 4])),
            ("Steuer jährlich", "Steuer", None, None, None, None, Years { every: 1 }),
            ("tax yearly", "tax", None, None, None, None, Years { every: 1 }),
            ("Pillen täglich", "Pillen", None, None, None, None, Days { every: 1 }),
            ("Pillen jeden Tag", "Pillen", None, None, None, None, Days { every: 1 }),
            ("Pillen wöchentlich", "Pillen", None, None, None, None, weekly(&[])),
            ("Putzen every other week", "Putzen", None, None, None, None, Weeks { every: 2, on: vec![], }),
            ("Putzen alle zwei Wochen", "Putzen", None, None, None, None, Weeks { every: 2, on: vec![], }),
            ("Putzen every month", "Putzen", None, None, None, None, Months { every: 1 }),
            ("Rasen mähen 3 Tage nach Erledigung", "Rasen mähen", None, None, None, None, AfterDone { days: 3 }),
            ("mow 3 days after done", "mow", None, None, None, None, AfterDone { days: 3 }),
            ("Filter 2 Wochen nach Erledigung", "Filter", None, None, None, None, AfterDone { days: 14 }),
            // everything read: the input stays, nothing is set
            ("morgen", "morgen", None, None, None, None, Never),
            ("heute 15:30", "heute 15:30", None, None, None, None, Never),
            // near misses: not read
            ("Fahrrad 28 Zoll", "Fahrrad 28 Zoll", None, None, None, None, Never),
            ("Apollo 13 schauen", "Apollo 13 schauen", None, None, None, None, Never),
            ("5 Euro einsammeln", "5 Euro einsammeln", None, None, None, None, Never),
            ("Mai-Bowle", "Mai-Bowle", None, None, None, None, Never),
            ("Mai-Bowle am 5. Mai-Bowle", "Mai-Bowle am 5. Mai-Bowle", None, None, None, None, Never),
            ("Zimmer 12 putzen", "Zimmer 12 putzen", None, None, None, None, Never),
            ("Marsriegel", "Marsriegel", None, None, None, None, Never),
            ("Montage der Lampe", "Montage der Lampe", None, None, None, None, Never),
            ("2 Pizzen", "2 Pizzen", None, None, None, None, Never),
            ("Sonntagskleid", "Sonntagskleid", None, None, None, None, Never),
            ("Ende 2020 Steuer", "Ende 2020 Steuer", None, None, None, None, Never),
            ("Version 2.3 testen", "Version 2.3 testen", None, None, None, None, Never),
            ("Waage 1.5 kg", "Waage 1.5 kg", None, None, None, None, Never),
            ("Tisch um 8 Personen", "Tisch um 8 Personen", None, None, None, None, Never),
            ("Seite 5-10 lesen", "Seite 5-10 lesen", None, None, None, None, Never),
            ("Termin 31.2.", "Termin 31.2.", None, None, None, None, Never),
            ("Termin 32. Mai", "Termin 32. Mai", None, None, None, None, Never),
            ("Termin 25:99", "Termin 25:99", None, None, None, None, Never),
            ("Zahnarzt in 2 Stunden", "Zahnarzt in 2 Stunden", None, None, None, None, Never),
            ("Tabletten alle 2 Stunden", "Tabletten alle 2 Stunden", None, None, None, None, Never),
            ("Montags-Meeting", "Montags-Meeting", None, None, None, None, Never),
            ("Samstagabend", "Samstagabend", None, None, None, None, Never),
            ("Abend", "Abend", None, None, None, None, Never),
            ("alle meine Entchen", "alle meine Entchen", None, None, None, None, Never),
            ("jeden Sonntagsbraten", "jeden Sonntagsbraten", None, None, None, None, Never),
            ("Geschenk für Grace", "Geschenk für Grace", None, None, None, None, Never),
            ("gift for Grace", "gift for Grace", None, None, None, None, Never),
            ("mail@grace", "mail@grace", None, None, None, None, Never),
            ("3 days after", "3 days after", None, None, None, None, Never),
        ]
    }

    #[test]
    fn table_of_lines() {
        let mut wrong = Vec::new();
        for (input, text, day, time, end, minutes, repeat) in table() {
            let q = quick(input);
            let parse_day = |s: &str| s.parse::<Day>().unwrap();
            let parse_time = |s: &str| s.parse::<Time>().unwrap();
            let want = Quick {
                text: text.to_owned(),
                day: day.map(parse_day),
                time: time.map(parse_time),
                end_time: end.map(parse_time),
                minutes,
                repeat,
                people: Vec::new(),
                found: q.found.clone(),
            };
            if q != want {
                wrong.push(format!("{input:?}\n   got  {q:?}\n   want {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn people_only_by_at() {
        let q = quick("@Grace Fahrrad reparieren morgen");
        assert_eq!(q.people, ["grace"]);
        assert_eq!(q.text, "Fahrrad reparieren");
        assert_eq!(q.day, Some("2027-01-05".parse().unwrap()));

        let q = quick("Fahrrad @grace hopper reparieren");
        assert_eq!(q.people, ["grace"]);
        assert_eq!(q.text, "Fahrrad reparieren");

        // by first name, case ignored; twice is once
        let q = quick("@ADA und @ada Brot kaufen");
        assert_eq!(q.people, ["ada"]);
        assert_eq!(q.text, "Brot kaufen");

        let q = quick("@Grace @Ada Geschenk");
        assert_eq!(q.people, ["grace", "ada"]);

        // unknown, partial, glued to a word: not read
        for line in [
            "@Gra Fahrrad",
            "@Gracey Fahrrad",
            "@ Grace Fahrrad",
            "x@Grace Fahrrad",
            "Grace Fahrrad",
            "für Grace Fahrrad",
        ] {
            assert!(quick(line).people.is_empty(), "{line}");
        }
    }

    #[test]
    fn same_first_name_is_ambiguous() {
        let people = [
            Person {
                id: "a",
                name: "Anna Arnold",
            },
            Person {
                id: "b",
                name: "Anna Berg",
            },
        ];
        let q = read("@Anna Brot", today(), now(), &people);
        assert!(q.people.is_empty());
        let q = read("@Anna Berg Brot", today(), now(), &people);
        assert_eq!(q.people, ["b"]);
        assert_eq!(q.text, "Brot");
    }

    #[test]
    fn only_a_person_keeps_the_input() {
        let q = quick("@Ada");
        assert_eq!(
            q,
            Quick {
                text: "@Ada".into(),
                ..Quick::default()
            }
        );
    }

    #[test]
    fn spans_are_utf16() {
        // the emoji is two UTF-16 units and four bytes
        let q = quick("🎉 Fest morgen um 18 Uhr");
        assert_eq!(q.text, "🎉 Fest");
        assert_eq!(
            q.found,
            [
                Found {
                    start: 8,
                    end: 14,
                    what: What::Day
                },
                Found {
                    start: 15,
                    end: 24,
                    what: What::Time
                },
            ]
        );
        let units: Vec<u16> = "🎉 Fest morgen um 18 Uhr".encode_utf16().collect();
        assert_eq!(String::from_utf16(&units[8..14]).unwrap(), "morgen");
        assert_eq!(String::from_utf16(&units[15..24]).unwrap(), "um 18 Uhr");
    }

    #[test]
    fn tidying() {
        assert_eq!(quick("Zahnarzt, morgen, Bad").text, "Zahnarzt, Bad");
        assert_eq!(quick("Zahnarzt - morgen").text, "Zahnarzt");
        assert_eq!(quick("Zahnarzt und morgen").text, "Zahnarzt");
        assert_eq!(quick("Zahnarzt   morgen   Arzt").text, "Zahnarzt Arzt");
        assert_eq!(quick("Brief an morgen").text, "Brief");
        assert_eq!(quick("To buy milk tomorrow").text, "To buy milk");
    }

    #[test]
    fn amounts() {
        let a = |t: &str, q: Option<f64>, u: &str| Amount {
            text: t.into(),
            quantity: q,
            unit: u.into(),
        };
        for (input, want) in [
            ("2 l Milch", a("Milch", Some(2.0), "l")),
            ("500g Mehl", a("Mehl", Some(500.0), "g")),
            ("1,5 kg Äpfel", a("Äpfel", Some(1.5), "kg")),
            ("2 Liter Milch", a("Milch", Some(2.0), "l")),
            ("Milch 2x", a("Milch", Some(2.0), "")),
            ("Milch 2 l", a("Milch", Some(2.0), "l")),
            ("Milch 500g", a("Milch", Some(500.0), "g")),
            ("2x Milch", a("Milch", Some(2.0), "")),
            ("2 x Milch", a("Milch", Some(2.0), "")),
            ("3 Packungen Nudeln", a("Nudeln", Some(3.0), "Packungen")),
            ("ein Bund Petersilie", a("Petersilie", Some(1.0), "Bund")),
            ("zwei Gurken", a("Gurken", Some(2.0), "")),
            ("2 Pizzen", a("Pizzen", Some(2.0), "")),
            ("3 Packungen", a("Packungen", Some(3.0), "")),
            ("Eier", a("Eier", None, "")),
            ("eine Gurke", a("eine Gurke", None, "")),
            ("500g", a("500g", None, "")),
            ("0 Eier", a("0 Eier", None, "")),
            ("", a("", None, "")),
        ] {
            assert_eq!(read_amount(input), want, "{input:?}");
        }
    }

    fn check_spans(input: &str, q: &Quick) {
        let units: Vec<u16> = input.encode_utf16().collect();
        let mut at = 0;
        for f in &q.found {
            assert!(f.start < f.end && f.end <= units.len(), "{input:?} {f:?}");
            assert!(f.start >= at, "{input:?}: spans out of order");
            at = f.end;
            // no span starts or ends between the halves of a surrogate pair
            assert!(!(0xDC00..0xE000).contains(&units[f.start]), "{input:?}");
            if f.end < units.len() {
                assert!(!(0xDC00..0xE000).contains(&units[f.end]), "{input:?}");
            }
        }
        assert!(!q.text.is_empty() || input.is_empty());
    }

    proptest! {
        #[test]
        fn never_panics_and_spans_are_sound(input in ".{0,80}") {
            let q = quick(&input);
            check_spans(&input, &q);
            let _ = read_amount(&input);
        }

        #[test]
        fn words_of_the_grammar_never_panic(parts in proptest::collection::vec(
            prop_oneof![
                Just("um"), Just("am"), Just("jeden"), Just("alle"), Just("halb"), Just("viertel"),
                Just("nach"), Just("vor"), Just("12.1."), Just("19-21"), Just("Uhr"), Just("pm"),
                Just("@Ada"), Just("Dezember"), Just("24."), Just("2027-01-05"), Just("Montag"),
                Just("Stunden"), Just("2"), Just("0"), Just("99999999999"), Just(":"), Just("-"),
                Just("🎉"), Just("morgen"), Just("Abend"), Just("Erledigung"), Just("in"),
            ],
            0..10,
        )) {
            let input = parts.join(" ");
            let q = quick(&input);
            check_spans(&input, &q);
            let _ = read_amount(&input);
        }
    }
}
