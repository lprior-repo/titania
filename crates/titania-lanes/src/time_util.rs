use std::time::{SystemTime, SystemTimeError, UNIX_EPOCH};

use thiserror::Error;

const SECONDS_PER_DAY: u64 = 86_400;

#[derive(Debug, Error)]
pub enum UtcDateError {
    #[error("system clock precedes UNIX_EPOCH: {0}")]
    SystemClock(#[source] SystemTimeError),
    #[error("UTC civil date calculation overflowed")]
    Overflow,
}

pub fn utc_today() -> Result<String, UtcDateError> {
    let secs =
        SystemTime::now().duration_since(UNIX_EPOCH).map_err(UtcDateError::SystemClock)?.as_secs();
    format_utc_date(secs)
}

pub fn format_utc_date(unix_secs: u64) -> Result<String, UtcDateError> {
    let days = i64::try_from(unix_secs.div_euclid(SECONDS_PER_DAY))
        .map_err(|_overflow| UtcDateError::Overflow)?;
    let (year, month, day) = civil_from_days(days).ok_or(UtcDateError::Overflow)?;
    Ok(format!("{year:04}-{month:02}-{day:02}"))
}

#[must_use]
pub fn civil_from_days(unix_days: i64) -> Option<(i64, u32, u32)> {
    let shifted_days = unix_days.checked_add(719_468)?;
    let era = shifted_days.div_euclid(146_097);
    let day_of_era = shifted_days.rem_euclid(146_097);
    let year_of_era = year_of_era(day_of_era)?;
    let base_year = year_of_era.checked_add(era.checked_mul(400)?)?;
    let day_of_year = day_of_year(day_of_era, year_of_era)?;
    ymd_from_doy(base_year, day_of_year)
}

fn year_of_era(day_of_era: i64) -> Option<i64> {
    let leap_4 = day_of_era.checked_div(1_460)?;
    let leap_100 = day_of_era.checked_div(36_524)?;
    let leap_400 = day_of_era.checked_div(146_096)?;
    day_of_era.checked_sub(leap_4)?.checked_add(leap_100)?.checked_sub(leap_400)?.checked_div(365)
}

fn day_of_year(day_of_era: i64, year_of_era: i64) -> Option<i64> {
    let days_before_year = year_of_era
        .checked_mul(365)?
        .checked_add(year_of_era.checked_div(4)?)?
        .checked_sub(year_of_era.checked_div(100)?)?;
    day_of_era.checked_sub(days_before_year)
}

fn ymd_from_doy(base_year: i64, day_of_year: i64) -> Option<(i64, u32, u32)> {
    let march_month = day_of_year.checked_mul(5)?.checked_add(2)?.checked_div(153)?;
    let month_start = march_month.checked_mul(153)?.checked_add(2)?.checked_div(5)?;
    let day = day_of_year.checked_sub(month_start)?.checked_add(1)?;
    let (year, month) = calendar_year_month(base_year, march_month)?;
    let Ok(month_u32) = u32::try_from(month) else {
        return None;
    };
    let Ok(day_u32) = u32::try_from(day) else {
        return None;
    };
    Some((year, month_u32, day_u32))
}

fn calendar_year_month(base_year: i64, march_month: i64) -> Option<(i64, i64)> {
    let month =
        if march_month < 10 { march_month.checked_add(3)? } else { march_month.checked_sub(9)? };
    let year = if month <= 2 { base_year.checked_add(1)? } else { base_year };
    Some((year, month))
}
