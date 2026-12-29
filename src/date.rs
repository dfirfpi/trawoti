pub const MAX_DAY_SECS: u64 = 24 * 3600; // 86,400s per day
pub const ROUND_UNIT_SECS: u64 = 30 * 60; // 30 minutes = 1,800s

pub const WEEKDAYS_SUN0: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
pub const WEEKDAYS_MON0: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SimpleDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl SimpleDate {
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) {
            return None;
        }
        let max_d = days_in_month(year, month);
        if day < 1 || day > max_d {
            return None;
        }
        Some(Self { year, month, day })
    }

    pub fn to_iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    pub fn from_iso(s: &str) -> Option<Self> {
        if s.len() != 10 {
            return None;
        }
        let bytes = s.as_bytes();
        if bytes[4] != b'-' || bytes[7] != b'-' {
            return None;
        }
        let year_str = &s[0..4];
        let month_str = &s[5..7];
        let day_str = &s[8..10];
        if !year_str.bytes().all(|b| b.is_ascii_digit())
            || !month_str.bytes().all(|b| b.is_ascii_digit())
            || !day_str.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let year: i32 = year_str.parse().ok()?;
        let month: u8 = month_str.parse().ok()?;
        let day: u8 = day_str.parse().ok()?;
        Self::new(year, month, day)
    }

    /// Days since 1970-01-01 (Howard Hinnant's civil-to-days algorithm).
    pub fn to_epoch_days(self) -> i64 {
        let y = self.year as i64 - if self.month <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = (y - era * 400) as u64;
        let m = self.month as u64;
        let m_adj = if m > 2 { m - 3 } else { m + 9 };
        let doy = (153 * m_adj + 2) / 5 + self.day as u64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe as i64 - 719_468
    }

    /// Reconstructs calendar date from days since 1970-01-01.
    pub fn from_epoch_days(days: i64) -> Self {
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe as i64 + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
        Self {
            year,
            month: m as u8,
            day: d as u8,
        }
    }

    pub fn add_days(self, delta: i64) -> Self {
        Self::from_epoch_days(self.to_epoch_days() + delta)
    }

    /// 0 = Sunday .. 6 = Saturday.
    pub fn weekday_sun0(self) -> usize {
        (self.to_epoch_days() + 4).rem_euclid(7) as usize
    }

    /// 0 = Monday .. 6 = Sunday.
    pub fn weekday_mon0(self) -> u8 {
        (self.to_epoch_days() + 3).rem_euclid(7) as u8
    }

    /// Returns the Monday starting the ISO week containing `self`.
    pub fn monday_of_week(self) -> Self {
        self.add_days(-(self.weekday_mon0() as i64))
    }

    /// Formats as `"Fri 14 Nov 2025"`.
    pub fn format_display(self) -> String {
        let wd = WEEKDAYS_SUN0[self.weekday_sun0()];
        let mon = MONTHS[(self.month.saturating_sub(1) as usize).min(11)];
        format!("{wd} {:02} {mon} {:04}", self.day, self.year)
    }

    /// Formats compactly as `"Mon 29 Dec"`.
    pub fn format_short(self) -> String {
        let wd = WEEKDAYS_SUN0[self.weekday_sun0()];
        let mon = MONTHS[(self.month.saturating_sub(1) as usize).min(11)];
        format!("{wd} {:02} {mon}", self.day)
    }
}

pub fn week_dates(monday: SimpleDate) -> [SimpleDate; 7] {
    std::array::from_fn(|i| monday.add_days(i as i64))
}

/// Returns all Monday-start week ranges `(monday, sunday)` overlapping `(year, month)`.
pub fn weeks_in_month(year: i32, month: u8) -> Vec<(SimpleDate, SimpleDate)> {
    let Some(first) = SimpleDate::new(year, month, 1) else {
        return Vec::new();
    };
    let last = SimpleDate {
        year,
        month,
        day: days_in_month(year, month),
    };
    let mut mon = first.monday_of_week();
    let mut out = Vec::new();
    while mon <= last {
        out.push((mon, mon.add_days(6)));
        mon = mon.add_days(7);
    }
    out
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

pub fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

#[cfg(unix)]
pub fn today_date() -> SimpleDate {
    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        _extra: [usize; 4],
    }

    unsafe extern "C" {
        fn time(tloc: *mut i64) -> i64;
        fn localtime_r(timep: *const i64, result: *mut Tm) -> *mut Tm;
    }

    unsafe {
        let now = time(std::ptr::null_mut());
        let mut tm = std::mem::MaybeUninit::<Tm>::zeroed();
        let ptr = localtime_r(&now, tm.as_mut_ptr());
        if ptr.is_null() {
            return SimpleDate {
                year: 1970,
                month: 1,
                day: 1,
            };
        }
        let tm = tm.assume_init();
        SimpleDate {
            year: tm.tm_year + 1900,
            month: (tm.tm_mon + 1) as u8,
            day: tm.tm_mday as u8,
        }
    }
}

#[cfg(windows)]
pub fn today_date() -> SimpleDate {
    #[repr(C)]
    struct SystemTimeWin {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTimeWin);
    }

    unsafe {
        let mut st = std::mem::MaybeUninit::<SystemTimeWin>::zeroed();
        GetLocalTime(st.as_mut_ptr());
        let st = st.assume_init();
        SimpleDate {
            year: st.year as i32,
            month: st.month as u8,
            day: st.day as u8,
        }
    }
}

/// Zero-padded time formatting (`00h 00m 00s`) so UI labels never jitter in length.
pub fn format_time(t: u64) -> String {
    let hours = t / 3600;
    let minutes = (t / 60) % 60;
    let seconds = t % 60;
    format!("{hours:02}h {minutes:02}m {seconds:02}s")
}

/// Compact cell formatting for weekly matrix (`"02:30"` or `"-"` when zero).
pub fn format_hm_cell(t: u64) -> String {
    if t == 0 {
        "-".to_string()
    } else {
        let rounded_mins = t.div_ceil(60);
        let h = rounded_mins / 60;
        let m = rounded_mins % 60;
        format!("{h:02}:{m:02}")
    }
}

/// Formats decimal hours (`"2.50h"`) for quick reporting into external platforms.
pub fn format_decimal_hours(t: u64) -> String {
    let hours = t as f64 / 3600.0;
    format!("{hours:.2}h")
}

pub fn round_up_30m(secs: u64) -> u64 {
    if secs == 0 {
        0
    } else {
        secs.div_ceil(ROUND_UNIT_SECS)
            .saturating_mul(ROUND_UNIT_SECS)
            .min(MAX_DAY_SECS)
    }
}

pub fn round_down_30m(secs: u64) -> u64 {
    (secs / ROUND_UNIT_SECS) * ROUND_UNIT_SECS
}

/// Parses manual duration edits:
/// - Exact values: `"1h 30m"`, `"90m"`, `"1.5h"`, `"01:30"`, `"01:30:00"`, `"0"`
/// - Signed deltas relative to `current_secs`: `"+30m"`, `"-15m"`, `"+1h 15m"`, `"-0:30"`
/// - Bare numbers (`"45"`, `"+15"`, `"-15"`) are treated as minutes.
pub fn parse_manual_duration(raw: &str, current_secs: u64) -> Result<u64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a duration (e.g. 1h 30m, 45m, 1.5h, +15m, -30m, 0)".to_string());
    }

    let (sign, rest) = if let Some(r) = trimmed.strip_prefix('+') {
        (1i8, r.trim())
    } else if let Some(r) = trimmed.strip_prefix('-') {
        (-1i8, r.trim())
    } else {
        (0i8, trimmed)
    };

    if rest.is_empty() {
        return Err("Missing duration value after '+' / '-'".to_string());
    }

    let delta_secs = parse_unsigned_duration(rest)?;

    let final_secs = match sign {
        0 => delta_secs,
        1 => current_secs.saturating_add(delta_secs),
        _ => current_secs.saturating_sub(delta_secs),
    };

    if final_secs > MAX_DAY_SECS {
        return Err("Single-day task time cannot exceed 24h (86400s)".to_string());
    }

    Ok(final_secs)
}

fn parse_unsigned_duration(s: &str) -> Result<u64, String> {
    if s == "0" {
        return Ok(0);
    }

    // Colon format: HH:MM or HH:MM:SS
    if s.contains(':') {
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() != 2 && parts.len() != 3 {
            return Err(format!("Invalid time format '{s}' (use HH:MM or HH:MM:SS)"));
        }
        let h: u64 = parts[0]
            .trim()
            .parse()
            .map_err(|_| format!("Invalid hours in '{s}'"))?;
        let m: u64 = parts[1]
            .trim()
            .parse()
            .map_err(|_| format!("Invalid minutes in '{s}'"))?;
        let sec: u64 = if parts.len() == 3 {
            parts[2]
                .trim()
                .parse()
                .map_err(|_| format!("Invalid seconds in '{s}'"))?
        } else {
            0
        };
        if m >= 60 || sec >= 60 {
            return Err("Minutes and seconds in HH:MM:SS must be < 60".to_string());
        }
        return Ok(h.saturating_mul(3600) + m * 60 + sec);
    }

    // Plain number without unit -> minutes (supports decimal like "30" or "0")
    if s.bytes().all(|b| b.is_ascii_digit()) {
        let mins: u64 = s
            .parse()
            .map_err(|_| format!("Invalid minute value '{s}'"))?;
        return Ok(mins.saturating_mul(60));
    }

    // Unit tokens (supports spaces or concatenated like "1h30m", "1h 30m", "1.5h", "45m", "30s")
    let mut total_secs: u64 = 0;
    let mut num_buf = String::new();
    let mut saw_any = false;

    for ch in s.chars() {
        if ch.is_ascii_digit() || ch == '.' {
            num_buf.push(ch);
        } else if ch.is_whitespace() {
            continue;
        } else {
            if num_buf.is_empty() {
                return Err(format!("Unexpected character '{ch}' in duration '{s}'"));
            }
            let val: f64 = num_buf
                .parse()
                .map_err(|_| format!("Invalid number '{num_buf}' in '{s}'"))?;
            if !val.is_finite() || val < 0.0 {
                return Err(format!("Invalid number '{num_buf}' in '{s}'"));
            }
            let mult = match ch.to_ascii_lowercase() {
                'h' => 3600.0,
                'm' => 60.0,
                's' => 1.0,
                _ => {
                    return Err(format!(
                        "Unknown unit '{ch}' in '{s}' (use h, m, or s)"
                    ));
                }
            };
            total_secs = total_secs.saturating_add((val * mult).round() as u64);
            num_buf.clear();
            saw_any = true;
        }
    }

    if !num_buf.is_empty() {
        // Trailing bare number after e.g. "1h 30" -> treat trailing as minutes
        let mins: f64 = num_buf
            .parse()
            .map_err(|_| format!("Invalid number '{num_buf}' in '{s}'"))?;
        total_secs = total_secs.saturating_add((mins * 60.0).round() as u64);
        saw_any = true;
    }

    if !saw_any {
        return Err(format!("Could not parse duration '{s}'"));
    }

    Ok(total_secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_days_and_week_math() {
        let epoch = SimpleDate::new(1970, 1, 1).unwrap();
        assert_eq!(epoch.to_epoch_days(), 0);
        assert_eq!(SimpleDate::from_epoch_days(0), epoch);

        // Cross-year boundary: Mon 28 Dec 2026 .. Sun 03 Jan 2027
        let jan4 = SimpleDate::new(2027, 1, 4).unwrap();
        assert_eq!(jan4.weekday_mon0(), 0); // Monday
        let last_mon = jan4.monday_of_week().add_days(-7);
        assert_eq!(last_mon, SimpleDate::new(2026, 12, 28).unwrap());
        let days = week_dates(last_mon);
        assert_eq!(days[0].to_iso(), "2026-12-28");
        assert_eq!(days[3].to_iso(), "2026-12-31");
        assert_eq!(days[4].to_iso(), "2027-01-01");
        assert_eq!(days[6].to_iso(), "2027-01-03");
    }

    #[test]
    fn rounding_and_manual_duration_parsing() {
        assert_eq!(round_up_30m(0), 0);
        assert_eq!(round_up_30m(1), 1800);
        assert_eq!(round_up_30m(1800), 1800);
        assert_eq!(round_up_30m(1801), 3600);

        assert_eq!(round_down_30m(0), 0);
        assert_eq!(round_down_30m(1799), 0);
        assert_eq!(round_down_30m(1800), 1800);
        assert_eq!(round_down_30m(3599), 1800);

        assert_eq!(parse_manual_duration("1h 30m", 0).unwrap(), 5400);
        assert_eq!(parse_manual_duration("1.5h", 0).unwrap(), 5400);
        assert_eq!(parse_manual_duration("01:30", 0).unwrap(), 5400);
        assert_eq!(parse_manual_duration("45", 0).unwrap(), 2700);
        assert_eq!(parse_manual_duration("+15m", 3600).unwrap(), 4500);
        assert_eq!(parse_manual_duration("-30m", 1200).unwrap(), 0);
        assert!(parse_manual_duration("25h", 0).is_err());
    }

    #[test]
    fn leap_years_and_exhaustive_multi_year_epoch_roundtrip() {
        assert!(!is_leap_year(1900));
        assert!(is_leap_year(2000));
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(2026));
        assert!(is_leap_year(2400));

        assert!(SimpleDate::new(2024, 2, 29).is_some());
        assert!(SimpleDate::new(2000, 2, 29).is_some());
        assert!(SimpleDate::new(2026, 2, 29).is_none());
        assert!(SimpleDate::new(1900, 2, 29).is_none());
        assert!(SimpleDate::new(2026, 0, 10).is_none());
        assert!(SimpleDate::new(2026, 13, 10).is_none());
        assert!(SimpleDate::new(2026, 4, 31).is_none());
        assert!(SimpleDate::new(2026, 1, 0).is_none());
        assert!(SimpleDate::new(1969, 12, 31).is_none());
        assert!(SimpleDate::new(10000, 1, 1).is_none());

        // Verify continuous day-by-day roundtrip from 1970-01-01 through 2035-12-31
        let start = SimpleDate::new(1970, 1, 1).unwrap().to_epoch_days();
        let end = SimpleDate::new(2035, 12, 31).unwrap().to_epoch_days();
        let mut prev_mon0 = SimpleDate::from_epoch_days(start).weekday_mon0();
        for day_num in (start + 1)..=end {
            let dt = SimpleDate::from_epoch_days(day_num);
            assert_eq!(dt.to_epoch_days(), day_num);
            let expected_mon0 = (prev_mon0 + 1) % 7;
            assert_eq!(dt.weekday_mon0(), expected_mon0);
            prev_mon0 = expected_mon0;
        }
    }

    #[test]
    fn iso_parsing_strictness_and_display_formatting() {
        let d = SimpleDate::from_iso("2026-12-29").unwrap();
        assert_eq!(d, SimpleDate::new(2026, 12, 29).unwrap());
        assert_eq!(d.to_iso(), "2026-12-29");
        assert_eq!(d.format_display(), "Tue 29 Dec 2026");
        assert_eq!(d.format_short(), "Tue 29 Dec");

        for invalid in [
            "",
            "2026-1-05",
            "2026-12-5",
            "2026/12/29",
            "2026-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-12-00",
            "2026-12-32",
            "abcd-ef-gh",
            "2026-12-29 ",
        ] {
            assert!(
                SimpleDate::from_iso(invalid).is_none(),
                "Expected '{invalid}' to fail ISO parsing"
            );
        }
    }

    #[test]
    fn weeks_in_month_and_monday_of_week_invariants() {
        assert!(weeks_in_month(2026, 0).is_empty());
        assert!(weeks_in_month(2026, 13).is_empty());

        for year in [2024, 2026] {
            for month in 1..=12 {
                let weeks = weeks_in_month(year, month);
                assert!((4..=6).contains(&weeks.len()));

                let first_day = SimpleDate::new(year, month, 1).unwrap();
                let last_day = SimpleDate::new(year, month, days_in_month(year, month)).unwrap();
                assert!(weeks.first().unwrap().0 <= first_day);
                assert!(weeks.first().unwrap().1 >= first_day);
                assert!(weeks.last().unwrap().0 <= last_day);
                assert!(weeks.last().unwrap().1 >= last_day);

                for (i, &(mon, sun)) in weeks.iter().enumerate() {
                    assert_eq!(mon.weekday_mon0(), 0);
                    assert_eq!(sun.weekday_mon0(), 6);
                    assert_eq!(sun, mon.add_days(6));
                    if i > 0 {
                        assert_eq!(mon, weeks[i - 1].0.add_days(7));
                    }
                }
            }
        }
    }

    #[test]
    fn time_cell_and_decimal_hour_formatting_invariants() {
        assert_eq!(format_time(0), "00h 00m 00s");
        assert_eq!(format_time(3661), "01h 01m 01s");
        assert_eq!(format_time(86_400), "24h 00m 00s");

        assert_eq!(format_hm_cell(0), "-");
        assert_eq!(format_hm_cell(1), "00:01");
        assert_eq!(format_hm_cell(59), "00:01");
        assert_eq!(format_hm_cell(60), "00:01");
        assert_eq!(format_hm_cell(61), "00:02");
        assert_eq!(format_hm_cell(5400), "01:30");

        assert_eq!(format_decimal_hours(0), "0.00h");
        assert_eq!(format_decimal_hours(900), "0.25h");
        assert_eq!(format_decimal_hours(1800), "0.50h");
        assert_eq!(format_decimal_hours(5400), "1.50h");
    }

    #[test]
    fn rounding_clamps_at_24h_and_manual_duration_edge_cases() {
        assert_eq!(round_up_30m(86_399), MAX_DAY_SECS);
        assert_eq!(round_up_30m(MAX_DAY_SECS), MAX_DAY_SECS);
        assert_eq!(round_up_30m(u64::MAX), MAX_DAY_SECS);
        assert_eq!(round_down_30m(86_399), 84_600);
        assert_eq!(round_down_30m(MAX_DAY_SECS), MAX_DAY_SECS);

        assert_eq!(parse_manual_duration("0", 5000).unwrap(), 0);
        assert_eq!(parse_manual_duration("01:15:30", 0).unwrap(), 4530);
        assert_eq!(parse_manual_duration("1h45m30s", 0).unwrap(), 6330);
        assert_eq!(parse_manual_duration("2H 10M", 0).unwrap(), 7800);
        assert_eq!(parse_manual_duration("1h 15", 0).unwrap(), 4500);
        assert_eq!(parse_manual_duration("+00:30", 1800).unwrap(), 3600);
        assert_eq!(parse_manual_duration("-01:00", 5400).unwrap(), 1800);
        assert_eq!(parse_manual_duration("-2h", 1800).unwrap(), 0);
        assert_eq!(parse_manual_duration("24h", 0).unwrap(), MAX_DAY_SECS);

        for bad in [
            "",
            "   ",
            "+",
            "-",
            "01:60",
            "01:00:60",
            "1:2:3:4",
            "10d",
            "abc",
            "24h 1m",
        ] {
            assert!(
                parse_manual_duration(bad, 3600).is_err(),
                "Expected '{bad}' to fail duration parsing"
            );
        }
        assert!(parse_manual_duration("+2h", 82_800).is_err());
    }

    #[test]
    fn today_date_returns_valid_calendar_date() {
        let today = today_date();
        assert!(SimpleDate::new(today.year, today.month, today.day).is_some());
        assert!(today.year >= 2024);
    }
}
