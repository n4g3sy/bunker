//! Text as it is searched and as it is shown.

/// Lower case, without accents, so that `Mononoké` answers to `mononoke`.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'ç' | 'ć' | 'č' => out.push('c'),
            'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => out.push('e'),
            'ì'..='ï' | 'ī' | 'į' => out.push('i'),
            'ñ' | 'ń' | 'ň' => out.push('n'),
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => out.push('o'),
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'š' | 'ś' => out.push('s'),
            'ž' | 'ź' | 'ż' => out.push('z'),
            'ł' => out.push('l'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            'ß' => out.push_str("ss"),
            '’' => out.push('\''),
            // Combining marks, for text that comes decomposed.
            '\u{300}'..='\u{36f}' => {}
            _ => out.push(c),
        }
    }
    out
}

/// `2:42`, or `1:12:05` past an hour.
pub fn clock(seconds: f32) -> String {
    let s = seconds.max(0.) as u32;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// `53 min`, or `1 h 33`.
pub fn length(minutes: f32) -> String {
    match minutes.round().max(0.) as u32 {
        m if m < 60 => format!("{m} min"),
        m => format!("{} h {:02}", m / 60, m % 60),
    }
}

/// Genres as they are kept, and in French. A server gives both languages, according to where a title was described.
const GENRES: [(&str, &str); 26] = [
    ("Action", "Action"),
    ("Adventure", "Aventure"),
    ("Animation", "Animation"),
    ("Anime", "Anime"),
    ("Biography", "Biographie"),
    ("Children", "Jeunesse"),
    ("Comedy", "Comédie"),
    ("Crime", "Crime"),
    ("Documentary", "Documentaire"),
    ("Drama", "Drame"),
    ("Family", "Familial"),
    ("Fantasy", "Fantastique"),
    ("History", "Histoire"),
    ("Horror", "Horreur"),
    ("Music", "Musique"),
    ("Mystery", "Mystère"),
    ("News", "Actualités"),
    ("Politics", "Politique"),
    ("Reality", "Téléréalité"),
    ("Romance", "Romance"),
    ("Science Fiction", "Science-fiction"),
    ("Soap", "Feuilleton"),
    ("Sport", "Sport"),
    ("Thriller", "Thriller"),
    ("War", "Guerre"),
    ("Western", "Western"),
];

/// Genres under one name each, whatever the language they came in. Formats, such as mini-series, are not genres.
pub fn genres<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for name in names.flat_map(|name| name.split(" & ")).map(str::trim) {
        let folded = fold(name).replace('-', " ");
        let name = match folded.as_str() {
            "" | "mini series" | "miniseries" => continue,
            "sci fi" => "Science Fiction",
            "suspense" => "Thriller",
            "kids" | "enfants" => "Children",
            _ => GENRES
                .iter()
                .find(|(en, fr)| fold(en) == folded || fold(fr).replace('-', " ") == folded)
                .map_or(name, |(en, _)| en),
        };
        if !found.iter().any(|f| f == name) {
            found.push(name.to_owned());
        }
    }
    found
}

/// The French name of a genre from [`genres`].
pub fn genre_in_french(name: &str) -> &str {
    GENRES.iter().find(|(en, _)| *en == name).map_or(name, |(_, fr)| fr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genres_have_one_name() {
        let all = ["Drame", "Drama", "Science-Fiction & Fantastique", "Sci-Fi", "Mini-Series", "Kaiju"];
        assert_eq!(genres(all.into_iter()), ["Drama", "Science Fiction", "Fantasy", "Kaiju"]);
        assert_eq!(genre_in_french("Science Fiction"), "Science-fiction");
    }

    #[test]
    fn search_ignores_case_and_accents() {
        assert_eq!(fold("Princesse Mononoké"), "princesse mononoke");
        assert_eq!(fold("L’Œuvre"), "l'oeuvre");
        assert_eq!(fold("e\u{301}te\u{301}"), "ete");
    }

    #[test]
    fn times() {
        assert_eq!((clock(162.9), clock(4325.)), ("2:42".into(), "1:12:05".into()));
        assert_eq!((length(9.5), length(93.), length(59.6)), ("10 min".into(), "1 h 33".into(), "1 h 00".into()));
    }
}
