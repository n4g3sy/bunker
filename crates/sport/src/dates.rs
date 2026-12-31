//! Dates in the names of event channels: `| 2026-12-20 | 12:45 (GMT)`, `Sun 06 Dec 10:00 EST`.
//! Their time zones vary or are missing, so only the day is read.

use jiff::civil::Date;

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const LONG: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Day {
    year: Option<i16>,
    month: i8,
    day: i8,
}

impl Day {
    pub fn within(self, first: Date, last: Date) -> bool {
        let years = match self.year {
            Some(year) => year..=year,
            None => first.year()..=last.year(),
        };
        years.into_iter().any(|y| Date::new(y, self.month, self.day).is_ok_and(|d| (first..=last).contains(&d)))
    }
}

pub(crate) fn days(name: &str) -> Vec<Day> {
    // Most names have none: do not cut them up.
    if !name.bytes().any(|b| b.is_ascii_digit()) {
        return Vec::new();
    }
    let parts: Vec<String> =
        name.split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty()).map(str::to_lowercase).collect();
    let mut found = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let next = |n: usize| parts.get(i + n).map_or("", String::as_str);
        if part.len() == 4
            && let Some(year @ 2000..=2100) = part.parse::<i16>().ok()
            && let (Some(month), Some(day)) = (short(next(1)), short(next(2)))
        {
            found.push(Day { year: Some(year), month, day });
        } else if let Some(month) = month(part) {
            let before = i.checked_sub(1).and_then(|b| short(&parts[b]));
            found.extend(before.or_else(|| short(next(1))).map(|day| Day { year: None, month, day }));
        }
    }
    found.retain(|d| Date::new(d.year.unwrap_or(2028), d.month, d.day).is_ok());
    found
}

fn short(text: &str) -> Option<i8> {
    let text = text.strip_suffix("st").or(text.strip_suffix("nd")).or(text.strip_suffix("th")).unwrap_or(text);
    (text.len() <= 2).then(|| text.parse().ok()).flatten()
}

fn month(text: &str) -> Option<i8> {
    let text = if text == "sept" { "sep" } else { text };
    let at = MONTHS.iter().position(|m| *m == text).or_else(|| LONG.iter().position(|m| *m == text))?;
    i8::try_from(at + 1).ok()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn days_are_read_the_way_providers_write_them() {
        let around = (date(2026, 12, 20), date(2026, 12, 21));
        for (name, fits) in [
            ("Next | A vs B | Division 1 | 2026-12-20 | 12:45 (GMT)", Some(true)),
            ("(Fanatiz 057) | A vs B (2027-01-30 14:45:05)", Some(false)),
            ("A VS. B | Sun 20 Dec 10:00 EST (US)", Some(true)),
            ("A VS. B | December 21st", Some(true)),
            ("ENDED | A VS. B | Sun 06 Dec 10:00 EST", Some(false)),
            ("NBA 12: A vs B", None),
            ("Beach 2026 31 99", None),
        ] {
            let days = days(name);
            let found = (!days.is_empty()).then(|| days.iter().any(|d| d.within(around.0, around.1)));
            assert_eq!(found, fits, "{name}");
        }
    }
}
