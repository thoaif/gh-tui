//! The parts of plain text that GitHub turns into links: bare URLs, `#123`,
//! `owner/repo#123` and `@user`.

use ratatui::style::Style;
use ratatui::text::Span;

/// `text` in `style`, with each thing GitHub would link in `link` instead. A bare `#123`
/// counts only when `issues` is true, that is when the repository is known.
pub(crate) fn spans(text: &str, style: Style, link: Style, issues: bool) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    let mut plain = 0;
    let mut at = 0;
    while at < text.len() {
        let before = text[..at].chars().next_back();
        let found = if starts_word(before) {
            url(&text[at..])
                .or_else(|| mention(&text[at..]))
                .or_else(|| repo_issue(&text[at..]))
                .or_else(|| issue(&text[at..]).filter(|_| issues))
        } else {
            None
        };
        match found {
            Some(len) => {
                if plain < at {
                    out.push(Span::styled(text[plain..at].to_owned(), style));
                }
                out.push(Span::styled(text[at..at + len].to_owned(), link));
                at += len;
                plain = at;
            }
            None => at += text[at..].chars().next().map_or(1, char::len_utf8),
        }
    }
    if plain < text.len() {
        out.push(Span::styled(text[plain..].to_owned(), style));
    }
    out
}

/// True when a link may start after `before`: at the start, or after a space or
/// punctuation, but not inside a word or an email address.
fn starts_word(before: Option<char>) -> bool {
    match before {
        None => true,
        Some(ch) => !(ch.is_alphanumeric() || "_-./@#&:".contains(ch)),
    }
}

/// The length of the `http://` or `https://` URL at the start of `text`. Punctuation that
/// ends a sentence is left out, and so is a closing bracket without an opening one.
fn url(text: &str) -> Option<usize> {
    let scheme = ["https://", "http://"]
        .into_iter()
        .find(|scheme| text.starts_with(scheme))?;
    let mut end = text
        .find(|ch: char| ch.is_whitespace() || "<>\"`".contains(ch))
        .unwrap_or(text.len());
    loop {
        let last = text[..end].chars().next_back()?;
        let unmatched_close =
            last == ')' && text[..end].matches(')').count() > text[..end].matches('(').count();
        if ".,:;!?'*_~".contains(last) || unmatched_close {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    (end > scheme.len()).then_some(end)
}

/// The length of the `@user` or `@org/team` at the start of `text`.
fn mention(text: &str) -> Option<usize> {
    let rest = text.strip_prefix('@')?;
    let user = name(rest, 39)?;
    let mut len = 1 + user;
    if let Some(team) = rest[user..].strip_prefix('/').and_then(|t| name(t, 100)) {
        len += 1 + team;
    }
    ends_word(&text[len..]).then_some(len)
}

/// The length of the `owner/repo#123` at the start of `text`.
fn repo_issue(text: &str) -> Option<usize> {
    let owner = name(text, 39)?;
    let rest = text[owner..].strip_prefix('/')?;
    let repo = rest
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || "._-".contains(ch)))
        .unwrap_or(rest.len());
    if repo == 0 {
        return None;
    }
    let number = issue(&rest[repo..])?;
    Some(owner + 1 + repo + number)
}

/// The length of the `#123` at the start of `text`.
fn issue(text: &str) -> Option<usize> {
    let digits = text.strip_prefix('#')?;
    let count = digits
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(digits.len());
    (count > 0 && ends_word(&digits[count..])).then_some(1 + count)
}

/// The length of a GitHub name at the start of `text`: letters, digits and inner hyphens.
fn name(text: &str, max: usize) -> Option<usize> {
    let len = text
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-'))
        .unwrap_or(text.len());
    let len = text[..len].trim_end_matches('-').len();
    (len > 0 && len <= max && !text.starts_with('-')).then_some(len)
}

/// True when nothing that continues a word follows.
fn ends_word(after: &str) -> bool {
    after
        .chars()
        .next()
        .is_none_or(|ch| !(ch.is_alphanumeric() || ch == '_'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    /// The linked parts of `text`.
    fn links(text: &str) -> Vec<String> {
        let link = Style::new().fg(Color::Blue);
        spans(text, Style::new(), link, true)
            .into_iter()
            .filter(|span| span.style == link)
            .map(|span| span.content.into_owned())
            .collect()
    }

    #[test]
    fn references_mentions_and_urls_are_linked() {
        assert_eq!(
            links("Fixed in #108 by @cy, see acme/rocket#95 and https://example.com/a?b=1."),
            ["#108", "@cy", "acme/rocket#95", "https://example.com/a?b=1"]
        );
    }

    #[test]
    fn look_alikes_are_left_alone() {
        assert!(links("mail ann@example.com").is_empty());
        assert!(links("C#4 and a#1 and #12a and issue#3").is_empty());
        assert!(links("&#39; is an entity").is_empty());
    }

    #[test]
    fn a_url_keeps_its_brackets_but_not_the_sentence_around_it() {
        assert_eq!(
            links("(see https://en.wikipedia.org/wiki/Rust_(language))"),
            ["https://en.wikipedia.org/wiki/Rust_(language)"]
        );
        assert_eq!(links("go to https://x.org/!"), ["https://x.org/"]);
    }

    #[test]
    fn a_bare_number_needs_the_repository() {
        let link = Style::new().fg(Color::Blue);
        let out = spans("see #4", Style::new(), link, false);
        assert!(out.iter().all(|span| span.style != link));
    }

    #[test]
    fn teams_are_part_of_a_mention() {
        assert_eq!(links("ping @acme/flight-sw now"), ["@acme/flight-sw"]);
    }
}
