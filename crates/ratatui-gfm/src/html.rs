//! Just enough HTML to read what people put in issues: tags, comments and entities.
//!
//! pulldown-cmark hands raw HTML over in pieces, often one line at a time, so a comment or
//! a tag can start in one piece and end in another. [`Html`] remembers where it was.

/// A piece of raw HTML.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Token {
    /// Text between tags, with entities decoded.
    Text(String),
    /// An opening tag such as `<img src="…">`, its name in lower case.
    Open { name: String, attributes: String },
    /// A closing tag such as `</b>`, its name in lower case.
    Close(String),
}

/// Reads raw HTML piece by piece.
#[derive(Default)]
pub(crate) struct Html {
    in_comment: bool,
    /// The start of a tag whose `>` has not come yet.
    carry: String,
}

impl Html {
    /// The tags and text in `raw`. Comments are dropped.
    pub(crate) fn tokens(&mut self, raw: &str) -> Vec<Token> {
        let joined = std::mem::take(&mut self.carry) + raw;
        let mut rest = joined.as_str();
        let mut tokens = Vec::new();
        while !rest.is_empty() {
            if self.in_comment {
                match rest.find("-->") {
                    Some(end) => {
                        self.in_comment = false;
                        rest = &rest[end + 3..];
                    }
                    None => rest = "",
                }
                continue;
            }
            let Some(start) = rest.find('<') else {
                tokens.push(Token::Text(decode(rest)));
                break;
            };
            if start > 0 {
                tokens.push(Token::Text(decode(&rest[..start])));
            }
            let tag = &rest[start..];
            if let Some(after) = tag.strip_prefix("<!--") {
                self.in_comment = true;
                rest = after;
                continue;
            }
            let closing = tag.starts_with("</");
            let name_start = if closing { 2 } else { 1 };
            if !tag[name_start..].starts_with(|ch: char| ch.is_ascii_alphabetic()) {
                tokens.push(Token::Text("<".to_owned()));
                rest = &tag[1..];
                continue;
            }
            let Some(end) = tag_end(tag) else {
                self.carry = tag.to_owned();
                break;
            };
            let inner = &tag[name_start..end];
            let name_len = inner
                .find(|ch: char| ch.is_whitespace() || ch == '/')
                .unwrap_or(inner.len());
            let name = inner[..name_len].to_ascii_lowercase();
            tokens.push(if closing {
                Token::Close(name)
            } else {
                Token::Open {
                    name,
                    attributes: inner[name_len..].to_owned(),
                }
            });
            rest = &tag[end + 1..];
        }
        tokens
    }
}

/// Where the tag at the start of `tag` ends: the first `>` outside quotes.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (i, ch) in tag.char_indices() {
        match (quote, ch) {
            (None, '"' | '\'') => quote = Some(ch),
            (Some(open), _) if ch == open => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// The value of attribute `name` in a tag's `attributes`, entities decoded.
pub(crate) fn attribute(attributes: &str, name: &str) -> Option<String> {
    let mut rest = attributes;
    loop {
        rest = rest.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '/');
        if rest.is_empty() {
            return None;
        }
        let key_len = rest
            .find(|ch: char| ch.is_whitespace() || ch == '=' || ch == '/')
            .unwrap_or(rest.len());
        let key = &rest[..key_len];
        rest = rest[key_len..].trim_start();
        let mut value = None;
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let (raw, next) = match after.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    let body = &after[1..];
                    let end = body.find(quote).unwrap_or(body.len());
                    (&body[..end], body.get(end + 1..).unwrap_or(""))
                }
                _ => {
                    let end = after.find(char::is_whitespace).unwrap_or(after.len());
                    (&after[..end], &after[end..])
                }
            };
            value = Some(raw);
            rest = next;
        }
        if key.eq_ignore_ascii_case(name) {
            return Some(decode(value.unwrap_or("")));
        }
    }
}

/// `text` with the common entities decoded. A non-breaking space stays one, so a line is
/// never broken there.
pub(crate) fn decode(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(';').filter(|&end| end <= 10);
        let ch = end.and_then(|end| entity(&rest[1..end]));
        match (end, ch) {
            (Some(end), Some(ch)) => {
                out.push(ch);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        "copy" => '©',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(name: &str, attributes: &str) -> Token {
        Token::Open {
            name: name.to_owned(),
            attributes: attributes.to_owned(),
        }
    }

    #[test]
    fn a_comment_is_dropped_even_across_pieces() {
        let mut html = Html::default();
        assert_eq!(html.tokens("<!-- Describe the bug.\n"), []);
        assert_eq!(html.tokens("Steps to reproduce:\n"), []);
        assert_eq!(html.tokens("-->kept"), [Token::Text("kept".to_owned())]);
    }

    #[test]
    fn tags_and_text_come_apart() {
        let mut html = Html::default();
        assert_eq!(
            html.tokens("<summary>Ground <b>log</b></summary>"),
            [
                open("summary", ""),
                Token::Text("Ground ".to_owned()),
                open("b", ""),
                Token::Text("log".to_owned()),
                Token::Close("b".to_owned()),
                Token::Close("summary".to_owned()),
            ]
        );
    }

    #[test]
    fn a_tag_split_over_two_pieces_is_put_back_together() {
        let mut html = Html::default();
        assert_eq!(html.tokens("<img width=\"300\"\n"), []);
        let tokens = html.tokens("  src=\"a.png\" alt='a > b'>");
        let [Token::Open { name, attributes }] = tokens.as_slice() else {
            panic!("{tokens:?}");
        };
        assert_eq!(name, "img");
        assert_eq!(attribute(attributes, "src").as_deref(), Some("a.png"));
        assert_eq!(attribute(attributes, "alt").as_deref(), Some("a > b"));
        assert_eq!(attribute(attributes, "width").as_deref(), Some("300"));
        assert_eq!(attribute(attributes, "height"), None);
    }

    #[test]
    fn a_lone_angle_bracket_is_text() {
        let mut html = Html::default();
        assert_eq!(
            html.tokens("a < b"),
            [
                Token::Text("a ".to_owned()),
                Token::Text("<".to_owned()),
                Token::Text(" b".to_owned()),
            ]
        );
    }

    #[test]
    fn entities_are_decoded() {
        assert_eq!(
            decode("a &amp; b &lt;c&gt; &#39;d&#x27; &bogus; &"),
            "a & b <c> 'd' &bogus; &"
        );
        assert_eq!(
            attribute(r#"src="x?a=1&amp;b=2" disabled"#, "src").as_deref(),
            Some("x?a=1&b=2")
        );
        assert_eq!(
            attribute("disabled src=x.png", "src").as_deref(),
            Some("x.png")
        );
    }
}
