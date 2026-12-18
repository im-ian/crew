//! The clock on the wall: this machine's time zone, which the program's
//! own time is not in.

/// A time as a person would read it off a clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wall {
    pub year: i32,
    /// 1 to 12.
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    /// Days since Sunday, 0 to 6.
    pub weekday: u8,
}

/// The wall time here at `unix` seconds.
#[cfg(unix)]
pub fn wall_at(unix: i64) -> Option<Wall> {
    let t = unix as libc::time_t;
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return None;
        }
        Some(Wall {
            year: tm.tm_year + 1900,
            month: (tm.tm_mon + 1) as u8,
            day: tm.tm_mday as u8,
            hour: tm.tm_hour as u8,
            minute: tm.tm_min as u8,
            second: tm.tm_sec as u8,
            weekday: tm.tm_wday as u8,
        })
    }
}

#[cfg(windows)]
pub fn wall_at(unix: i64) -> Option<Wall> {
    let zoned = jiff::Timestamp::from_second(unix).ok()?.to_zoned(jiff::tz::TimeZone::system());
    Some(Wall {
        year: i32::from(zoned.year()),
        month: zoned.month() as u8,
        day: zoned.day() as u8,
        hour: zoned.hour() as u8,
        minute: zoned.minute() as u8,
        second: zoned.second() as u8,
        weekday: zoned.weekday().to_sunday_zero_offset() as u8,
    })
}

/// A wall time here, as unix seconds. `day` may run past the month's end.
#[cfg(unix)]
pub fn unix_at(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> Option<i64> {
    // SAFETY: `mktime` reads and normalises the `tm` it is given, nothing else.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = year - 1900;
        tm.tm_mon = month as i32 - 1;
        tm.tm_mday = day as i32;
        tm.tm_hour = hour as i32;
        tm.tm_min = minute as i32;
        tm.tm_isdst = -1;
        let t = libc::mktime(&mut tm);
        (t != -1).then_some(t as i64)
    }
}

#[cfg(windows)]
pub fn unix_at(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> Option<i64> {
    let first = jiff::civil::Date::new(i16::try_from(year).ok()?, month as i8, 1).ok()?;
    let date = first.checked_add(jiff::Span::new().days(i64::from(day) - 1)).ok()?;
    let zoned = date.at(hour as i8, minute as i8, 0, 0).to_zoned(jiff::tz::TimeZone::system()).ok()?;
    Some(zoned.timestamp().as_second())
}

/// Now, in unix seconds.
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
