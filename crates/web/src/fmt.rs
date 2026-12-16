//! Indonesian number and time formatting.

/// 1234.5 -> "1.234,5"
pub fn num(v: f64, decimals: usize) -> String {
    let s = format!("{:.*}", decimals, v.abs());
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    if !frac.is_empty() {
        out.push(',');
        out.push_str(frac);
    }
    if v < 0.0 { format!("-{out}") } else { out }
}

pub fn km(v: f64) -> String {
    num(v, if v < 100.0 { 1 } else { 0 })
}

pub fn now() -> i64 {
    js_sys::Date::now() as i64
}

/// Clock style for a running ride: "1:04:09".
pub fn clock(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub fn duration(ms: i64) -> String {
    let m = ms.max(0) / 60_000;
    if m >= 60 {
        format!("{} j {} mnt", m / 60, m % 60)
    } else {
        format!("{m} mnt")
    }
}

pub fn ago(at: i64, now: i64) -> String {
    let s = (now - at).max(0) / 1000;
    match s {
        0..=44 => "baru saja".into(),
        45..=3599 => format!("{} mnt lalu", (s / 60).max(1)),
        3600..=86_399 => format!("{} jam lalu", s / 3600),
        _ => format!("{} hari lalu", s / 86_400),
    }
}

const MONTHS: [&str; 12] = [
    "Januari",
    "Februari",
    "Maret",
    "April",
    "Mei",
    "Juni",
    "Juli",
    "Agustus",
    "September",
    "Oktober",
    "November",
    "Desember",
];

pub fn month(i: usize) -> &'static str {
    MONTHS[i % 12]
}

fn date_of(at: i64) -> js_sys::Date {
    js_sys::Date::new(&(at as f64).into())
}

pub fn time(at: i64) -> String {
    let d = date_of(at);
    format!("{:02}.{:02}", d.get_hours(), d.get_minutes())
}

/// "12 Des" this year, "12 Des 2025" otherwise.
pub fn date(at: i64) -> String {
    let (d, n) = (date_of(at), date_of(now()));
    let day = format!("{} {}", d.get_date(), &month(d.get_month() as usize)[..3]);
    if d.get_full_year() == n.get_full_year() {
        day
    } else {
        format!("{day} {}", d.get_full_year())
    }
}

/// Key and label of the day a message belongs to.
pub fn day(at: i64) -> String {
    let today = date_of(now()).to_date_string();
    let d = date_of(at).to_date_string();
    if d == today {
        "Hari ini".into()
    } else if d == date_of(now() - 86_400_000).to_date_string() {
        "Kemarin".into()
    } else {
        date(at)
    }
}

pub fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

pub fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}
