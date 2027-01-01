//! Minimal zero-dependency 5-field cron schedule matcher (`min hour dom month dow`).

use chrono::{DateTime, Datelike, Timelike, Utc};

#[derive(Debug, Clone)]
pub struct CronSchedule {
    minute: FieldMatcher,
    hour: FieldMatcher,
    dom: FieldMatcher,
    month: FieldMatcher,
    dow: FieldMatcher,
}

#[derive(Debug, Clone)]
enum FieldMatcher {
    Any,
    Step(u32),
    Values(Vec<u32>),
}

impl FieldMatcher {
    fn parse(raw: &str, min: u32, max: u32) -> Result<Self, String> {
        let s = raw.trim();
        if s == "*" {
            return Ok(Self::Any);
        }
        if let Some(step_str) = s.strip_prefix("*/") {
            let step: u32 = step_str
                .parse()
                .map_err(|_| format!("invalid cron step: {s}"))?;
            if step == 0 || step > max {
                return Err(format!("cron step out of range: {s}"));
            }
            return Ok(Self::Step(step));
        }
        let mut vals = Vec::new();
        for part in s.split(',') {
            let v: u32 = part
                .trim()
                .parse()
                .map_err(|_| format!("invalid cron value: {part}"))?;
            if v < min || v > max {
                return Err(format!("cron value {v} out of range [{min}..={max}]"));
            }
            vals.push(v);
        }
        if vals.is_empty() {
            return Err("empty cron field".to_string());
        }
        Ok(Self::Values(vals))
    }

    fn matches(&self, value: u32) -> bool {
        match self {
            Self::Any => true,
            Self::Step(step) => value.is_multiple_of(*step),
            Self::Values(vals) => vals.contains(&value),
        }
    }
}

impl CronSchedule {
    pub fn parse(expr: &str) -> Result<Self, String> {
        let parts: Vec<&str> = expr.split_whitespace().collect();
        if parts.len() != 5 {
            return Err(format!("expected 5 cron fields, got {}", parts.len()));
        }
        Ok(Self {
            minute: FieldMatcher::parse(parts[0], 0, 59)?,
            hour: FieldMatcher::parse(parts[1], 0, 23)?,
            dom: FieldMatcher::parse(parts[2], 1, 31)?,
            month: FieldMatcher::parse(parts[3], 1, 12)?,
            dow: FieldMatcher::parse(parts[4], 0, 6)?,
        })
    }

    pub fn matches(&self, dt: DateTime<Utc>) -> bool {
        self.minute.matches(dt.minute())
            && self.hour.matches(dt.hour())
            && self.dom.matches(dt.day())
            && self.month.matches(dt.month())
            && self.dow.matches(dt.weekday().num_days_from_sunday())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn matches_every_15_minutes_and_daily_schedules() {
        let every_15 = CronSchedule::parse("*/15 * * * *").unwrap();
        assert!(every_15.matches(Utc.with_ymd_and_hms(2026, 12, 31, 10, 30, 0).unwrap()));
        assert!(!every_15.matches(Utc.with_ymd_and_hms(2026, 12, 31, 10, 31, 0).unwrap()));

        let daily_1am = CronSchedule::parse("0 1 * * *").unwrap();
        assert!(daily_1am.matches(Utc.with_ymd_and_hms(2026, 12, 31, 1, 0, 0).unwrap()));
        assert!(!daily_1am.matches(Utc.with_ymd_and_hms(2026, 12, 31, 2, 0, 0).unwrap()));
    }
}
