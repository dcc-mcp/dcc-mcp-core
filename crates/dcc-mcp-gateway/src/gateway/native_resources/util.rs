//! Shared parsing helpers for `gateway://*` URIs.

use std::borrow::Cow;
use std::collections::HashMap;

/// Decode RFC 3986 percent-encoded bytes (e.g. `%20` -> ` `) without treating
/// `+` as space. Returns the original slice untouched when no `%` is present
/// or when decoded bytes are not valid UTF-8.
pub fn percent_decode(input: &str) -> Cow<'_, str> {
    if !input.as_bytes().contains(&b'%') {
        return Cow::Borrowed(input);
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    match String::from_utf8(out) {
        Ok(decoded) => Cow::Owned(decoded),
        Err(_) => Cow::Borrowed(input),
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Parse a URI query string into a flat `key → value` map.
///
/// `key` (no `=`) is treated as `key=true` for compatibility with bare
/// flag-style query parameters. Query values are percent-decoded per RFC 6570 /
/// RFC 3986 so expanded template values (e.g. `maya%20rigging`) round-trip.
///
/// Unknown parameters are *not* filtered here — callers decide what to do
/// with them (typically: ignore for forward compatibility).
pub fn parse_query(query: &str) -> HashMap<&str, Cow<'_, str>> {
    let mut out = HashMap::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, "true"));
        out.insert(k, percent_decode(v));
    }
    out
}

/// Liberal boolean parser used across `gateway://*` query params.
///
/// Accepts `true`/`1`/`yes`/`on` and their inverses, all case-insensitively.
/// Returns `None` (rather than a default) so callers can preserve their own
/// default for unrecognised values.
pub fn parse_bool(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Split a URI into `(path, query)` where `query` is `None` when no `?` is
/// present. Both halves are returned as borrowed slices of the input.
pub fn split_uri(uri: &str) -> (&str, Option<&str>) {
    match uri.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (uri, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_query_handles_empty() {
        assert!(parse_query("").is_empty());
    }

    #[test]
    fn parse_query_handles_bare_flag() {
        let m = parse_query("verbose");
        assert_eq!(m.get("verbose").map(Cow::as_ref), Some("true"));
    }

    #[test]
    fn parse_query_handles_pairs() {
        let m = parse_query("a=1&b=2");
        assert_eq!(m.get("a").map(Cow::as_ref), Some("1"));
        assert_eq!(m.get("b").map(Cow::as_ref), Some("2"));
    }

    #[test]
    fn parse_query_decodes_percent_encoded_values() {
        let m = parse_query("query=maya%20rigging&raw=a+b&bad=%ZZ&utf8=%E4%B8%AD%E6%96%87");
        assert_eq!(m.get("query").map(Cow::as_ref), Some("maya rigging"));
        assert_eq!(m.get("raw").map(Cow::as_ref), Some("a+b"));
        assert_eq!(m.get("bad").map(Cow::as_ref), Some("%ZZ"));
        assert_eq!(m.get("utf8").map(Cow::as_ref), Some("中文"));
    }

    #[test]
    fn parse_bool_accepts_truthy() {
        for s in ["true", "TRUE", "1", "yes", "ON"] {
            assert_eq!(parse_bool(s), Some(true), "parsing {s}");
        }
    }

    #[test]
    fn parse_bool_accepts_falsy() {
        for s in ["false", "FALSE", "0", "no", "OFF"] {
            assert_eq!(parse_bool(s), Some(false), "parsing {s}");
        }
    }

    #[test]
    fn parse_bool_rejects_unknown() {
        for s in ["maybe", "", "2"] {
            assert_eq!(parse_bool(s), None, "parsing {s}");
        }
    }

    #[test]
    fn split_uri_handles_no_query() {
        assert_eq!(split_uri("foo"), ("foo", None));
    }

    #[test]
    fn split_uri_handles_query() {
        assert_eq!(split_uri("foo?bar=1"), ("foo", Some("bar=1")));
    }
}
