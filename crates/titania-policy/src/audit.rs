use serde::Serialize;

use crate::{
    Exception, ExceptionError, PolicyDefaults, PolicyDigest, ProfileError, parse_exceptions,
    parse_profile,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct PolicyAuditInputs<'a> {
    pub policy: Option<&'a str>,
    pub exceptions: Option<&'a str>,
    pub deny: Option<&'a str>,
    pub clippy: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExpiringException {
    pub rule_id: String,
    pub path: String,
    pub owner: String,
    pub expires_on: String,
    pub days_remaining: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PolicyAuditReport {
    pub policy_digest: String,
    pub today: String,
    pub warn_window_days: u32,
    pub active_exception_count: usize,
    pub expiring_soon: Vec<ExpiringException>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyAuditError {
    Profile(ProfileError),
    Exceptions(ExceptionError),
    InvalidDate(String),
}

impl std::fmt::Display for PolicyAuditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Profile(err) => write!(f, "policy profile error: {err:?}"),
            Self::Exceptions(err) => write!(f, "policy exception error ({}): {err:?}", err.code()),
            Self::InvalidDate(date) => write!(f, "invalid ISO date: {date}"),
        }
    }
}

impl std::error::Error for PolicyAuditError {}

pub fn audit_policy_files(
    defaults: &PolicyDefaults,
    inputs: PolicyAuditInputs<'_>,
    today: &str,
    warn_window_days: u32,
) -> Result<PolicyAuditReport, PolicyAuditError> {
    if parse_iso_days(today).is_none() {
        return Err(PolicyAuditError::InvalidDate(today.to_owned()));
    }
    if let Some(content) = inputs.policy {
        let _profile = parse_profile(content).map_err(PolicyAuditError::Profile)?;
    }
    let exceptions = match inputs.exceptions {
        Some(content) => parse_exceptions(content, today).map_err(PolicyAuditError::Exceptions)?,
        None => Vec::new(),
    };
    let digest = PolicyDigest::compute(
        defaults,
        inputs.policy,
        inputs.exceptions,
        inputs.deny,
        inputs.clippy,
    );
    let expiring_soon = collect_expiring(&exceptions, today, warn_window_days);
    Ok(PolicyAuditReport {
        policy_digest: digest.as_hex().to_owned(),
        today: today.to_owned(),
        warn_window_days,
        active_exception_count: exceptions.len(),
        expiring_soon,
    })
}

fn collect_expiring(
    exceptions: &[Exception],
    today: &str,
    warn_window_days: u32,
) -> Vec<ExpiringException> {
    let mut expiring: Vec<ExpiringException> =
        exceptions.iter().filter_map(|exc| expiring_entry(exc, today, warn_window_days)).collect();
    expiring.sort_by(|a, b| {
        a.days_remaining
            .cmp(&b.days_remaining)
            .then_with(|| a.rule_id.cmp(&b.rule_id))
            .then_with(|| a.path.cmp(&b.path))
    });
    expiring
}

fn expiring_entry(
    exc: &Exception,
    today: &str,
    warn_window_days: u32,
) -> Option<ExpiringException> {
    let delta = days_between_iso_dates(today, &exc.expires_on)?;
    let Ok(remaining) = u32::try_from(delta) else {
        return None;
    };
    (remaining <= warn_window_days).then(|| ExpiringException {
        rule_id: exc.rule_id.as_str().to_owned(),
        path: exc.path.as_str().to_owned(),
        owner: exc.owner.to_string(),
        expires_on: exc.expires_on.to_string(),
        days_remaining: remaining,
    })
}

#[must_use]
pub fn days_between_iso_dates(start: &str, end: &str) -> Option<i64> {
    let start_days = parse_iso_days(start)?;
    let end_days = parse_iso_days(end)?;
    end_days.checked_sub(start_days)
}

#[must_use]
pub fn add_days_iso(iso: &str, days: u32) -> Option<String> {
    let start_days = parse_iso_days(iso)?;
    let target_days = start_days.checked_add(i64::from(days))?;
    let (year, month, day) = civil_from_days(target_days)?;
    if !(1..=9999).contains(&year) {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

#[must_use]
pub fn parse_iso_days(iso: &str) -> Option<i64> {
    iso.bytes().all(|byte| byte == b'-' || byte.is_ascii_digit()).then_some(())?;
    let (year_str, rest) = iso.split_once('-')?;
    let (month_str, day_str) = rest.split_once('-')?;
    if year_str.len() != 4 || month_str.len() != 2 || day_str.len() != 2 {
        return None;
    }
    let Ok(year) = year_str.parse::<i64>() else {
        return None;
    };
    let Ok(month) = month_str.parse::<u32>() else {
        return None;
    };
    let Ok(day) = day_str.parse::<u32>() else {
        return None;
    };
    days_from_civil(year, month, day)
}

#[must_use]
pub fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    if !is_valid_civil_date(year, month, day) {
        return None;
    }
    let adjusted_year = if month <= 2 { year.checked_sub(1)? } else { year };
    let doy = day_of_year(month, day)?;
    days_from_adjusted_year(adjusted_year, doy)
}

#[must_use]
pub fn civil_from_days(days: i64) -> Option<(i64, u32, u32)> {
    let shifted = days.checked_add(719_468)?;
    let era = shifted.div_euclid(146_097);
    let doe = shifted.rem_euclid(146_097);
    let yoe = doe
        .checked_sub(doe.div_euclid(1460))?
        .checked_add(doe.div_euclid(36_524))?
        .checked_sub(doe.div_euclid(146_096))?
        .div_euclid(365);
    let year_base = yoe.checked_add(era.checked_mul(400)?)?;
    let doy = doy_from_doe(doe, yoe)?;
    civil_from_year_doy(year_base, doy)
}

fn doy_from_doe(doe: i64, yoe: i64) -> Option<i64> {
    let year_days =
        yoe.checked_mul(365)?.checked_add(yoe.div_euclid(4))?.checked_sub(yoe.div_euclid(100))?;
    doe.checked_sub(year_days)
}

fn civil_from_year_doy(year_base: i64, doy: i64) -> Option<(i64, u32, u32)> {
    let mp = doy.checked_mul(5)?.checked_add(2)?.div_euclid(153);
    let day = day_from_mp(doy, mp)?;
    let (year, month) = year_month_from_mp(year_base, mp)?;
    is_valid_civil_date(year, month, day).then_some((year, month, day))
}

fn day_from_mp(doy: i64, mp: i64) -> Option<u32> {
    let day_i64 =
        doy.checked_sub(mp.checked_mul(153)?.checked_add(2)?.div_euclid(5))?.checked_add(1)?;
    let Ok(value) = u32::try_from(day_i64) else {
        return None;
    };
    Some(value)
}

fn year_month_from_mp(year_base: i64, mp: i64) -> Option<(i64, u32)> {
    let month_i64 = if mp < 10 { mp.checked_add(3)? } else { mp.checked_sub(9)? };
    let year = if month_i64 <= 2 { year_base.checked_add(1)? } else { year_base };
    let Ok(month) = u32::try_from(month_i64) else {
        return None;
    };
    Some((year, month))
}

const fn is_valid_civil_date(year: i64, month: u32, day: u32) -> bool {
    year > 0 && month >= 1 && month <= 12 && day >= 1 && day <= days_in_month(year, month)
}

fn day_of_year(month: u32, day: u32) -> Option<i64> {
    let m_i64 = i64::from(month);
    let shifted_month = if month > 2 { m_i64.checked_sub(3)? } else { m_i64.checked_add(9)? };
    shifted_month
        .checked_mul(153)?
        .checked_add(2)?
        .div_euclid(5)
        .checked_add(i64::from(day))?
        .checked_sub(1)
}

fn days_from_adjusted_year(adjusted_year: i64, doy: i64) -> Option<i64> {
    let era = adjusted_year.div_euclid(400);
    let yoe = adjusted_year.rem_euclid(400);
    let doe = yoe
        .checked_mul(365)?
        .checked_add(yoe.div_euclid(4))?
        .checked_sub(yoe.div_euclid(100))?
        .checked_add(doy)?;
    era.checked_mul(146_097)?.checked_add(doe)?.checked_sub(719_468)
}

const fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

const fn is_leap_year(year: i64) -> bool {
    (year.rem_euclid(4) == 0 && year.rem_euclid(100) != 0) || year.rem_euclid(400) == 0
}
