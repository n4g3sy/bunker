//! Encoding of option values for mpv's string-list syntax.

use crate::error::{PlayerError, Result};

/// Encode HTTP headers for `http-header-fields`: entries are comma-separated and `\,` is a
/// comma inside a value. Nothing else is escaped, so a value where a backslash would be read as one is refused. (mpv 0.41 silently
/// drops the whole option when it is given in `%len%` form: checked against a real server,
/// which answered 401.)
pub fn encode_header_fields(headers: &[(String, String)]) -> Result<String> {
    let mut items = Vec::with_capacity(headers.len());
    for (name, value) in headers {
        if name.is_empty()
            || name.contains([':', '\r', '\n'])
            || value.contains(['\r', '\n'])
            || value.contains("\\,")
            || value.ends_with('\\')
        {
            return Err(PlayerError::InvalidArgument(format!("invalid HTTP header name or value for {name:?}")));
        }
        let entry = format!("{name}: {value}");
        items.push(entry.replace(',', "\\,"));
    }
    Ok(items.join(","))
}

/// Reject media locations mpv could resolve to something other than the network or a local file:
/// `edl://`, `lavf://`, `fd://`, `memory://`, `ytdl://`, `av://` and the like.
/// Allowed: `http`, `https`, `file` and scheme-less paths.
pub fn check_media_url(url: &str, allow_generated: bool) -> Result<()> {
    let scheme = url.split_once(':').map(|(s, _)| s).filter(|s| {
        s.len() > 1
            && s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    match scheme {
        None => Ok(()),
        Some(s) if allow_generated && s.eq_ignore_ascii_case("av") => Ok(()),
        Some(s) if ["http", "https", "file"].contains(&s.to_ascii_lowercase().as_str()) => Ok(()),
        Some(s) => Err(PlayerError::InvalidArgument(format!("unsupported media scheme {s:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_urls_are_restricted_to_http_and_files() {
        for ok in ["https://h/x.mkv", "HTTP://h/x", "file:///a/b.mkv", "/a/b.mkv", "rel/b.mkv", "a:b.mkv"] {
            assert!(check_media_url(ok, false).is_ok(), "{ok}");
        }
        for bad in [
            "edl://!new_stream;%5%/etc/passwd",
            "lavf://x",
            "fd://3",
            "memory://x",
            "ytdl://x",
            "avdevice://x",
            "edl:%5%x",
            "rtmp://x",
        ] {
            assert!(check_media_url(bad, false).is_err(), "{bad}");
        }
    }

    #[test]
    fn generated_sources_need_opt_in() {
        assert!(check_media_url("av://lavfi:testsrc2", true).is_ok());
        assert!(check_media_url("av://lavfi:testsrc2", false).is_err());
        assert!(check_media_url("edl://x", true).is_err());
    }

    fn h(n: &str, v: &str) -> (String, String) {
        (n.to_owned(), v.to_owned())
    }

    #[test]
    fn escapes_commas_and_nothing_else() {
        let out = encode_header_fields(&[h("X-A", "1,2"), h("X-B", "a\\b")]).unwrap();
        assert_eq!(out, "X-A: 1\\,2,X-B: a\\b");
        assert!(encode_header_fields(&[h("X", "ends with \\")]).is_err(), "it would swallow the next header");
        assert_eq!(encode_header_fields(&[]).unwrap(), "");
    }

    #[test]
    fn rejects_injection() {
        assert!(encode_header_fields(&[h("A", "x\r\nB: y")]).is_err());
        assert!(encode_header_fields(&[h("A:B", "x")]).is_err());
        assert!(encode_header_fields(&[h("", "x")]).is_err());
    }
}
