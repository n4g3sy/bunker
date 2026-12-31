//! The two languages of the app. Both texts sit side by side where they are used: none can be forgotten.

use std::sync::atomic::{AtomicBool, Ordering};

static FRENCH: AtomicBool = AtomicBool::new(true);

pub fn set_french(french: bool) {
    FRENCH.store(french, Ordering::Relaxed);
}

pub fn french() -> bool {
    FRENCH.load(Ordering::Relaxed)
}

/// French when the session is, English otherwise.
pub fn from_environment() {
    let lang = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|v| !v.is_empty()));
    set_french(lang.is_some_and(|l| l.starts_with("fr")));
}

/// `tr("Films", "Movies")`.
pub fn tr<'a>(fr: &'a str, en: &'a str) -> &'a str {
    if french() { fr } else { en }
}

/// A length, as `1 h 33` or `1h 33m`.
pub fn length(minutes: f32) -> String {
    if french() {
        return library::text::length(minutes);
    }
    match minutes.round().max(0.) as u32 {
        m if m < 60 => format!("{m} min"),
        m => format!("{}h {:02}m", m / 60, m % 60),
    }
}

pub fn count(n: usize, one: (&str, &str), many: (&str, &str)) -> String {
    let (fr, en) = if n < 2 { one } else { many };
    // French counts zero as singular, English as plural.
    let en = if n == 0 { many.1 } else { en };
    format!("{n} {}", tr(fr, en))
}
