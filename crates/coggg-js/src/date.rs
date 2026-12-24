//! Days, times, and how far local time is from UTC.

use std::sync::OnceLock;

pub const DAY: f64 = 86_400_000.0;

/// Days since 1970 of a date; `month` from 0, and it may be out of range.
pub fn days(year: f64, month: f64) -> f64 {
    let y = year + (month / 12.0).floor();
    let m = month.rem_euclid(12.0);
    // Years that begin in March, so that leap days come last.
    let (y, m) = if m < 2.0 {
        (y - 1.0, m + 10.0)
    } else {
        (y, m - 2.0)
    };
    let era = (y / 400.0).floor();
    let yoe = y - era * 400.0;
    let doy = ((153.0 * m + 2.0) / 5.0).floor();
    let doe = yoe * 365.0 + (yoe / 4.0).floor() - (yoe / 100.0).floor() + doy;
    era * 146097.0 + doe - 719468.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parts {
    pub year: f64,
    /// From 0.
    pub month: f64,
    pub day: f64,
    pub hour: f64,
    pub minute: f64,
    pub second: f64,
    pub ms: f64,
    /// 0 is Sunday.
    pub weekday: usize,
}

pub fn split(t: f64) -> Parts {
    let d = (t / DAY).floor();
    let rest = t - d * DAY;
    let z = d + 719468.0;
    let era = (z / 146097.0).floor();
    let doe = z - era * 146097.0;
    let yoe = ((doe - (doe / 1460.0).floor() + (doe / 36524.0).floor() - (doe / 146096.0).floor())
        / 365.0)
        .floor();
    let doy = doe - (365.0 * yoe + (yoe / 4.0).floor() - (yoe / 100.0).floor());
    let mp = ((5.0 * doy + 2.0) / 153.0).floor();
    let day = doy - ((153.0 * mp + 2.0) / 5.0).floor() + 1.0;
    let month = if mp < 10.0 { mp + 2.0 } else { mp - 10.0 };
    let year = yoe + era * 400.0 + (month < 2.0) as u8 as f64;
    Parts {
        year,
        month,
        day,
        hour: (rest / 3_600_000.0).floor(),
        minute: (rest / 60_000.0).floor() % 60.0,
        second: (rest / 1000.0).floor() % 60.0,
        ms: rest % 1000.0,
        weekday: (d + 4.0).rem_euclid(7.0) as usize,
    }
}

pub fn make_day(year: f64, month: f64, day: f64) -> f64 {
    if !(year.is_finite() && month.is_finite() && day.is_finite()) {
        return f64::NAN;
    }
    let (y, m, d) = (year.trunc(), month.trunc(), day.trunc());
    if y.abs() > 400_000.0 || m.abs() > 4_800_000.0 {
        return f64::NAN;
    }
    days(y, m) + d - 1.0
}

pub fn make_time(h: f64, m: f64, s: f64, ms: f64) -> f64 {
    if !(h.is_finite() && m.is_finite() && s.is_finite() && ms.is_finite()) {
        return f64::NAN;
    }
    h.trunc() * 3_600_000.0 + m.trunc() * 60_000.0 + s.trunc() * 1000.0 + ms.trunc()
}

pub fn make_date(day: f64, time: f64) -> f64 {
    let t = day * DAY + time;
    if t.is_finite() {
        t
    } else {
        f64::NAN
    }
}

/// Times too far away are no times.
pub fn clip(t: f64) -> f64 {
    if t.is_finite() && t.abs() <= 8.64e15 {
        t.trunc() + 0.0
    } else {
        f64::NAN
    }
}

pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
pub const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// What a text says: a time in milliseconds, and whether that is UTC.
pub fn parse(s: &str) -> Option<(f64, bool)> {
    parse_iso(s).or_else(|| parse_loose(s))
}

fn digits(b: &[u8], at: &mut usize, n: usize) -> Option<f64> {
    let part = b.get(*at..*at + n)?;
    if !part.iter().all(u8::is_ascii_digit) {
        return None;
    }
    *at += n;
    std::str::from_utf8(part).ok()?.parse().ok()
}

fn parse_iso(s: &str) -> Option<(f64, bool)> {
    let b = s.as_bytes();
    let mut i = 0;
    let year = match b.first()? {
        c @ (b'+' | b'-') => {
            i = 1;
            let y = digits(b, &mut i, 6)?;
            if *c == b'-' && y == 0.0 {
                return None;
            }
            if *c == b'-' {
                -y
            } else {
                y
            }
        }
        _ => digits(b, &mut i, 4)?,
    };
    let (mut month, mut day) = (1.0, 1.0);
    if b.get(i) == Some(&b'-') {
        i += 1;
        month = digits(b, &mut i, 2)?;
        if b.get(i) == Some(&b'-') {
            i += 1;
            day = digits(b, &mut i, 2)?;
        }
    }
    let (mut h, mut m, mut sec, mut ms) = (0.0, 0.0, 0.0, 0.0);
    let mut utc = true;
    let mut offset = 0.0;
    if matches!(b.get(i), Some(b'T' | b't' | b' ')) {
        i += 1;
        h = digits(b, &mut i, 2)?;
        (b.get(i) == Some(&b':')).then_some(())?;
        i += 1;
        m = digits(b, &mut i, 2)?;
        if b.get(i) == Some(&b':') {
            i += 1;
            sec = digits(b, &mut i, 2)?;
            if matches!(b.get(i), Some(b'.' | b',')) {
                i += 1;
                let from = i;
                while b.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
                if i == from {
                    return None;
                }
                let f: f64 = format!("0.{}", &s[from..i]).parse().ok()?;
                ms = (f * 1000.0 + 1e-9).floor();
            }
        }
        utc = false;
        match b.get(i) {
            Some(b'Z' | b'z') => {
                utc = true;
                i += 1;
            }
            Some(c @ (b'+' | b'-')) => {
                i += 1;
                let oh = digits(b, &mut i, 2)?;
                if b.get(i) == Some(&b':') {
                    i += 1;
                }
                let om = digits(b, &mut i, 2)?;
                if oh > 23.0 || om > 59.0 {
                    return None;
                }
                offset = oh * 60.0 + om;
                if *c == b'-' {
                    offset = -offset;
                }
                utc = true;
            }
            _ => {}
        }
    }
    // As in the other engines, 30 February is a day in March.
    let fits = i == b.len()
        && (1.0..=12.0).contains(&month)
        && (1.0..=31.0).contains(&day)
        && m <= 59.0
        && sec <= 59.0
        && (h <= 23.0 || (h == 24.0 && m == 0.0 && sec == 0.0 && ms == 0.0));
    if !fits {
        return None;
    }
    let t = make_date(make_day(year, month - 1.0, day), make_time(h, m, sec, ms));
    Some((t - offset * 60_000.0, utc))
}

/// `Tue Mar 01 2022 10:00:00 GMT+0100 (CET)`, `3/1/2022 5:06 PM` and
/// others alike.
fn parse_loose(s: &str) -> Option<(f64, bool)> {
    let b = s.as_bytes();
    if matches!(b.first(), Some(b'+' | b'-')) {
        return None;
    }
    let mut i = 0;
    let mut numbers: Vec<f64> = Vec::new();
    let (mut month, mut time, mut offset) = (None, None, None);
    let (mut pm, mut year) = (None, None);
    while i < b.len() {
        let c = b[i];
        if c == b'(' {
            // A comment.
            let mut depth = 0;
            while i < b.len() {
                match b[i] {
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                i += 1;
                if depth == 0 {
                    break;
                }
            }
        } else if c.is_ascii_digit() {
            let from = i;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            let v: f64 = s[from..i].parse().ok()?;
            if b.get(i) == Some(&b':') && time.is_none() {
                let mut parts = [v, 0.0, 0.0, 0.0];
                let mut n = 1;
                while n < 3 && b.get(i) == Some(&b':') {
                    i += 1;
                    let from = i;
                    while b.get(i).is_some_and(u8::is_ascii_digit) {
                        i += 1;
                    }
                    parts[n] = s[from..i].parse().ok()?;
                    n += 1;
                }
                if n == 3 && b.get(i) == Some(&b'.') {
                    i += 1;
                    let from = i;
                    while b.get(i).is_some_and(u8::is_ascii_digit) {
                        i += 1;
                    }
                    let f: f64 = format!("0.{}0", &s[from..i]).parse().ok()?;
                    parts[3] = (f * 1000.0).floor();
                }
                time = Some(parts);
            } else {
                if i - from >= 3 && year.is_none() {
                    year = Some(v);
                    if numbers.is_empty() && month.is_none() {
                        // `2022/3/1`: the year stands first.
                        numbers.push(f64::INFINITY);
                    }
                } else {
                    numbers.push(v);
                }
            }
        } else if (c == b'+' || c == b'-') && time.is_some() {
            i += 1;
            let from = i;
            while b.get(i).is_some_and(|c| c.is_ascii_digit() || *c == b':') {
                i += 1;
            }
            let d: String = s[from..i].chars().filter(|c| *c != ':').collect();
            let v: f64 = d.parse().ok()?;
            let v = if d.len() <= 2 {
                v * 60.0
            } else {
                (v / 100.0).floor() * 60.0 + v % 100.0
            };
            offset = Some(if c == b'-' { -v } else { v });
        } else if c.is_ascii_alphabetic() {
            let from = i;
            while b.get(i).is_some_and(u8::is_ascii_alphabetic) {
                i += 1;
            }
            let w = s[from..i].to_ascii_lowercase();
            match w.as_str() {
                "am" => pm = Some(false),
                "pm" => pm = Some(true),
                "z" | "utc" | "gmt" | "ut" => {
                    offset.get_or_insert(0.0);
                }
                "est" => offset = Some(-300.0),
                "edt" | "ast" => offset = Some(-240.0),
                "cst" => offset = Some(-360.0),
                "cdt" => offset = Some(-300.0),
                "mst" => offset = Some(-420.0),
                "mdt" => offset = Some(-360.0),
                "pst" => offset = Some(-480.0),
                "pdt" => offset = Some(-420.0),
                "t" | "at" | "of" | "th" | "st" | "nd" | "rd" => {}
                w if w.len() >= 3 => {
                    let m = MONTHS.iter().position(|m| m.to_ascii_lowercase() == w[..3]);
                    let d = WEEKDAYS.iter().any(|d| d.to_ascii_lowercase() == w[..3]);
                    match m {
                        Some(m) => month = Some(m as f64),
                        None if d => {}
                        None => return None,
                    }
                }
                _ => return None,
            }
        } else if c.is_ascii_whitespace() || b",/-.".contains(&c) {
            i += 1;
        } else {
            return None;
        }
    }
    let year_first = numbers.first() == Some(&f64::INFINITY);
    numbers.retain(|n| n.is_finite());
    let (month, day) = match month {
        Some(m) => {
            let d = if numbers.is_empty() {
                1.0
            } else {
                numbers.remove(0)
            };
            (m, d)
        }
        None => {
            if numbers.len() < 2 {
                return None;
            }
            let m = numbers.remove(0);
            (m - 1.0, numbers.remove(0))
        }
    };
    let _ = year_first;
    let year = match year {
        Some(y) => y,
        None => match numbers.first() {
            Some(y) if *y < 50.0 => 2000.0 + y,
            Some(y) => 1900.0 + y,
            None => 2001.0,
        },
    };
    let [mut h, m, sec, ms] = time.unwrap_or_default();
    match pm {
        Some(true) if h < 12.0 => h += 12.0,
        Some(false) if h == 12.0 => h = 0.0,
        _ => {}
    }
    if !(0.0..12.0).contains(&month)
        || !(1.0..=31.0).contains(&day)
        || h > 24.0
        || m > 59.0
        || sec > 59.0
    {
        return None;
    }
    let t = make_date(make_day(year, month, day), make_time(h, m, sec, ms));
    match offset {
        Some(o) => Some((t - o * 60_000.0, true)),
        None => Some((t, false)),
    }
}

// ---- time zones ----

/// The computer's time zone, from the files Unix systems keep.
struct Zone {
    /// From when on (seconds since 1970) which offset (seconds) holds.
    changes: Vec<(i64, i64)>,
    first: i64,
    /// What holds after the last change.
    rule: Option<Rule>,
}

/// Summer time by a yearly rule, such as `CET-1CEST,M3.5.0,M10.5.0/3`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rule {
    standard: i64,
    summer: Option<(i64, Moment, Moment)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Moment {
    /// Month, week and weekday; or `J` days, or days from 0.
    kind: u8,
    a: i64,
    b: i64,
    c: i64,
    time: i64,
}

impl Moment {
    /// Seconds since 1970, in local time.
    fn in_year(&self, year: f64) -> i64 {
        let day = match self.kind {
            0 => {
                let first = days(year, self.a as f64 - 1.0) as i64;
                let weekday = (first + 4).rem_euclid(7);
                let mut d = first + (self.c - weekday).rem_euclid(7) + (self.b - 1) * 7;
                let next = days(year, self.a as f64) as i64;
                while d >= next {
                    d -= 7;
                }
                d
            }
            1 => {
                let first = days(year, 0.0) as i64;
                let leap = days(year, 2.0) - days(year, 1.0) == 29.0;
                first + self.a - 1 + (leap && self.a >= 60) as i64
            }
            _ => days(year, 0.0) as i64 + self.a,
        };
        day * 86400 + self.time
    }
}

fn parse_rule(s: &str) -> Option<Rule> {
    let b = s.as_bytes();
    let mut i = 0;
    let name = |i: &mut usize| {
        if b.get(*i) == Some(&b'<') {
            while b.get(*i).is_some_and(|c| *c != b'>') {
                *i += 1;
            }
            *i += 1;
        } else {
            while b.get(*i).is_some_and(u8::is_ascii_alphabetic) {
                *i += 1;
            }
        }
    };
    let number = |i: &mut usize| -> Option<i64> {
        let from = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        s[from..*i].parse().ok()
    };
    let time = |i: &mut usize| -> Option<i64> {
        let mut sign = 1;
        if let Some(c @ (b'+' | b'-')) = b.get(*i) {
            sign = if *c == b'-' { -1 } else { 1 };
            *i += 1;
        }
        let mut t = number(i)? * 3600;
        let mut unit = 60;
        while b.get(*i) == Some(&b':') && unit > 0 {
            *i += 1;
            t += number(i)? * unit;
            unit /= 60;
        }
        Some(sign * t)
    };
    name(&mut i);
    let standard = -time(&mut i)?;
    if i >= b.len() {
        return Some(Rule {
            standard,
            summer: None,
        });
    }
    name(&mut i);
    let mut summer = standard + 3600;
    if b.get(i).is_some_and(|c| *c != b',') {
        summer = -time(&mut i)?;
    }
    let mut moment = || -> Option<Moment> {
        if b.get(i) != Some(&b',') {
            return None;
        }
        i += 1;
        let mut m = Moment {
            kind: 2,
            a: 0,
            b: 0,
            c: 0,
            time: 7200,
        };
        match b.get(i)? {
            b'M' => {
                m.kind = 0;
                i += 1;
                m.a = number(&mut i)?;
                i += 1;
                m.b = number(&mut i)?;
                i += 1;
                m.c = number(&mut i)?;
            }
            b'J' => {
                m.kind = 1;
                i += 1;
                m.a = number(&mut i)?;
            }
            _ => m.a = number(&mut i)?,
        }
        if b.get(i) == Some(&b'/') {
            i += 1;
            m.time = time(&mut i)?;
        }
        Some(m)
    };
    let (from, to) = (moment()?, moment()?);
    Some(Rule {
        standard,
        summer: Some((summer, from, to)),
    })
}

fn parse_zone(b: &[u8]) -> Option<Zone> {
    let int = |at: usize, n: usize| -> Option<i64> {
        let p = b.get(at..at + n)?;
        let start = if p[0] & 128 != 0 { -1 } else { 0 };
        Some(p.iter().fold(start, |v, x| v << 8 | *x as i64))
    };
    let mut at = 0;
    let mut size = 4;
    for round in 0..2 {
        if b.get(at..at + 4)? != b"TZif" {
            return None;
        }
        let version = b[at + 4];
        let c: Vec<usize> = (0..6)
            .filter_map(|i| int(at + 20 + i * 4, 4))
            .map(|v| v as usize)
            .collect();
        let [utc, std, leap, times, types, chars] = c[..] else {
            return None;
        };
        let body = at + 44;
        let end = body + times * size + times + types * 6 + chars + leap * (size + 4) + std + utc;
        if round == 0 && version >= b'2' {
            at = end;
            size = 8;
            continue;
        }
        let kinds = body + times * size;
        let offset = |k: usize| int(kinds + times + k * 6, 4);
        let mut changes = Vec::new();
        for i in 0..times {
            let k = *b.get(kinds + i)? as usize;
            changes.push((int(body + i * size, size)?, offset(k)?));
        }
        let rule = std::str::from_utf8(b.get(end..)?)
            .ok()
            .and_then(|s| parse_rule(s.trim()));
        return Some(Zone {
            changes,
            first: offset(0)?,
            rule,
        });
    }
    None
}

impl Zone {
    /// Seconds ahead of UTC at a time in seconds since 1970, UTC.
    fn at(&self, t: i64) -> i64 {
        let i = self.changes.partition_point(|c| c.0 <= t);
        if i == self.changes.len() {
            if let Some(r) = &self.rule {
                let Some((summer, from, to)) = r.summer else {
                    return r.standard;
                };
                let year = split((t + r.standard) as f64 * 1000.0).year;
                let a = from.in_year(year) - r.standard;
                let b = to.in_year(year) - summer;
                let inside = if a < b {
                    t >= a && t < b
                } else {
                    t >= a || t < b
                };
                return if inside { summer } else { r.standard };
            }
        }
        match i {
            0 => self.first,
            i => self.changes[i - 1].1,
        }
    }
}

fn zone() -> &'static Option<Zone> {
    static ZONE: OnceLock<Option<Zone>> = OnceLock::new();
    ZONE.get_or_init(|| {
        let read = |p: &str| std::fs::read(p).ok().and_then(|b| parse_zone(&b));
        if let Ok(tz) = std::env::var("TZ") {
            let tz = tz.trim_start_matches(':');
            if !tz.is_empty() {
                let safe = !tz.contains("..") && !tz.starts_with('/');
                let file = safe
                    .then(|| read(&format!("/usr/share/zoneinfo/{tz}")))
                    .flatten();
                return file.or_else(|| {
                    parse_rule(tz).map(|rule| Zone {
                        changes: Vec::new(),
                        first: rule.standard,
                        rule: Some(rule),
                    })
                });
            }
        }
        read("/etc/localtime")
    })
}

/// Minutes local time is ahead of UTC at a time in milliseconds, which is
/// itself local if `local`.
pub fn system_offset(ms: f64, local: bool) -> f64 {
    let Some(z) = zone() else { return 0.0 };
    if !ms.is_finite() {
        return 0.0;
    }
    let t = (ms / 1000.0).floor() as i64;
    if !local {
        return z.at(t) as f64 / 60.0;
    }
    // Of two offsets that could be meant, the one from before the change.
    let before = z.at(t - z.at(t - 86400));
    let guess = z.at(t - 86400);
    if z.at(t - guess) == guess {
        return guess as f64 / 60.0;
    }
    if z.at(t - before) == before {
        return before as f64 / 60.0;
    }
    guess as f64 / 60.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_back() {
        for t in [
            0.0,
            -1.0,
            951782400000.0,
            1709164800000.0,
            -62198755200000.0,
            8.64e15,
        ] {
            let p = split(t);
            let d = make_day(p.year, p.month, p.day);
            assert_eq!(make_date(d, make_time(p.hour, p.minute, p.second, p.ms)), t);
        }
        let p = split(1709164800000.0);
        assert_eq!((p.year, p.month, p.day, p.weekday), (2024.0, 1.0, 29.0, 4));
    }

    #[test]
    fn texts() {
        let utc = |s| parse(s).filter(|p| p.1).map(|p| p.0);
        assert_eq!(utc("1970-01-01"), Some(0.0));
        assert_eq!(utc("2024-02-29T12:30:00.5+02:00"), Some(1709202600500.0));
        assert_eq!(utc("2023-02-29"), Some(1677628800000.0));
        assert_eq!(parse("2023-02-32"), None);
        assert_eq!(parse("2023-13-01"), None);
        assert_eq!(utc("Thu, 01 Jan 1970 00:00:01 GMT"), Some(1000.0));
        assert_eq!(utc("Thu Jan 01 1970 01:00:00 GMT+0100 (CET)"), Some(0.0));
        assert_eq!(parse("3/1/2022 5:06 PM"), Some((1646154360000.0, false)));
        assert_eq!(parse("Dec 25, 1995"), Some((819849600000.0, false)));
        assert_eq!(parse("hello"), None);
    }

    #[test]
    fn summer_time() {
        let r = parse_rule("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        let z = Zone {
            changes: Vec::new(),
            first: 3600,
            rule: Some(r),
        };
        assert_eq!(z.at(1711846799), 3600); // 31 March 2024, 00:59:59 UTC
        assert_eq!(z.at(1711846800), 7200);
        assert_eq!(z.at(1729990799), 7200);
        assert_eq!(z.at(1729990800), 3600);
        let r = parse_rule("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        let z = Zone {
            changes: Vec::new(),
            first: 36000,
            rule: Some(r),
        };
        assert_eq!(z.at(1704067200), 39600); // January
        assert_eq!(z.at(1719792000), 36000); // July
    }
}
