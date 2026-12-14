//! The filter language: a query string, close to GitHub's search syntax, read into a tree
//! of conditions. What a condition means depends on the type of its field, so the
//! evaluator, which reads the fields, decides that. This module only reads the text.
//!
//! ```text
//! is:pr -status:reviewed author:@me updated:<7d label:bug,ui no:assignees "login fails"
//! ```
//!
//! - Spaces mean "and". A `-` in front of a term leaves out what it matches. Commas mean
//!   "or" within one condition.
//! - `FIELD:VALUE` compares a field with a value. `>=`, `<=`, `>` or `<` can go in front
//!   of the value.
//! - `is:pr`, `is:issue` and `is:unit` ask for a kind of item, and `is:unread` and
//!   `is:read` whether it changed since you read it. Any other `is:NAME` asks whether the
//!   yes/no field NAME says yes, as in `is:quiet`.
//! - `has:FIELD` and `no:FIELD` ask whether a field has a value.
//! - A value in quotes can hold spaces, commas and colons. Out of quotes, `@me` is the
//!   login gh-tui is signed in as, and `7d` can be a time before now.
//! - Any other word, or words in quotes, search the title, the author, the number and the
//!   labels.
//!
//! Every condition keeps its place in the query, and so does every error, so that a
//! message can point at the problem. Places are byte offsets into the query.

use std::fmt;
use std::ops::Range;

use jiff::SignedDuration;

use crate::fields::Kind;

/// A query, read into a tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Filter {
    /// Each one holds: the terms of a query, which spaces split. An empty query is an
    /// empty `And`, which every item passes.
    And(Vec<Filter>),
    /// One or more holds: the values of one condition, which commas split.
    Or(Vec<Filter>),
    /// A `-` in front of a term, or `no:`.
    Not(Box<Filter>),
    Cond(Cond),
}

/// One condition, and where it is in the query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cond {
    /// The condition as written, without a `-` in front. Each value of `label:bug,ui` is
    /// a condition of its own, and they share the span of the whole.
    pub span: Range<usize>,
    pub test: Test,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Test {
    /// `is:pr`, `is:issue` or `is:unit`.
    Kind(Kind),
    /// `is:unread` is true, and `is:read` false.
    Unread(bool),
    /// `is:NAME`: the yes/no field NAME says yes.
    Yes(Key),
    /// `has:FIELD`: the field has a value. `no:FIELD` is a `Not` around it.
    Has(Key),
    /// `FIELD:VALUE`, with an operator or none.
    Field(Key, Operand),
    /// A plain word, or words in quotes without the quotes.
    Word(String),
}

/// The name of a field as written. The evaluator looks it up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub name: String,
    pub span: Range<usize>,
}

/// One value of a condition, with the operator in front of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operand {
    pub op: Op,
    /// The value as written, without quotes.
    pub text: String,
    /// The value was in quotes, so it is only ever text: `"@me"` is not you, and `"7d"`
    /// is not a time.
    pub quoted: bool,
    /// The operator and the value as written, quotes included.
    pub span: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// No operator: the value matches in the way of the field's type, such as a part of a
    /// title or one of the labels.
    Match,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Op {
    /// The two-character operators come first, so that `>=` is not read as `>`.
    const WRITTEN: [Self; 4] = [Self::Ge, Self::Le, Self::Gt, Self::Lt];

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Match => "",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        }
    }
}

impl Operand {
    /// The value is `@me`, out of quotes.
    pub fn is_me(&self) -> bool {
        !self.quoted && self.text.eq_ignore_ascii_case("@me")
    }

    /// The time before now that the value names: a whole number and `min`, `h`, `d` or
    /// `w`, out of quotes, as in `7d`. A filter compares an age with it, so `updated:<7d`
    /// means "updated less than 7 days ago".
    pub fn ago(&self) -> Result<SignedDuration, Error> {
        let fail = || {
            error(
                self.span.clone(),
                format!(
                    "{} is not a time before now. Write a number and min, h, d or w, as in 7d.",
                    self.text
                ),
            )
        };
        if self.quoted {
            return Err(fail());
        }
        let digits = self
            .text
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(self.text.len());
        let (number, unit) = self.text.split_at(digits);
        let seconds = match unit {
            "min" => 60,
            "h" => 3600,
            "d" => 86_400,
            "w" => 7 * 86_400,
            _ => return Err(fail()),
        };
        number
            .parse::<i64>()
            .ok()
            .and_then(|number| number.checked_mul(seconds))
            .map(SignedDuration::from_secs)
            .ok_or_else(fail)
    }
}

/// A problem with a query, and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// Byte offsets into the query.
    pub span: Range<usize>,
    /// What is wrong and how to put it right.
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

fn error(span: Range<usize>, message: impl Into<String>) -> Error {
    Error {
        span,
        message: message.into(),
    }
}

/// Reads `query` into a tree: an `And` of its terms.
pub fn parse(query: &str) -> Result<Filter, Error> {
    let mut parser = Parser { query, at: 0 };
    let mut terms = Vec::new();
    loop {
        parser.skip_space();
        if parser.at == query.len() {
            return Ok(Filter::And(terms));
        }
        terms.push(parser.term()?);
    }
}

struct Parser<'q> {
    query: &'q str,
    /// The byte offset of the next character to read.
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.query[self.at..].chars().next()
    }

    fn bump(&mut self) {
        self.at = self.char_at(self.at).end;
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
    }

    /// The span of the character at `at`.
    fn char_at(&self, at: usize) -> Range<usize> {
        let length = self.query[at..].chars().next().map_or(0, char::len_utf8);
        at..at + length
    }

    /// Where the next character that `stop` matches is, or the end of the query.
    fn find(&self, stop: impl Fn(char) -> bool) -> usize {
        self.query[self.at..]
            .find(stop)
            .map_or(self.query.len(), |i| self.at + i)
    }

    /// A condition or a word, with a `-` in front or none.
    fn term(&mut self) -> Result<Filter, Error> {
        if self.peek() != Some('-') {
            return self.atom();
        }
        let minus = self.char_at(self.at);
        self.bump();
        match self.peek() {
            Some('-') => Err(error(
                minus.start..self.at + 1,
                "One - is enough to leave out what follows it.",
            )),
            Some(c) if !c.is_whitespace() => Ok(Filter::Not(Box::new(self.atom()?))),
            _ => Err(error(
                minus,
                "Nothing follows the -. Put it right before what to leave out, as in -label:bug.",
            )),
        }
    }

    fn atom(&mut self) -> Result<Filter, Error> {
        let query = self.query;
        let start = self.at;
        if self.peek() == Some('"') {
            let text = self.quoted()?;
            if self.peek().is_some_and(|c| !c.is_whitespace()) {
                let after = self.char_at(self.at);
                return Err(error(after, "Put a space after the closing quote."));
            }
            return Ok(cond(start..self.at, Test::Word(text)));
        }
        let end = self.find(char::is_whitespace);
        let token = &query[start..end];
        match token.find([':', '"']).map(|i| start + i) {
            Some(colon) if query[colon..].starts_with(':') => self.condition(colon),
            Some(quote) => Err(error(
                quote..quote + 1,
                "A quote can only start a word. Put all the words in quotes, as in \"two words\".",
            )),
            None if token.starts_with(['<', '>']) => Err(error(
                self.char_at(start),
                "An operator goes after a field name, as in comments:>3.",
            )),
            None => {
                self.at = end;
                Ok(cond(start..end, Test::Word(token.to_owned())))
            }
        }
    }

    /// A condition, `NAME:VALUE`, whose colon is at `colon`.
    fn condition(&mut self, colon: usize) -> Result<Filter, Error> {
        let start = self.at;
        let name = &self.query[start..colon];
        if name.is_empty() {
            return Err(error(
                colon..colon + 1,
                "A field name goes before the colon, as in label:bug.",
            ));
        }
        if !is_name(name) {
            return Err(error(start..colon, not_a_name(name)));
        }
        let key = Key {
            name: name.to_owned(),
            span: start..colon,
        };
        self.at = colon + 1;
        let mut operands = vec![self.operand(&key, true)?];
        while self.peek() == Some(',') {
            self.bump();
            operands.push(self.operand(&key, false)?);
        }
        let span = start..self.at;
        let here = |test| cond(span.clone(), test);
        let word = name.to_ascii_lowercase();
        let mut alternatives = operands
            .into_iter()
            .map(|operand| {
                Ok(match word.as_str() {
                    "is" => here(is(operand)?),
                    "has" | "no" => {
                        let has = here(Test::Has(field_name(operand, &word)?));
                        if word == "no" {
                            Filter::Not(Box::new(has))
                        } else {
                            has
                        }
                    }
                    _ => here(Test::Field(key.clone(), operand)),
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(if alternatives.len() == 1 {
            alternatives.remove(0)
        } else {
            Filter::Or(alternatives)
        })
    }

    /// One value of the condition on `key`, with its operator. `first` is false for a
    /// value after a comma.
    fn operand(&mut self, key: &Key, first: bool) -> Result<Operand, Error> {
        let query = self.query;
        let start = self.at;
        let op = Op::WRITTEN
            .into_iter()
            .find(|op| query[start..].starts_with(op.symbol()))
            .unwrap_or(Op::Match);
        self.at += op.symbol().len();
        match self.peek() {
            Some('<' | '>') if op != Op::Match => Err(error(
                start..self.at + 1,
                "One operator is enough, as in comments:>=3.",
            )),
            Some('"') => {
                let text = self.quoted()?;
                match self.peek() {
                    Some(c) if c != ',' && !c.is_whitespace() => Err(error(
                        self.char_at(self.at),
                        "Put a space or a comma after the closing quote.",
                    )),
                    _ => Ok(Operand {
                        op,
                        text,
                        quoted: true,
                        span: start..self.at,
                    }),
                }
            }
            Some(c) if c != ',' && !c.is_whitespace() => {
                let end = self.find(|c| c == ',' || c.is_whitespace());
                let text = &query[self.at..end];
                if let Some(quote) = text.find('"').map(|i| self.at + i) {
                    let message = format!(
                        "A quote can only start a value, as in {}:\"two words\".",
                        key.name
                    );
                    return Err(error(quote..quote + 1, message));
                }
                self.at = end;
                Ok(Operand {
                    op,
                    text: text.to_owned(),
                    quoted: false,
                    span: start..end,
                })
            }
            next => Err(if op != Op::Match {
                let message = format!("{} needs a value right after it.", op.symbol());
                error(start..self.at, message)
            } else if !first {
                error(
                    start - 1..start,
                    "A value goes after each comma, as in label:bug,ui.",
                )
            } else if next == Some(',') {
                error(
                    start..start + 1,
                    "A value goes before the comma, as in label:bug,ui.",
                )
            } else {
                error(key.span.start..start, needs_value(&key.name))
            }),
        }
    }

    /// A value in quotes. Gives the text between them, and moves past the closing one.
    fn quoted(&mut self) -> Result<String, Error> {
        let query = self.query;
        let open = self.at;
        let Some(length) = query[open + 1..].find('"') else {
            return Err(error(
                open..query.len(),
                "The quote is never closed. Put a \" after the last word.",
            ));
        };
        self.at = open + 1 + length + 1;
        if length == 0 {
            return Err(error(open..self.at, "Nothing is between the quotes."));
        }
        Ok(query[open + 1..open + 1 + length].to_owned())
    }
}

fn cond(span: Range<usize>, test: Test) -> Filter {
    Filter::Cond(Cond { span, test })
}

/// What `is:` asks for.
fn is(operand: Operand) -> Result<Test, Error> {
    let key = field_name(operand, "is")?;
    Ok(match key.name.to_ascii_lowercase().as_str() {
        "pr" => Test::Kind(Kind::Pr),
        "issue" => Test::Kind(Kind::Issue),
        "unit" => Test::Kind(Kind::Unit),
        "unread" => Test::Unread(true),
        "read" => Test::Unread(false),
        _ => Test::Yes(key),
    })
}

/// The name after `is:`, `has:` or `no:`. `word` says which of them.
fn field_name(operand: Operand, word: &str) -> Result<Key, Error> {
    let example = if word == "is" {
        "is:pr".to_owned()
    } else {
        format!("{word}:labels")
    };
    if operand.op != Op::Match {
        let message = format!("{word}: takes a name with no operator, as in {example}.");
        return Err(error(operand.span, message));
    }
    if operand.quoted {
        let message = format!("{word}: takes a name without quotes, as in {example}.");
        return Err(error(operand.span, message));
    }
    if !is_name(&operand.text) {
        return Err(error(operand.span, not_a_name(&operand.text)));
    }
    Ok(Key {
        name: operand.text,
        span: operand.span,
    })
}

/// A field name starts with a letter, and holds letters, digits, `_`, `-` and `.`, as a
/// plugin's field does: `plugin.ci-status`.
fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn not_a_name(text: &str) -> String {
    format!(
        "{text} is not a field name. Names start with a letter, and use only letters, \
         digits, _, - and dots."
    )
}

fn needs_value(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "is" => format!("{name}: needs a value right after the colon, as in is:pr."),
        "has" | "no" => {
            format!("{name}: needs a field name right after the colon, as in {name}:labels.")
        }
        _ => format!("{name}: needs a value right after the colon, with no space."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tree of `query` in short: `&` for and, `|` for or and `-` for not.
    fn tree(query: &str) -> String {
        fn show(filter: &Filter) -> String {
            let all = |filters: &[Filter], by: &str| {
                filters.iter().map(show).collect::<Vec<_>>().join(by)
            };
            match filter {
                Filter::And(terms) => all(terms, " & "),
                Filter::Or(values) => format!("({})", all(values, " | ")),
                Filter::Not(inner) => format!("-{}", show(inner)),
                Filter::Cond(cond) => match &cond.test {
                    Test::Kind(kind) => format!("kind:{kind:?}"),
                    Test::Unread(unread) => format!("unread:{unread}"),
                    Test::Yes(key) => format!("yes:{}", key.name),
                    Test::Has(key) => format!("has:{}", key.name),
                    Test::Field(key, operand) if operand.quoted => {
                        format!("{}:{}\"{}\"", key.name, operand.op.symbol(), operand.text)
                    }
                    Test::Field(key, operand) => {
                        format!("{}:{}{}", key.name, operand.op.symbol(), operand.text)
                    }
                    Test::Word(word) => format!("word({word})"),
                },
            }
        }
        show(&parse(query).unwrap_or_else(|e| panic!("{query}: {e}")))
    }

    /// The text of each condition's span, then of each key's and each value's.
    fn spans(query: &str) -> Vec<&str> {
        fn walk<'q>(filter: &Filter, query: &'q str, out: &mut Vec<&'q str>) {
            match filter {
                Filter::And(filters) | Filter::Or(filters) => {
                    for filter in filters {
                        walk(filter, query, out);
                    }
                }
                Filter::Not(inner) => walk(inner, query, out),
                Filter::Cond(cond) => {
                    out.push(&query[cond.span.clone()]);
                    match &cond.test {
                        Test::Field(key, operand) => {
                            out.push(&query[key.span.clone()]);
                            out.push(&query[operand.span.clone()]);
                        }
                        Test::Yes(key) | Test::Has(key) => out.push(&query[key.span.clone()]),
                        _ => {}
                    }
                }
            }
        }
        let mut out = Vec::new();
        walk(&parse(query).unwrap(), query, &mut out);
        out
    }

    /// The text the error points at, and its message.
    fn fails(query: &str) -> (&str, String) {
        match parse(query) {
            Ok(filter) => panic!("{query} gave {filter:?}"),
            Err(e) => (&query[e.span], e.message),
        }
    }

    fn operand(query: &str) -> Operand {
        let Ok(Filter::And(terms)) = parse(query) else {
            panic!("{query}");
        };
        match terms.as_slice() {
            [
                Filter::Cond(Cond {
                    test: Test::Field(_, operand),
                    ..
                }),
            ] => operand.clone(),
            _ => panic!("{query} is not one condition on a field"),
        }
    }

    #[test]
    fn an_empty_query_is_an_empty_and() {
        assert_eq!(parse(""), Ok(Filter::And(Vec::new())));
        assert_eq!(parse(" \t "), Ok(Filter::And(Vec::new())));
    }

    #[test]
    fn spaces_mean_and() {
        assert_eq!(tree("  author:ann   base:main "), "author:ann & base:main");
        assert_eq!(
            spans("  author:ann   base:main "),
            ["author:ann", "author", "ann", "base:main", "base", "main"]
        );
    }

    #[test]
    fn a_minus_leaves_out_what_follows_it() {
        assert_eq!(tree("-status:reviewed"), "-status:reviewed");
        assert_eq!(
            spans("-status:reviewed"),
            ["status:reviewed", "status", "reviewed"]
        );
        assert_eq!(tree("-login"), "-word(login)");
        assert_eq!(tree("-\"login fails\""), "-word(login fails)");
        assert_eq!(tree("-no:labels"), "--has:labels");
    }

    #[test]
    fn commas_mean_or_within_one_condition() {
        assert_eq!(tree("label:bug,ui"), "(label:bug | label:ui)");
        assert_eq!(
            spans("label:bug,ui"),
            [
                "label:bug,ui",
                "label",
                "bug",
                "label:bug,ui",
                "label",
                "ui"
            ]
        );
        assert_eq!(tree("-label:bug,ui"), "-(label:bug | label:ui)");
        assert_eq!(tree("is:pr,issue"), "(kind:Pr | kind:Issue)");
        assert_eq!(
            tree("no:labels,assignees"),
            "(-has:labels | -has:assignees)"
        );
        assert_eq!(tree("comments:<2,>10"), "(comments:<2 | comments:>10)");
    }

    #[test]
    fn is_asks_for_a_kind_whether_it_is_read_or_a_yes_or_no_field() {
        assert_eq!(tree("is:pr"), "kind:Pr");
        assert_eq!(tree("is:issue"), "kind:Issue");
        assert_eq!(tree("is:unit"), "kind:Unit");
        assert_eq!(tree("IS:PR"), "kind:Pr");
        assert_eq!(tree("is:unread"), "unread:true");
        assert_eq!(tree("is:read"), "unread:false");
        assert_eq!(tree("-is:quiet"), "-yes:quiet");
        assert_eq!(spans("-is:quiet"), ["is:quiet", "quiet"]);
    }

    #[test]
    fn has_and_no_ask_whether_a_field_has_a_value() {
        assert_eq!(tree("has:reviewed_by"), "has:reviewed_by");
        assert_eq!(tree("no:effort"), "-has:effort");
        assert_eq!(tree("has:plugin.ci-status"), "has:plugin.ci-status");
        assert_eq!(spans("no:effort"), ["no:effort", "effort"]);
    }

    #[test]
    fn was_and_changed_are_conditions_on_fields() {
        assert_eq!(tree("was:author_responded"), "was:author_responded");
        assert_eq!(tree("changed:<1d"), "changed:<1d");
        assert_eq!(
            operand("changed:<1d").ago(),
            Ok(SignedDuration::from_hours(24))
        );
    }

    #[test]
    fn each_operator_goes_before_a_value() {
        for (query, op) in [
            ("comments:3", Op::Match),
            ("comments:<3", Op::Lt),
            ("comments:<=3", Op::Le),
            ("comments:>3", Op::Gt),
            ("comments:>=3", Op::Ge),
        ] {
            let operand = operand(query);
            assert_eq!((operand.op, operand.text.as_str()), (op, "3"), "{query}");
            assert_eq!(
                &query[operand.span],
                &query[9..],
                "the operator is in the span"
            );
        }
        assert_eq!(tree("effort:>=\"3\""), "effort:>=\"3\"");
    }

    #[test]
    fn a_relative_time_is_a_number_and_a_unit() {
        let ago = |query| operand(query).ago();
        assert_eq!(ago("updated:<30min"), Ok(SignedDuration::from_mins(30)));
        assert_eq!(ago("updated:<12h"), Ok(SignedDuration::from_hours(12)));
        assert_eq!(ago("updated:<7d"), Ok(SignedDuration::from_hours(7 * 24)));
        assert_eq!(ago("updated:>2w"), Ok(SignedDuration::from_hours(14 * 24)));
        assert_eq!(ago("updated:0d"), Ok(SignedDuration::ZERO));
        let error = ago("updated:<7x").unwrap_err();
        assert_eq!(error.span, 8..11, "the operator and the value");
        assert_eq!(
            error.message,
            "7x is not a time before now. Write a number and min, h, d or w, as in 7d."
        );
        for query in [
            "updated:<d",
            "updated:<7",
            "updated:<-7d",
            "updated:<7days",
            "updated:<\"7d\"",
            "updated:<99999999999999999w",
        ] {
            assert!(ago(query).is_err(), "{query}");
        }
        assert_eq!(tree("label:3d"), "label:3d", "the evaluator decides");
    }

    #[test]
    fn at_me_is_the_viewer_out_of_quotes() {
        assert!(operand("author:@me").is_me());
        assert!(operand("author:@ME").is_me());
        assert!(!operand("author:\"@me\"").is_me());
        assert!(!operand("author:@meg").is_me());
        assert_eq!(tree("assignee:@me,ann"), "(assignee:@me | assignee:ann)");
    }

    #[test]
    fn quotes_hold_spaces_commas_and_colons() {
        assert_eq!(tree("title:\"login fails\""), "title:\"login fails\"");
        assert_eq!(
            tree("label:\"good first issue\",bug"),
            "(label:\"good first issue\" | label:bug)"
        );
        assert_eq!(
            spans("label:\"a b\",c x"),
            [
                "label:\"a b\",c",
                "label",
                "\"a b\"",
                "label:\"a b\",c",
                "label",
                "c",
                "x"
            ]
        );
        assert_eq!(tree("\"fix: crash, again\""), "word(fix: crash, again)");
        assert_eq!(tree("base:release:1.0"), "base:release:1.0");
    }

    #[test]
    fn plain_words_are_searched_one_by_one() {
        assert_eq!(
            tree("is:pr login fails #12"),
            "kind:Pr & word(login) & word(fails) & word(#12)"
        );
        assert_eq!(tree("@ann"), "word(@ann)");
        assert_eq!(spans("café crème"), ["café", "crème"]);
        assert_eq!(spans("title:café x"), ["title:café", "title", "café", "x"]);
    }

    #[test]
    fn a_quote_must_close() {
        assert_eq!(
            fails("\"login"),
            (
                "\"login",
                "The quote is never closed. Put a \" after the last word.".into()
            )
        );
        assert_eq!(fails("is:pr title:\"login fails").0, "\"login fails");
        assert_eq!(
            fails("title:\"\""),
            ("\"\"", "Nothing is between the quotes.".into())
        );
        assert_eq!(fails("\"\" x").0, "\"\"");
    }

    #[test]
    fn a_quote_can_only_start_a_word_or_a_value() {
        assert_eq!(
            fails("log\"in fails\""),
            (
                "\"",
                "A quote can only start a word. Put all the words in quotes, as in \"two words\"."
                    .into()
            )
        );
        assert_eq!(
            fails("title:log\"in\""),
            (
                "\"",
                "A quote can only start a value, as in title:\"two words\".".into()
            )
        );
        assert_eq!(
            fails("\"login\"fails"),
            ("f", "Put a space after the closing quote.".into())
        );
        assert_eq!(
            fails("title:\"login\"fails"),
            (
                "f",
                "Put a space or a comma after the closing quote.".into()
            )
        );
    }

    #[test]
    fn a_condition_needs_a_name_before_the_colon() {
        assert_eq!(
            fails(":bug"),
            (
                ":",
                "A field name goes before the colon, as in label:bug.".into()
            )
        );
        assert_eq!(fails("-:bug").0, ":");
        let message = "is not a field name. Names start with a letter, and use only letters, \
                       digits, _, - and dots.";
        assert_eq!(fails("2fa:yes"), ("2fa", format!("2fa {message}")));
        assert_eq!(fails("is:pr a$b:c"), ("a$b", format!("a$b {message}")));
    }

    #[test]
    fn a_condition_needs_a_value_after_the_colon() {
        assert_eq!(
            fails("author:"),
            (
                "author:",
                "author: needs a value right after the colon, with no space.".into()
            )
        );
        assert_eq!(fails("author: ann").0, "author:");
        assert_eq!(
            fails("is:"),
            (
                "is:",
                "is: needs a value right after the colon, as in is:pr.".into()
            )
        );
        assert_eq!(
            fails("no: labels"),
            (
                "no:",
                "no: needs a field name right after the colon, as in no:labels.".into()
            )
        );
    }

    #[test]
    fn a_comma_needs_a_value_on_both_sides() {
        let before = "A value goes before the comma, as in label:bug,ui.".to_owned();
        let after = "A value goes after each comma, as in label:bug,ui.".to_owned();
        assert_eq!(fails("label:,bug"), (",", before));
        assert_eq!(fails("label:bug,"), (",", after.clone()));
        assert_eq!(fails("label:bug, ui"), (",", after.clone()));
        let error = parse("label:bug,,ui").unwrap_err();
        assert_eq!((error.span, error.message), (9..10, after));
    }

    #[test]
    fn an_operator_needs_one_value_and_a_field() {
        assert_eq!(
            fails("updated:<"),
            ("<", "< needs a value right after it.".into())
        );
        assert_eq!(
            fails("comments:>= 3"),
            (">=", ">= needs a value right after it.".into())
        );
        assert_eq!(
            fails("comments:>>3"),
            (">>", "One operator is enough, as in comments:>=3.".into())
        );
        assert_eq!(fails("comments:>=<3").0, ">=<");
        assert_eq!(
            fails("is:pr >3"),
            (
                ">",
                "An operator goes after a field name, as in comments:>3.".into()
            )
        );
        assert_eq!(fails("<=3").0, "<");
    }

    #[test]
    fn a_minus_needs_something_to_leave_out() {
        let message = "Nothing follows the -. Put it right before what to leave out, as in \
                       -label:bug.";
        assert_eq!(fails("-"), ("-", message.into()));
        assert_eq!(fails("is:pr - label:bug"), ("-", message.into()));
        assert_eq!(
            fails("--label:bug"),
            ("--", "One - is enough to leave out what follows it.".into())
        );
    }

    #[test]
    fn is_has_and_no_take_a_plain_name() {
        assert_eq!(
            fails("has:>labels"),
            (
                ">labels",
                "has: takes a name with no operator, as in has:labels.".into()
            )
        );
        assert_eq!(
            fails("no:\"labels\""),
            (
                "\"labels\"",
                "no: takes a name without quotes, as in no:labels.".into()
            )
        );
        assert_eq!(
            fails("is:<pr"),
            (
                "<pr",
                "is: takes a name with no operator, as in is:pr.".into()
            )
        );
        let (at, message) = fails("is:pr,@me");
        assert_eq!(at, "@me");
        assert!(message.starts_with("@me is not a field name."), "{message}");
        assert_eq!(fails("has:labels,2x").0, "2x");
    }

    #[test]
    fn an_error_points_at_bytes_after_wide_characters() {
        let query = "café title:\"crème";
        let error = parse(query).unwrap_err();
        assert_eq!(error.span, 12..query.len());
        assert_eq!(error.to_string(), error.message);
    }
}
