//! Bounded recovery helpers for JSONL records cut at the reader limit.
//!
//! [`super::file_state::BoundedJsonlReader`] keeps only the first
//! `max_record_bytes` of an oversized line. These helpers walk that prefix and
//! return the object members whose values are complete inside it. They never
//! guess a truncated value: a member is either fully present or omitted.

/// Members of one JSON object found inside a truncated prefix.
#[derive(Debug, Default)]
pub(crate) struct PrefixObject<'a> {
    /// Members whose raw values end inside the prefix, in source order.
    pub complete: Vec<(String, &'a [u8])>,
    /// Key and body (bytes after `{`) of a trailing object member that the
    /// prefix cut off. `None` when the cut hit a non-object value, a key, or
    /// the object closed normally.
    pub truncated_object: Option<(String, &'a [u8])>,
}

impl<'a> PrefixObject<'a> {
    pub fn get(&self, key: &str) -> Option<&'a [u8]> {
        self.complete
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, raw)| *raw)
    }
}

/// Scans a record prefix whose first non-whitespace byte opens an object.
pub(crate) fn scan_record_prefix(prefix: &[u8]) -> Option<PrefixObject<'_>> {
    let body = skip_ws(prefix);
    if body.first() != Some(&b'{') {
        return None;
    }
    Some(scan_object_body(&body[1..]))
}

/// Scans the bytes after an object's opening `{`.
pub(crate) fn scan_object_body(mut body: &[u8]) -> PrefixObject<'_> {
    let mut object = PrefixObject::default();
    loop {
        body = skip_ws(body);
        match body.first() {
            None | Some(b'}') => return object,
            Some(b',') => {
                body = &body[1..];
                continue;
            }
            Some(b'"') => {}
            Some(_) => return object,
        }
        let Some(key_len) = string_len(body) else {
            return object;
        };
        let Ok(key) = serde_json::from_slice::<String>(&body[..key_len]) else {
            return object;
        };
        let after_key = skip_ws(&body[key_len..]);
        if after_key.first() != Some(&b':') {
            return object;
        }
        let value = skip_ws(&after_key[1..]);
        match value_len(value) {
            Some(len) => {
                object.complete.push((key, &value[..len]));
                body = &value[len..];
            }
            None => {
                if value.first() == Some(&b'{') {
                    object.truncated_object = Some((key, &value[1..]));
                }
                return object;
            }
        }
    }
}

/// Length of the complete JSON value at the start of `bytes`, or `None` when
/// the value is cut off (or empty). Scalars must be followed by a delimiter so
/// a number truncated mid-digit is never accepted.
fn value_len(bytes: &[u8]) -> Option<usize> {
    match *bytes.first()? {
        b'"' => string_len(bytes),
        b'{' | b'[' => container_len(bytes),
        _ => {
            let end = bytes.iter().position(|byte| {
                matches!(byte, b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
            })?;
            (end > 0).then_some(end)
        }
    }
}

/// Length of the string literal at the start of `bytes`, including quotes.
fn string_len(bytes: &[u8]) -> Option<usize> {
    let mut escaped = false;
    for (index, byte) in bytes.iter().enumerate().skip(1) {
        if escaped {
            escaped = false;
        } else if *byte == b'\\' {
            escaped = true;
        } else if *byte == b'"' {
            return Some(index + 1);
        }
    }
    None
}

fn container_len(bytes: &[u8]) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (index, byte) in bytes.iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
            } else if *byte == b'\\' {
                escaped = true;
            } else if *byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn skip_ws(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[start..]
}

#[cfg(test)]
mod tests {
    use super::{scan_object_body, scan_record_prefix};

    #[test]
    fn keeps_complete_members_and_exposes_truncated_object() {
        let prefix = br#" {"type":"message","n":12,"s":"a\"}b","arr":[1,{"x":"]"}],"message":{"role":"assistant","usage":{"input":3},"providerPayload":{"blob":"xxxx"#;
        let top = scan_record_prefix(prefix).expect("object");
        let names: Vec<_> = top.complete.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(names, ["type", "n", "s", "arr"]);
        assert_eq!(top.get("s"), Some(&br#""a\"}b""#[..]));
        let (key, body) = top.truncated_object.expect("truncated message");
        assert_eq!(key, "message");
        let message = scan_object_body(body);
        assert_eq!(message.get("role"), Some(&br#""assistant""#[..]));
        assert_eq!(message.get("usage"), Some(&br#"{"input":3}"#[..]));
        assert!(message.get("providerPayload").is_none());
        assert_eq!(
            message.truncated_object.map(|(key, _)| key),
            Some("providerPayload".to_string())
        );
    }

    #[test]
    fn never_accepts_a_scalar_or_string_cut_at_the_boundary() {
        let top = scan_record_prefix(br#"{"a":1,"total":123"#).expect("object");
        assert!(top.get("a").is_some());
        assert!(top.get("total").is_none());
        assert!(top.truncated_object.is_none());

        let top = scan_record_prefix(br#"{"a":"unterminated"#).expect("object");
        assert!(top.complete.is_empty());
    }

    #[test]
    fn rejects_non_object_prefixes() {
        assert!(scan_record_prefix(b"xxxx").is_none());
        assert!(scan_record_prefix(b"[1,2]").is_none());
    }
}
