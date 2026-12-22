//! Days of the calendar (UTC) and seconds since 1970, each way: Howard
//! Hinnant's algorithms, and the times transcripts write.

/// A day since 1970 as year, month, day.
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// The day since 1970 of a date: before 1970, below zero.
pub fn days_of(year: i64, month: u32, day: u32) -> i64 {
    let (month, day) = (i64::from(month), i64::from(day));
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// Seconds since 1970 of a time as transcripts write it
/// (`2026-11-15T19:45:55.123Z`); none before 1970.
pub fn epoch(time: &str) -> Option<u64> {
    let number = |range: std::ops::Range<usize>| time.get(range)?.parse::<u32>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    let days = u64::try_from(days_of(i64::from(year), month, day)).ok()?;
    Some(days * 86_400 + u64::from(hour) * 3600 + u64::from(minute) * 60 + u64::from(second))
}

/// Seconds since 1970 of a time with its offset from UTC, as trackers
/// write it (`2026-12-15T12:15:11.373+0200`, `…+02:00`, `…Z`); none
/// without an offset.
pub fn epoch_zoned(time: &str) -> Option<u64> {
    let local = i64::try_from(epoch(time)?).ok()?;
    let zone = time.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    if zone == "Z" {
        return u64::try_from(local).ok();
    }
    let sign = match zone.chars().next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let digits: Vec<i64> = zone.chars().skip(1).filter(|&c| c != ':').map(|c| c.to_digit(10).map(i64::from)).collect::<Option<_>>()?;
    let [h1, h2, m1, m2] = digits[..] else { return None };
    u64::try_from(local - sign * ((h1 * 10 + h2) * 3600 + (m1 * 10 + m2) * 60)).ok()
}

/// `2026-11-15T19:45:55` of seconds since 1970.
pub fn iso(secs: i64) -> String {
    let rest = secs.rem_euclid(86_400);
    format!("{}T{:02}:{:02}:{:02}", day(secs), rest / 3600, rest % 3600 / 60, rest % 60)
}

/// `2026-11-15` of seconds since 1970.
pub fn day(secs: i64) -> String {
    let (year, month, day) = civil(secs.div_euclid(86_400));
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests;
