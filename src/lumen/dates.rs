use chrono::{Datelike, Duration, Months, NaiveDate, TimeZone, Utc, Weekday};
use regex::Regex;
use std::sync::OnceLock;

pub const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub const DAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

fn date_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").expect("valid date regex"))
}

fn week_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(\d{4})-W(\d{2})$").expect("valid week regex"))
}

pub fn is_valid_date_string(date_string: &str) -> bool {
    if !date_regex().is_match(date_string) {
        return false;
    }
    NaiveDate::parse_from_str(date_string, "%Y-%m-%d").is_ok()
}

pub fn is_valid_week_string(week_string: &str) -> bool {
    let Some(caps) = week_regex().captures(week_string) else {
        return false;
    };
    let Ok(year) = caps[1].parse::<i32>() else {
        return false;
    };
    let Ok(week) = caps[2].parse::<u32>() else {
        return false;
    };
    if !(1..=53).contains(&week) {
        return false;
    }
    NaiveDate::from_isoywd_opt(year, week, Weekday::Mon).is_some()
}

pub fn is_valid_unix_timestamp(value: &str) -> bool {
    if value.is_empty() || !value.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let Ok(timestamp) = value.parse::<i64>() else {
        return false;
    };
    if timestamp <= 0 {
        return false;
    }
    // JS `new Date(timestamp)` accepts up to ±8.64e15 ms
    timestamp <= 8_640_000_000_000_000
}

pub fn to_date_string(date: NaiveDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

pub fn to_week_string(date: NaiveDate) -> String {
    let iso = date.iso_week();
    format!("{:04}-W{:02}", iso.year(), iso.week())
}

pub fn today_utc() -> NaiveDate {
    Utc::now().date_naive()
}

pub fn format_date(
    date_string: &str,
    exclude_day_of_week: bool,
    always_include_year: bool,
) -> String {
    format_date_with_reference(
        date_string,
        exclude_day_of_week,
        always_include_year,
        today_utc(),
    )
}

pub fn format_date_with_reference(
    date_string: &str,
    exclude_day_of_week: bool,
    always_include_year: bool,
    reference_date: NaiveDate,
) -> String {
    let Ok(date) = NaiveDate::parse_from_str(date_string, "%Y-%m-%d") else {
        return date_string.to_string();
    };
    let month_short = &MONTH_NAMES[(date.month() - 1) as usize][..3];
    let day = date.day();
    let mut formatted = format!("{month_short} {day}");

    if !exclude_day_of_week {
        let day_idx = date.weekday().num_days_from_sunday() as usize;
        let day_name_short = &DAY_NAMES[day_idx][..3];
        formatted = format!("{day_name_short}, {formatted}");
    }

    if always_include_year || date.year() != reference_date.year() {
        formatted = format!("{formatted}, {}", date.year());
    }

    formatted
}

pub fn format_date_distance(date_string: &str, reference_date: Option<NaiveDate>) -> String {
    let now = reference_date.unwrap_or_else(today_utc);
    let Ok(then) = NaiveDate::parse_from_str(date_string, "%Y-%m-%d") else {
        return date_string.to_string();
    };
    let diff_days = (then - now).num_days();
    match diff_days {
        0 => "Today".to_string(),
        1 => "Tomorrow".to_string(),
        -1 => "Yesterday".to_string(),
        d if d < 0 => format!("{} days ago", d.abs()),
        d => format!("In {d} days"),
    }
}

pub fn format_week(week_string: &str) -> Result<String, String> {
    let Some(caps) = week_regex().captures(week_string) else {
        return Err(format!("Invalid week string: {week_string}"));
    };
    let year = &caps[1];
    let week: u32 = caps[2]
        .parse()
        .map_err(|_| format!("Invalid week string: {week_string}"))?;
    Ok(format!("Week {week} ({year})"))
}

pub fn format_week_distance(week_string: &str, reference_date: Option<NaiveDate>) -> String {
    let now = reference_date.unwrap_or_else(today_utc);
    let Some(caps) = week_regex().captures(week_string) else {
        return week_string.to_string();
    };
    let (Ok(year), Ok(week)) = (caps[1].parse::<i32>(), caps[2].parse::<u32>()) else {
        return week_string.to_string();
    };
    let Some(then_monday) = NaiveDate::from_isoywd_opt(year, week, Weekday::Mon) else {
        return week_string.to_string();
    };
    let now_iso = now.iso_week();
    let Some(now_monday) = NaiveDate::from_isoywd_opt(now_iso.year(), now_iso.week(), Weekday::Mon)
    else {
        return week_string.to_string();
    };
    let diff_weeks = (then_monday - now_monday).num_days() / 7;
    match diff_weeks {
        0 => "This week".to_string(),
        1 => "Next week".to_string(),
        -1 => "Last week".to_string(),
        w if w < 0 => format!("{} weeks ago", w.abs()),
        w => format!("In {w} weeks"),
    }
}

pub fn get_next_birthday(birthday: NaiveDate, reference_date: Option<NaiveDate>) -> NaiveDate {
    let today = reference_date.unwrap_or_else(today_utc);
    let current_year = today.year();
    let month = birthday.month();
    let day = birthday.day();

    let next_this_year = NaiveDate::from_ymd_opt(current_year, month, day)
        .or_else(|| NaiveDate::from_ymd_opt(current_year, 3, 1))
        .unwrap_or(today);

    if next_this_year < today {
        NaiveDate::from_ymd_opt(current_year + 1, month, day)
            .or_else(|| NaiveDate::from_ymd_opt(current_year + 1, 3, 1))
            .unwrap_or(next_this_year)
    } else {
        next_this_year
    }
}

pub fn resolve_relative_date(value: &str, reference_date: Option<NaiveDate>) -> String {
    let now = reference_date.unwrap_or_else(today_utc);
    let trimmed = value.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "today" => to_date_string(now),
        "tomorrow" => to_date_string(now + Duration::days(1)),
        "yesterday" => to_date_string(now - Duration::days(1)),
        "this week" => to_week_string(now),
        "next week" => to_week_string(now + Duration::weeks(1)),
        "last week" => to_week_string(now - Duration::weeks(1)),
        _ => trimmed.to_string(),
    }
}

fn parse_weekday(s: &str) -> Option<Weekday> {
    match s.to_ascii_lowercase().as_str() {
        "mon" | "monday" => Some(Weekday::Mon),
        "tue" | "tues" | "tuesday" => Some(Weekday::Tue),
        "wed" | "wednesday" => Some(Weekday::Wed),
        "thu" | "thur" | "thurs" | "thursday" => Some(Weekday::Thu),
        "fri" | "friday" => Some(Weekday::Fri),
        "sat" | "saturday" => Some(Weekday::Sat),
        "sun" | "sunday" => Some(Weekday::Sun),
        _ => None,
    }
}

fn parse_month(s: &str) -> Option<u32> {
    match s.to_ascii_lowercase().as_str() {
        "jan" | "january" => Some(1),
        "feb" | "february" => Some(2),
        "mar" | "march" => Some(3),
        "apr" | "april" => Some(4),
        "may" => Some(5),
        "jun" | "june" => Some(6),
        "jul" | "july" => Some(7),
        "aug" | "august" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "oct" | "october" => Some(10),
        "nov" | "november" => Some(11),
        "dec" | "december" => Some(12),
        _ => None,
    }
}

pub fn resolve_natural_date(input: &str, reference_date: Option<NaiveDate>) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_valid_date_string(trimmed) {
        return Some(trimmed.to_string());
    }
    let now = reference_date.unwrap_or_else(today_utc);
    let rel = resolve_relative_date(trimmed, Some(now));
    if is_valid_date_string(&rel) {
        return Some(rel);
    }

    let lower = trimmed.to_ascii_lowercase();

    // "in N days/weeks/months/years" or "N days/weeks/months/years from now" or "N days/weeks/months/years ago"
    static REL_OFFSET_RE: OnceLock<Regex> = OnceLock::new();
    let rel_re = REL_OFFSET_RE.get_or_init(|| {
        Regex::new(r"^(?:in\s+)?(\d+)\s+(day|days|week|weeks|month|months|year|years)(?:\s+(ago|from now))?$")
            .unwrap()
    });
    if let Some(caps) = rel_re.captures(&lower) {
        let n: i64 = caps[1].parse().ok()?;
        let unit = &caps[2];
        let dir = caps.get(3).map(|m| m.as_str());
        let is_ago = dir == Some("ago");
        let is_future = lower.starts_with("in ") || dir == Some("from now");
        if is_ago || is_future {
            let result = match unit {
                "day" | "days" => {
                    if is_ago {
                        now - Duration::days(n)
                    } else {
                        now + Duration::days(n)
                    }
                }
                "week" | "weeks" => {
                    if is_ago {
                        now - Duration::weeks(n)
                    } else {
                        now + Duration::weeks(n)
                    }
                }
                "month" | "months" => {
                    let m = Months::new(n as u32);
                    if is_ago {
                        now.checked_sub_months(m)?
                    } else {
                        now.checked_add_months(m)?
                    }
                }
                "year" | "years" => {
                    let m = Months::new((n * 12) as u32);
                    if is_ago {
                        now.checked_sub_months(m)?
                    } else {
                        now.checked_add_months(m)?
                    }
                }
                _ => return None,
            };
            return Some(to_date_string(result));
        }
    }

    // "[next|last|this] <weekday>"
    let parts: Vec<&str> = lower.split_whitespace().collect();
    if parts.len() == 1 {
        if let Some(wd) = parse_weekday(parts[0]) {
            let current = now.weekday().num_days_from_monday() as i64;
            let target = wd.num_days_from_monday() as i64;
            let mut diff = target - current;
            if diff <= 0 {
                diff += 7;
            }
            return Some(to_date_string(now + Duration::days(diff)));
        }
    } else if parts.len() == 2 {
        if let Some(wd) = parse_weekday(parts[1]) {
            let current = now.weekday().num_days_from_monday() as i64;
            let target = wd.num_days_from_monday() as i64;
            match parts[0] {
                "next" => {
                    let mut diff = target - current;
                    if diff <= 0 {
                        diff += 7;
                    }
                    return Some(to_date_string(now + Duration::days(diff)));
                }
                "last" => {
                    let mut diff = target - current;
                    if diff >= 0 {
                        diff -= 7;
                    }
                    return Some(to_date_string(now + Duration::days(diff)));
                }
                "this" => {
                    let diff = target - current;
                    return Some(to_date_string(now + Duration::days(diff)));
                }
                _ => {}
            }
        }
    }

    // "Month DD, YYYY" / "Month DD YYYY" / "Month DD"
    static MONTH_DAY_RE: OnceLock<Regex> = OnceLock::new();
    let md_re = MONTH_DAY_RE.get_or_init(|| {
        Regex::new(r"^([a-zA-Z]+)\s+(\d{1,2})(?:st|nd|rd|th)?(?:,?\s+(\d{4}))?$").unwrap()
    });
    if let Some(caps) = md_re.captures(trimmed) {
        if let Some(month) = parse_month(&caps[1]) {
            let day: u32 = caps[2].parse().ok()?;
            let year: i32 = caps
                .get(3)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or_else(|| now.year());
            return NaiveDate::from_ymd_opt(year, month, day).map(to_date_string);
        }
    }

    // "DD Month YYYY" / "DD Month"
    static DAY_MONTH_RE: OnceLock<Regex> = OnceLock::new();
    let dm_re = DAY_MONTH_RE.get_or_init(|| {
        Regex::new(r"^(\d{1,2})(?:st|nd|rd|th)?\s+([a-zA-Z]+)(?:,?\s+(\d{4}))?$").unwrap()
    });
    if let Some(caps) = dm_re.captures(trimmed) {
        if let Some(month) = parse_month(&caps[2]) {
            let day: u32 = caps[1].parse().ok()?;
            let year: i32 = caps
                .get(3)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or_else(|| now.year());
            return NaiveDate::from_ymd_opt(year, month, day).map(to_date_string);
        }
    }

    // "MM/DD/YYYY" or "YYYY/MM/DD"
    if let Ok(d) = NaiveDate::parse_from_str(trimmed, "%m/%d/%Y") {
        return Some(to_date_string(d));
    }
    if let Ok(d) = NaiveDate::parse_from_str(trimmed, "%Y/%m/%d") {
        return Some(to_date_string(d));
    }

    // ISO datetime prefix
    if trimmed.len() >= 10 && is_valid_date_string(&trimmed[..10]) {
        return Some(trimmed[..10].to_string());
    }

    None
}

pub fn resolve_natural_week(input: &str, reference_date: Option<NaiveDate>) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_valid_week_string(trimmed) {
        return Some(trimmed.to_string());
    }
    let now = reference_date.unwrap_or_else(today_utc);
    let rel = resolve_relative_date(trimmed, Some(now));
    if is_valid_week_string(&rel) {
        return Some(rel);
    }
    if is_valid_date_string(trimmed) {
        let d = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").ok()?;
        return Some(to_week_string(d));
    }
    let date_str = resolve_natural_date(trimmed, Some(now))?;
    let d = NaiveDate::parse_from_str(&date_str, "%Y-%m-%d").ok()?;
    Some(to_week_string(d))
}

pub fn parse_timestamp_ms(val: &str) -> Option<i64> {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(val) {
        return Some(dt.timestamp_millis());
    }
    if let Ok(d) = NaiveDate::parse_from_str(val, "%Y-%m-%d") {
        return Some(Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0)?).timestamp_millis());
    }
    None
}
