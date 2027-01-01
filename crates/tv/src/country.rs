//! Which country a channel is for, as far as its provider says.

use crate::playlist::Channel;

/// ISO 3166 codes that providers put before a name. Norfolk Island and Tuvalu are left out: "NF:" is
/// Netflix and "TV:" is television.
const CODES: &str = "AD AE AF AG AI AL AM AO AR AT AU AW AZ BA BB BD BE BF BG BH BI BJ BM BN BO BR BS BT BW BY BZ CA CD \
CF CG CH CI CK CL CM CN CO CR CU CV CW CY CZ DE DJ DK DM DO DZ EC EE EG ER ES ET FI FJ FO FR GA GB GD GE GF GH GI GL \
GM GN GP GQ GR GT GW GY HK HN HR HT HU ID IE IL IN IQ IR IS IT JE JM JO JP KE KG KH KM KN KR KW KY KZ LA LB LC LI LK \
LR LS LT LU LV LY MA MC MD ME MG MK ML MM MN MO MQ MR MT MU MV MW MX MY MZ NA NC NE NG NI NL NO NP NZ OM PA PE PF PG \
PH PK PL PR PS PT PY QA RE RO RS RU RW SA SB SC SD SE SG SI SK SL SM SN SO SR SS ST SV SY SZ TD TG TH TJ TL TM TN TO \
TR TT TW TZ UA UG US UY UZ VA VC VE VN VU WS XK YE ZA ZM ZW";

/// The ISO code in capitals: from the name (`AU: Nine`), its groups (`UK| Sport`, a flag), or its
/// station in the guide (`nine.au`).
pub fn country(channel: &Channel) -> Option<String> {
    let groups = channel.groups.iter().map(String::as_str);
    std::iter::once(channel.name.as_str())
        .chain(groups)
        .find_map(named)
        .or_else(|| code(&channel.guide_id.as_ref()?.rsplit_once('.')?.1.to_uppercase()))
}

/// The same for one text alone: the name of a group.
pub fn named(text: &str) -> Option<String> {
    before(text).or_else(|| flag(text))
}

fn before(text: &str) -> Option<String> {
    let text = text.trim();
    let inside = text.strip_prefix(['[', '(']).and_then(|t| t.split_once([']', ')']));
    code(inside.or_else(|| text.split_once([':', '|']))?.0.trim())
}

fn code(text: &str) -> Option<String> {
    let text = match text {
        "UK" => "GB",
        "USA" => "US",
        other => other,
    };
    CODES.split(' ').find(|c| *c == text).map(str::to_owned)
}

/// A flag is two letters of a kind of their own.
fn flag(text: &str) -> Option<String> {
    let letter = |c: char| {
        let at = (c as u32).checked_sub(0x1f1e6).filter(|&n| n < 26)?;
        char::from_u32('A' as u32 + at)
    };
    let mut letters = text.chars().skip_while(|&c| letter(c).is_none()).map_while(letter);
    code(&String::from_iter([letters.next()?, letters.next()?]))
}

#[cfg(test)]
mod tests {
    use crate::playlist::parse;

    #[test]
    fn a_channel_says_where_it_is_from() {
        for (id, group, name, country) in [
            ("", "", "AU: Nine", Some("AU")),
            ("", "UK| Sport", "Main Event", Some("GB")),
            ("", "🇨🇦 TV Guide", "Sport 1", Some("CA")),
            ("nine.au", "Sport", "Nine", Some("AU")),
            ("dummy-1", "Sport", "NF: Live", None),
            ("", "", "Sky: Arts", None),
        ] {
            let list = parse(&format!("#EXTINF:-1 tvg-id=\"{id}\" group-title=\"{group}\",{name}\nhttp://h.example/1"));
            assert_eq!(super::country(&list.channels[0]).as_deref(), country, "{name}");
        }
    }
}
