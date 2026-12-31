//! Names of channels and programmes, cut into words that can be compared.

/// What providers add to a name that says nothing about which channel it is.
const NOISE: &[&str] = &[
    "hd", "fhd", "uhd", "sd", "4k", "8k", "hevc", "h264", "h265", "hdr", "raw", "50fps", "60fps",
    "backup", "vip",
];

/// Lowercase words, without punctuation or accents of the common Latin letters.
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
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
    let name = strip_country(name);
    words(name)
        .into_iter()
        .filter(|w| !NOISE.contains(&w.as_str()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `AU: Nine`, `UK | Sky` and `[US] ESPN` lose their prefix. `Sky: Arts` keeps it.
fn strip_country(name: &str) -> &str {
    let name = name.trim();
    let is_code = |s: &str| (2..=3).contains(&s.len()) && s.chars().all(|c| c.is_ascii_uppercase());
    if let Some((code, rest)) = name
        .strip_prefix(['[', '('])
        .and_then(|n| n.split_once([']', ')']))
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
        ] {
            assert_eq!(channel_key(name), key, "{name}");
        }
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
