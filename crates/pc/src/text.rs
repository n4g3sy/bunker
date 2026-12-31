//! Titles as they are compared.

/// Lower case, without accents nor punctuation: `WALL·E`, `Wall-E` and `wall e` are the same title.
pub(crate) fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    for c in text.chars().flat_map(char::to_lowercase) {
        let plain = match c {
            // Marks of text that comes decomposed, and apostrophes: they do not split a word.
            '\u{300}'..='\u{36f}' | '\'' | '’' => continue,
            'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
            'ç' | 'ć' | 'č' => "c",
            'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
            'ì'..='ï' | 'ī' | 'į' => "i",
            'ñ' | 'ń' | 'ň' => "n",
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => "o",
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => "u",
            'ý' | 'ÿ' => "y",
            'š' | 'ś' => "s",
            'ž' | 'ź' | 'ż' => "z",
            'ł' => "l",
            'œ' => "oe",
            'æ' => "ae",
            'ß' => "ss",
            '&' => "and",
            _ if c.is_alphanumeric() => "",
            _ => {
                gap = true;
                continue;
            }
        };
        if gap && !out.is_empty() {
            out.push(' ');
        }
        gap = false;
        if plain.is_empty() {
            out.push(c);
        } else {
            out.push_str(plain);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds() {
        assert_eq!(fold("Amélie"), "amelie");
        assert_eq!(fold("Spider-Man:  No Way Home"), "spider man no way home");
        assert_eq!(fold("Ocean's Eleven"), "oceans eleven");
        assert_eq!(fold("Fast & Furious"), "fast and furious");
    }
}
