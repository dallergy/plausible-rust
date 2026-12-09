//! Encoding helpers for `COPY ... FROM STDIN` in Postgres text format.

/// Appends `s` as a COPY text-format field.
pub fn push_text(buf: &mut Vec<u8>, s: &str) {
    for b in s.bytes() {
        match b {
            b'\\' => buf.extend_from_slice(b"\\\\"),
            b'\t' => buf.extend_from_slice(b"\\t"),
            b'\n' => buf.extend_from_slice(b"\\n"),
            b'\r' => buf.extend_from_slice(b"\\r"),
            0 => {} // Postgres text cannot hold NUL; upstream strips it too.
            _ => buf.push(b),
        }
    }
}

/// Appends a `text[]` literal (`{"a","b"}`) as a COPY text field.
pub fn push_text_array(buf: &mut Vec<u8>, items: &[String]) {
    let mut lit = String::with_capacity(2 + items.iter().map(|s| s.len() + 3).sum::<usize>());
    lit.push('{');
    for (i, it) in items.iter().enumerate() {
        if i > 0 {
            lit.push(',');
        }
        lit.push('"');
        for c in it.chars() {
            if c == '"' || c == '\\' {
                lit.push('\\');
            }
            lit.push(c);
        }
        lit.push('"');
    }
    lit.push('}');
    push_text(buf, &lit);
}

pub fn push_display(buf: &mut Vec<u8>, v: impl std::fmt::Display) {
    use std::io::Write;
    let _ = write!(buf, "{v}");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escapes() {
        let mut b = Vec::new();
        push_text(&mut b, "a\tb\\c\nd");
        assert_eq!(b, b"a\\tb\\\\c\\nd");
        let mut b = Vec::new();
        push_text_array(&mut b, &["x\"y".into(), "z\\".into()]);
        assert_eq!(String::from_utf8(b).unwrap(), r#"{"x\\"y","z\\\\"}"#);
    }
}
