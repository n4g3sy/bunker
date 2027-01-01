//! Names of channels and programmes, cut into words that can be compared.

/// What providers add to a name that says nothing about which channel it is.
const NOISE: &[&str] = &[
    "hd", "fhd", "uhd", "sd", "4k", "8k", "hevc", "h264", "h265", "hdr", "raw", "25fps", "30fps", "50fps", "60fps",
    "720p", "1080p", "2160p", "3840p", "backup", "bk", "vip",
];

/// Providers write their tags in raised letters: `Sky Arts ᴿᴬᵂ`. Each row is read as the one below it.
const RAISED: [&str; 2] = [
    "ᴬᴮᴰᴱᴳᴴᴵᴶᴷᴸᴹᴺᴼᴾᴿᵀᵁⱽᵂᵃᵇᶜᵈᵉᶠᵍʰⁱᶦʲᵏˡᵐⁿᵒᵖʳˢᵗᵘᵛʷˣʸᶻ⁰¹²³⁴⁵⁶⁷⁸⁹",
    "abdeghijklmnoprtuvwabcdefghiijklmnoprstuvwxyz0123456789",
];

fn lowered(c: char) -> Option<char> {
    let at = RAISED[0].chars().position(|r| r == c)?;
    RAISED[1].chars().nth(at)
}

/// Lowercase words, without punctuation or accents of the common Latin letters.
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut raised = false;
    for c in text.chars().flat_map(char::to_lowercase) {
        let low = if c.is_ascii() { None } else { lowered(c) };
        // "Skyᴴᴰ" is two words.
        if low.is_some() != raised && !word.is_empty() && (low.is_some() || c.is_alphanumeric()) {
            out.push(std::mem::take(&mut word));
        }
        raised = low.is_some();
        let c = low.unwrap_or(c);
        match plain(c) {
            Some(s) => word.push_str(s),
            None if c.is_alphanumeric() || c == '+' => word.push(c),
            // An apostrophe joins: "Rabbitoh's" is one word.
            None if matches!(c, '\'' | '\u{2019}') => {}
            // A combining accent belongs to the letter before it.
            None if ('\u{300}'..='\u{36f}').contains(&c) => {}
            None if !word.is_empty() => out.push(std::mem::take(&mut word)),
            None => {}
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

fn plain(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => "a",
        'ç' => "c",
        'è' | 'é' | 'ê' | 'ë' => "e",
        'ì' | 'í' | 'î' | 'ï' => "i",
        'ñ' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => "o",
        'ù' | 'ú' | 'û' | 'ü' => "u",
        'ß' => "ss",
        'æ' => "ae",
        _ => return None,
    })
}

/// The name of a channel without its country prefix, its quality or its "backup" mark.
/// Empty when nothing else was in the name.
pub fn channel_key(name: &str) -> String {
    words(strip_letter(strip_country(name)))
        .into_iter()
        .filter(|w| !NOISE.contains(&w.as_str()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The words of a name without its quality: `UK | Sport HD` and `UK | Sport FHD` have the same.
pub fn without_quality(name: &str) -> String {
    words(name).into_iter().filter(|w| !NOISE.contains(&w.as_str())).collect::<Vec<_>>().join(" ")
}

/// What a name says of its picture, from the worst to the best.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quality {
    Sd,
    /// It says nothing.
    Unsaid,
    Hd,
    FullHd,
    UltraHd,
}

impl Quality {
    pub fn of(name: &str) -> Self {
        let one = |word: &String| match word.as_str() {
            "4k" | "8k" | "uhd" | "2160p" | "3840p" => Some(Self::UltraHd),
            "fhd" | "1080p" => Some(Self::FullHd),
            "hd" | "720p" => Some(Self::Hd),
            "sd" => Some(Self::Sd),
            _ => None,
        };
        words(name).iter().filter_map(one).max().unwrap_or(Self::Unsaid)
    }

    pub fn name(self) -> Option<&'static str> {
        match self {
            Self::Sd => Some("SD"),
            Self::Unsaid => None,
            Self::Hd => Some("HD"),
            Self::FullHd => Some("FHD"),
            Self::UltraHd => Some("4K"),
        }
    }
}

/// Whether a name says that it stands in for another.
pub fn is_backup(name: &str) -> bool {
    words(name).iter().any(|w| matches!(w.as_str(), "backup" | "bk"))
}

/// `AU: Nine`, `UK | Sky` and `[US] ESPN` lose their prefix. `Sky: Arts` keeps it.
fn strip_country(name: &str) -> &str {
    let name = name.trim();
    let is_code = |s: &str| (2..=3).contains(&s.len()) && s.chars().all(|c| c.is_ascii_uppercase());
    if let Some((code, rest)) = name.strip_prefix(['[', '(']).and_then(|n| n.split_once([']', ')']))
        && is_code(code.trim())
        && !rest.trim().is_empty()
    {
        return rest.trim();
    }
    match name.split_once([':', '|']) {
        Some((code, rest)) if is_code(code.trim()) && !rest.trim().is_empty() => rest.trim(),
        _ => name,
    }
}

/// Providers tell the copies of a channel apart with a letter: `Sky Arts (B)`.
fn strip_letter(name: &str) -> &str {
    let cut = name.rfind('(').filter(|&at| at > 0);
    match cut.map(|at| (&name[..at], name[at + 1..].split_once(')'))) {
        Some((before, Some((letter, after))))
            if letter.len() == 1
                && letter.chars().all(|c| c.is_ascii_uppercase())
                && words(after).iter().all(|w| NOISE.contains(&w.as_str())) =>
        {
            before
        }
        _ => name,
    }
}

/// Whether `needle` appears in `hay`, word for word and in order. "Heat" is not in "Heathrow".
pub fn contains(hay: &[String], needle: &[String]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_names_lose_what_providers_add() {
        for (name, key) in [
            ("AU: Cricket HD", "cricket"),
            ("UK | Sky Arts FHD", "sky arts"),
            ("[US] ESPN 2", "espn 2"),
            ("Football 4K (backup)", "football"),
            ("Sky: Arts", "sky arts"),
            ("Télé Québec", "tele quebec"),
            ("Channel 7+1", "channel 7+1"),
            ("Sky Arts ᴿᴬᵂ ⁶⁰ᶠᵖˢ", "sky arts"),
            ("Sky Artsᴴᴰ", "sky arts"),
            ("UK: Sky Arts (B) ⱽᴵᴾ", "sky arts"),
            ("Local (North)", "local north"),
        ] {
            assert_eq!(channel_key(name), key, "{name}");
        }
    }

    #[test]
    fn names_say_how_good_they_look() {
        for (name, quality) in
            [("UK: Sky Arts ᶠᴴᴰ", "FHD"), ("Sky Arts 4K HDR", "4K"), ("Sky Arts 720p", "HD"), ("Sky Arts SD", "SD")]
        {
            assert_eq!(Quality::of(name).name(), Some(quality), "{name}");
        }
        assert!(Quality::Hd > Quality::of("Sky Arts") && Quality::of("Sky Arts") > Quality::Sd);
        assert!(is_backup("Sky Arts (backup)") && !is_backup("Back to Back"));
        assert_eq!(without_quality("UK | Sport ᴴᴰ"), without_quality("UK | Sport FHD"));
    }

    #[test]
    fn words_match_whole() {
        let hay = words("Miami Heat @ LA Lakers");
        assert!(contains(&hay, &words("heat")));
        assert!(contains(&hay, &words("LA Lakers")));
        assert!(!contains(&words("Heathrow Live"), &words("heat")));
        assert!(!contains(&hay, &[]));
    }
}
