//! The filter language: a query string, close to GitHub's search syntax, read into a tree
//! of conditions. [`parse`] only reads the text. [`Query`], the evaluator, looks up each
//! field in a [`Registry`] and decides what a condition means from the field's type. See
//! `docs/adr/0004-filter-parser-leaves-meaning-to-evaluator.md` for why.
//!
//! ```text
//! is:pr -status:reviewed author:@me updated:<7d label:bug,ui no:assignees "login fails"
//! ```
//!
//! - Spaces mean "and". A `-` in front of a term leaves out what it matches. Commas mean
//!   "or" within one condition.
//! - `FIELD:VALUE` compares a field with a value. `>=`, `<=`, `>` or `<` can go in front
//!   of the value.
//! - `is:pr`, `is:issue` and `is:unit` ask for a kind of item, `is:todo` for an open todo,
//!   and `is:unread` and `is:read` whether it changed since you read it. Any other
//!   `is:NAME` asks whether the yes/no field NAME says yes, as in `is:quiet`.
//! - `has:FIELD` and `no:FIELD` ask whether a field has a value.
//! - On a unit, `todo.`, `issue.`, `pr.` and `merged.` reach its todos, its open issues, its
//!   open pull requests and those merged lately: `pr.draft:no` holds when one of them is no
//!   draft. `all:pr.draft:no` holds when there is one and none is. `has:pr` and `no:issue`
//!   ask whether it has such parts.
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
use unicode_width::UnicodeWidthStr;

use crate::fields::{Context, Field, Item, Kind, Part, Registry, Type, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Filter {
    /// Each one holds: the terms of a query, which spaces split. An empty query is an
    /// empty `And`, which every item passes.
    And(Vec<Filter>),
    /// One or more holds: the values of one condition, which commas split.
    Or(Vec<Filter>),
    /// A `-` in front of a term, or `no:`.
    Not(Box<Filter>),
    /// `all:` in front of a condition on the parts of a unit.
    Every(Box<Filter>),
    Cond(Cond),
}

impl Filter {
    pub fn keys(&self) -> Vec<&Key> {
        self.conds()
            .into_iter()
            .filter_map(|cond| cond.test.key())
            .collect()
    }

    fn conds(&self) -> Vec<&Cond> {
        match self {
            Self::And(filters) | Self::Or(filters) => {
                filters.iter().flat_map(Self::conds).collect()
            }
            Self::Not(inner) | Self::Every(inner) => inner.conds(),
            Self::Cond(cond) => vec![cond],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cond {
    /// The condition as written, without a `-` in front. Each value of `label:bug,ui` is
    /// a condition of its own, and they share the span of the whole.
    pub span: Range<usize>,
    pub test: Test,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Test {
    Kind(Kind),
    /// `is:unread` is true, and `is:read` false.
    Unread(bool),
    /// `is:NAME`: the yes/no field NAME says yes.
    Yes(Key),
    /// `has:FIELD`: the field has a value. `no:FIELD` is a `Not` around it.
    Has(Key),
    Field(Key, Operand),
    /// A plain word, or words in quotes without the quotes.
    Word(String),
}

impl Test {
    pub fn key(&self) -> Option<&Key> {
        match self {
            Self::Yes(key) | Self::Has(key) | Self::Field(key, _) => Some(key),
            Self::Kind(_) | Self::Unread(_) | Self::Word(_) => None,
        }
    }

    fn with_key(&self, key: Key) -> Self {
        match self {
            Self::Yes(_) => Self::Yes(key),
            Self::Has(_) => Self::Has(key),
            Self::Field(_, operand) => Self::Field(key, operand.clone()),
            other => other.clone(),
        }
    }
}

/// The name of a field as written. The evaluator looks it up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub name: String,
    pub span: Range<usize>,
}

impl Key {
    /// The kind of part the name starts with, as `pr` in `pr.draft`, and the field after
    /// the dot. The field is `None` when the name is a kind of part alone, as in `has:pr`.
    pub fn part(&self) -> Option<(Part, Option<Key>)> {
        let (prefix, field) = match self.name.split_once('.') {
            Some((_, "")) => return None,
            Some((prefix, field)) => (prefix, Some(field)),
            None => (self.name.as_str(), None),
        };
        let part = Part::ALL
            .into_iter()
            .find(|part| part.name().eq_ignore_ascii_case(prefix))?;
        let field = field.map(|field| Key {
            // Other parts can have a field of their own called `by`.
            name: if part == Part::Todo && field.eq_ignore_ascii_case("by") {
                "author".to_owned()
            } else {
                field.to_owned()
            },
            span: self.span.end - field.len()..self.span.end,
        });
        Some((part, field))
    }

    pub fn field(&self) -> String {
        match self.part() {
            Some((_, Some(field))) => field.name,
            _ => self.name.clone(),
        }
    }
}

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

impl Error {
    pub fn show(&self, query: &str) -> String {
        let before = query.get(..self.span.start).map_or(0, str::width);
        let under = query.get(self.span.clone()).map_or(0, str::width).max(1);
        format!(
            "{}\n  {query}\n  {}{}",
            self.message,
            " ".repeat(before),
            "^".repeat(under)
        )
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

    fn char_at(&self, at: usize) -> Range<usize> {
        let length = self.query[at..].chars().next().map_or(0, char::len_utf8);
        at..at + length
    }

    fn find(&self, stop: impl Fn(char) -> bool) -> usize {
        self.query[self.at..]
            .find(stop)
            .map_or(self.query.len(), |i| self.at + i)
    }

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
        if name.eq_ignore_ascii_case("all") {
            return self.every(&key);
        }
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

    fn every(&mut self, key: &Key) -> Result<Filter, Error> {
        let start = self.at;
        match self.peek() {
            Some('-') => {
                return Err(error(
                    self.char_at(start),
                    "all: takes a condition with no - in front, as in all:pr.draft:no.",
                ));
            }
            Some(c) if !c.is_whitespace() => {}
            _ => return Err(error(key.span.start..start, needs_value(&key.name))),
        }
        let inner = self.atom()?;
        match &inner {
            Filter::Cond(Cond {
                test: Test::Word(_),
                span,
            }) => Err(error(
                span.clone(),
                "all: goes before a condition on parts, as in all:pr.draft:no.",
            )),
            Filter::Every(_) => Err(error(start..start + 3, "One all: is enough.")),
            _ => Ok(Filter::Every(Box::new(inner))),
        }
    }

    /// `first` is false for a value after a comma.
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

/// Dots and dashes are allowed for plugin fields, such as `plugin.ci-status`.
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
        "all" => format!("{name}: needs a condition right after the colon, as in all:pr.draft:no."),
        _ => format!("{name}: needs a value right after the colon, with no space."),
    }
}

const SEARCHED: [&str; 4] = ["title", "author", "number", "labels"];

#[derive(Clone, Debug)]
pub struct Query {
    root: Node,
}

#[derive(Clone, Debug)]
enum Node {
    All(Vec<Node>),
    Any(Vec<Node>),
    Not(Box<Node>),
    Check(Check),
    Parts {
        part: Part,
        every: bool,
        node: Box<Node>,
    },
}

#[derive(Clone, Debug)]
enum Check {
    Kind(Kind),
    Todo,
    Unread(bool),
    Has(Field),
    Field(Field, Want),
    Word(String, Vec<Field>),
}

#[derive(Clone, Debug)]
enum Want {
    Text { text: String, whole: bool },
    Me,
    Login(String),
    Choice(String),
    Tag(String),
    Number(Op, i64),
    Age(Op, SignedDuration),
    Yes(bool),
    Ref(u64),
}

impl Query {
    pub fn new(query: &str, registry: &Registry) -> Result<Self, Error> {
        Self::compile(&parse(query)?, registry)
    }

    pub fn compile(filter: &Filter, registry: &Registry) -> Result<Self, Error> {
        Ok(Self {
            root: node(filter, registry, None)?,
        })
    }

    pub fn matches(&self, item: Item, cx: &Context) -> bool {
        self.root.matches(item, cx)
    }

    pub fn can_match(&self, kind: Kind) -> bool {
        self.root.kind_decides(kind) != Some(false)
    }

    pub fn passes_every(&self, kind: Kind) -> bool {
        self.root.kind_decides(kind) == Some(true)
    }

    pub fn only_units(&self) -> bool {
        self.can_match(Kind::Unit) && !self.can_match(Kind::Pr) && !self.can_match(Kind::Issue)
    }

    pub fn names_me(&self) -> bool {
        self.root.names_me()
    }

    /// The numbers of the parts of kind `part` of `item`, a unit that the query matches,
    /// that its conditions on such parts pick out: `pr.decision:approved` picks the
    /// approved pull requests, and `has:pr pr.draft:no` those that are not drafts. Empty
    /// when no condition that holds names that kind of part.
    pub fn picks(&self, item: Item, cx: &Context, part: Part) -> Vec<u64> {
        let Some(picked) = self.root.picks(item, cx, part) else {
            return Vec::new();
        };
        let parts = item.parts(part).into_iter().filter_map(Item::number);
        parts.filter(|number| picked.contains(number)).collect()
    }
}

impl Node {
    /// `None` when the node says nothing about parts of kind `part`.
    fn picks(&self, item: Item, cx: &Context, part: Part) -> Option<Vec<u64>> {
        match self {
            Self::All(nodes) => nodes
                .iter()
                .filter_map(|node| node.picks(item, cx, part))
                .reduce(|all, picked| all.into_iter().filter(|n| picked.contains(n)).collect()),
            Self::Any(nodes) => {
                let mut all = Vec::new();
                for node in nodes.iter().filter(|node| node.matches(item, cx)) {
                    all.extend(node.picks(item, cx, part)?);
                }
                Some(all)
            }
            Self::Parts {
                part: named, node, ..
            } if *named == part => Some(
                item.parts(part)
                    .into_iter()
                    .filter(|&one| node.matches(one, cx))
                    .filter_map(Item::number)
                    .collect(),
            ),
            Self::Not(_) | Self::Check(_) | Self::Parts { .. } => None,
        }
    }

    fn matches(&self, item: Item, cx: &Context) -> bool {
        match self {
            Self::All(nodes) => nodes.iter().all(|node| node.matches(item, cx)),
            Self::Any(nodes) => nodes.iter().any(|node| node.matches(item, cx)),
            Self::Not(node) => !node.matches(item, cx),
            Self::Check(check) => check.matches(item, cx),
            Self::Parts { part, every, node } => {
                let parts = item.parts(*part);
                if *every {
                    !parts.is_empty() && parts.iter().all(|&part| node.matches(part, cx))
                } else {
                    parts.iter().any(|&part| node.matches(part, cx))
                }
            }
        }
    }

    fn kind_decides(&self, kind: Kind) -> Option<bool> {
        // In an `All`, one that fails decides; in an `Any`, one that passes.
        let decide = |nodes: &[Node], decides: bool| {
            let mut all = Some(!decides);
            for node in nodes {
                match node.kind_decides(kind) {
                    Some(passes) if passes == decides => return Some(decides),
                    Some(_) => {}
                    None => all = None,
                }
            }
            all
        };
        match self {
            Self::All(nodes) => decide(nodes, false),
            Self::Any(nodes) => decide(nodes, true),
            Self::Not(node) => node.kind_decides(kind).map(|passes| !passes),
            Self::Check(Check::Kind(wanted)) => Some(*wanted == kind),
            Self::Check(Check::Has(field) | Check::Field(field, _)) => {
                (field.only == Some(Kind::Unit) && kind != Kind::Unit).then_some(false)
            }
            Self::Check(Check::Todo) | Self::Parts { .. } => (kind != Kind::Unit).then_some(false),
            Self::Check(_) => None,
        }
    }

    fn names_me(&self) -> bool {
        match self {
            Self::All(nodes) | Self::Any(nodes) => nodes.iter().any(Self::names_me),
            Self::Not(node) | Self::Parts { node, .. } => node.names_me(),
            Self::Check(check) => matches!(check, Check::Field(_, Want::Me)),
        }
    }
}

impl Check {
    fn matches(&self, item: Item, cx: &Context) -> bool {
        match self {
            Self::Kind(kind) => item.kind() == *kind,
            Self::Todo => {
                matches!(item, Item::Unit(unit) if unit.todo().is_some_and(|todo| todo.done.is_none()))
            }
            Self::Unread(unread) => item.is_unread(cx.records) == *unread,
            Self::Has(field) => field.value(item, cx).is_some(),
            Self::Field(field, want) => field
                .value(item, cx)
                .is_some_and(|value| want.holds(&value, cx)),
            Self::Word(word, fields) => {
                let found = |item| {
                    fields.iter().any(|field| {
                        field
                            .value(item, cx)
                            .is_some_and(|value| has_word(&value, word))
                    })
                };
                found(item) || all_parts(item).any(found)
            }
        }
    }
}

fn all_parts<'a>(item: Item<'a>) -> impl Iterator<Item = Item<'a>> {
    Part::ALL.into_iter().flat_map(move |part| item.parts(part))
}

impl Want {
    fn holds(&self, value: &Value, cx: &Context) -> bool {
        match (self, value) {
            (Self::Text { text, whole }, Value::Text(value)) => {
                let value = value.to_lowercase();
                if *whole {
                    value == *text
                } else {
                    value.contains(text.as_str())
                }
            }
            (Self::Me, Value::People(logins)) => logins
                .iter()
                .any(|login| login.eq_ignore_ascii_case(cx.viewer)),
            (Self::Login(wanted), Value::People(logins)) => {
                logins.iter().any(|login| login.to_lowercase() == *wanted)
            }
            (Self::Choice(id), Value::Select(value)) => value == id,
            (Self::Tag(tag), Value::Tags(tags)) => tags.iter().any(|t| t.to_lowercase() == *tag),
            (Self::Number(op, wanted), Value::Number(number)) => compare(*op, number, wanted),
            (Self::Age(op, wanted), Value::Time(at)) => {
                compare(*op, &cx.now.duration_since(*at), wanted)
            }
            (Self::Yes(wanted), Value::YesNo(yes)) => yes == wanted,
            (Self::Ref(number), Value::Refs(numbers)) => numbers.contains(number),
            _ => false,
        }
    }
}

fn compare<T: Ord>(op: Op, value: &T, wanted: &T) -> bool {
    match op {
        Op::Match => value == wanted,
        Op::Lt => value < wanted,
        Op::Le => value <= wanted,
        Op::Gt => value > wanted,
        Op::Ge => value >= wanted,
    }
}

fn has_word(value: &Value, word: &str) -> bool {
    let has = |text: &str| text.to_lowercase().contains(word);
    match value {
        Value::Text(text) => has(text),
        Value::People(texts) | Value::Tags(texts) => texts.iter().any(|text| has(text)),
        Value::Number(number) => format!("#{number}").contains(word),
        _ => false,
    }
}

/// `within` is the kind of part an `all:` around the filter asks about, whose prefix the
/// filter's fields then name.
fn node(filter: &Filter, registry: &Registry, within: Option<Part>) -> Result<Node, Error> {
    let nodes = |filters: &[Filter]| {
        filters
            .iter()
            .map(|filter| node(filter, registry, within))
            .collect::<Result<Vec<_>, _>>()
    };
    Ok(match filter {
        Filter::And(terms) => Node::All(nodes(terms)?),
        Filter::Or(values) => Node::Any(nodes(values)?),
        Filter::Not(inner) => Node::Not(Box::new(node(inner, registry, within)?)),
        Filter::Every(inner) => {
            let part = part_asked(inner)?;
            Node::Parts {
                part,
                every: true,
                node: Box::new(node(inner, registry, Some(part))?),
            }
        }
        Filter::Cond(cond) => match cond.test.key().and_then(Key::part) {
            Some((Part::Todo, None)) if matches!(cond.test, Test::Yes(_)) => {
                Node::Check(Check::Todo)
            }
            Some((_, Some(field))) if within.is_some() => {
                Node::Check(check(&cond.test.with_key(field), registry)?)
            }
            Some((part, field)) if field.is_some() || matches!(cond.test, Test::Has(_)) => {
                let node = match field {
                    Some(field) => Node::Check(check(&cond.test.with_key(field), registry)?),
                    // `has:pr`: one of its pull requests passes a condition that every
                    // item passes.
                    None => Node::All(Vec::new()),
                };
                Node::Parts {
                    part,
                    every: false,
                    node: Box::new(node),
                }
            }
            _ => Node::Check(check(&cond.test, registry)?),
        },
    })
}

fn part_asked(inner: &Filter) -> Result<Part, Error> {
    let mut asked: Option<(Part, &Key)> = None;
    for cond in inner.conds() {
        let key = cond.test.key();
        let Some((part, Some(_))) = key.and_then(Key::part) else {
            let span = key.map_or(&cond.span, |key| &key.span);
            return Err(error(
                span.clone(),
                "all: goes before a condition on parts, as in all:pr.draft:no.",
            ));
        };
        let key = key.expect("a part comes from a key");
        match asked {
            Some((first, named)) if first != part => {
                let message = format!(
                    "all: asks about one kind of part, and {} and {} name two.",
                    named.name, key.name
                );
                return Err(error(key.span.clone(), message));
            }
            Some(_) => {}
            None => asked = Some((part, key)),
        }
    }
    Ok(asked.expect("all: takes a condition").0)
}

fn check(test: &Test, registry: &Registry) -> Result<Check, Error> {
    Ok(match test {
        Test::Kind(kind) => Check::Kind(*kind),
        Test::Unread(unread) => Check::Unread(*unread),
        Test::Has(key) => Check::Has(lookup(key, registry)?.clone()),
        Test::Yes(key) => is_yes(key, registry)?,
        Test::Field(key, operand) => {
            let field = lookup(key, registry)?;
            if field.pending_plugin() {
                return Ok(Check::Has(field.clone()));
            }
            Check::Field(field.clone(), want(field, operand)?)
        }
        Test::Word(word) => Check::Word(
            word.to_lowercase(),
            SEARCHED
                .iter()
                .filter_map(|key| registry.get(key).cloned())
                .collect(),
        ),
    })
}

fn lookup<'r>(key: &Key, registry: &'r Registry) -> Result<&'r Field, Error> {
    registry
        .get(&key.name)
        .ok_or_else(|| error(key.span.clone(), not_a_field(&key.name, registry)))
}

pub fn not_a_field(name: &str, registry: &Registry) -> String {
    if crate::fields::plugin_value(name) {
        return format!("No plugin supplies {name}.");
    }
    let keys = registry.fields().iter().map(|field| field.key.as_str());
    format!("{name} is not a field. The fields are {}.", join(keys))
}

fn is_yes(key: &Key, registry: &Registry) -> Result<Check, Error> {
    let message = match registry.get(&key.name) {
        Some(field) if field.pending_plugin() => return Ok(Check::Has(field.clone())),
        Some(field) if field.ty == Type::YesNo => {
            return Ok(Check::Field(field.clone(), Want::Yes(true)));
        }
        Some(field) => format!(
            "{} is a {} field, and is: takes a yes/no one. Write {}:VALUE.",
            field.key,
            field.ty.name(),
            field.key
        ),
        None if crate::fields::plugin_value(&key.name) => not_a_field(&key.name, registry),
        None => {
            let yes_no = registry
                .fields()
                .iter()
                .filter(|field| field.ty == Type::YesNo)
                .map(|field| field.key.as_str());
            format!(
                "is: takes pr, issue, unit, todo, read, unread or a yes/no field, and {} is none of \
                 them. The yes/no fields are {}.",
                key.name,
                join(yes_no)
            )
        }
    };
    Err(error(key.span.clone(), message))
}

fn want(field: &Field, operand: &Operand) -> Result<Want, Error> {
    let key = &field.key;
    let text = operand.text.as_str();
    let fail = |message: String| Err(error(operand.span.clone(), message));
    match (&field.ty, operand.op) {
        (Type::Number | Type::Scale { .. }, op) => match text.parse() {
            Ok(number) if !operand.quoted => Ok(Want::Number(op, number)),
            _ => fail(format!(
                "{text} is not a whole number, which {key} takes, as in {key}:>=3."
            )),
        },
        (Type::Time, Op::Match) => fail(format!(
            "{key} is a time. Say how long ago with < or >, as in {key}:<7d."
        )),
        (Type::Time, op) => Ok(Want::Age(op, operand.ago()?)),
        (ty, op) if op != Op::Match => fail(format!(
            "{key} is a {} field, and {} compares only numbers and times. Write {key}:VALUE.",
            ty.name(),
            op.symbol()
        )),
        (Type::Text, _) => Ok(Want::Text {
            text: text.to_lowercase(),
            whole: field.is_whole(),
        }),
        (Type::People, _) if operand.is_me() => Ok(Want::Me),
        (Type::People, _) => Ok(Want::Login(
            text.strip_prefix('@').unwrap_or(text).to_lowercase(),
        )),
        (Type::Select(choices), _) => {
            let choice = choices.iter().find(|choice| {
                choice.id.eq_ignore_ascii_case(text) || choice.name.eq_ignore_ascii_case(text)
            });
            match choice {
                Some(choice) => Ok(Want::Choice(choice.id.clone())),
                None => fail(format!(
                    "{key} has no option {text}. Its options are {}.",
                    join(choices.iter().map(|choice| choice.id.as_str()))
                )),
            }
        }
        (Type::Tags, _) => Ok(Want::Tag(text.to_lowercase())),
        (Type::YesNo, _) => match text.to_ascii_lowercase().as_str() {
            "yes" => Ok(Want::Yes(true)),
            "no" => Ok(Want::Yes(false)),
            _ => fail(format!("{key} takes yes or no, not {text}.")),
        },
        (Type::Refs, _) => match text.strip_prefix('#').unwrap_or(text).parse() {
            Ok(number) => Ok(Want::Ref(number)),
            Err(_) => fail(format!(
                "{key} takes the number of a pull request or an issue, as in {key}:108, not \
                 {text}."
            )),
        },
    }
}

fn join<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names.collect::<Vec<_>>().join(", ")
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
                Filter::Every(inner) => format!("all:{}", show(inner)),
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
                Filter::Not(inner) | Filter::Every(inner) => walk(inner, query, out),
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
    fn a_part_of_a_unit_is_a_name_with_a_dot() {
        assert_eq!(tree("pr.draft:no"), "pr.draft:no");
        assert_eq!(tree("has:pr no:issue"), "has:pr & -has:issue");
        assert_eq!(tree("has:issue.assignees"), "has:issue.assignees");
        assert_eq!(tree("-is:pr.draft"), "-yes:pr.draft");
        let Filter::And(terms) = parse("PR.plugin.ci:x").unwrap() else {
            panic!();
        };
        let Filter::Cond(cond) = &terms[0] else {
            panic!();
        };
        let key = cond.test.key().unwrap();
        let (part, field) = key.part().unwrap();
        let field = field.unwrap();
        assert_eq!(
            (part, field.name.as_str(), field.span),
            (Part::Pr, "plugin.ci", 3..12)
        );
        assert_eq!(key.field(), "plugin.ci");
        let key = |name: &str| Key {
            name: name.into(),
            span: 0..name.len(),
        };
        assert_eq!(key("merged").part(), Some((Part::Merged, None)));
        assert_eq!(key("pr.").part(), None, "a dot with nothing after it");
        assert_eq!(key("plugin.ci").part(), None);
        assert_eq!(key("plugin.ci").field(), "plugin.ci");
    }

    #[test]
    fn all_goes_before_one_condition_and_its_commas() {
        assert_eq!(tree("all:pr.draft:no"), "all:pr.draft:no");
        assert_eq!(
            tree("all:pr.label:bug,ui"),
            "all:(pr.label:bug | pr.label:ui)"
        );
        assert_eq!(
            tree("-ALL:has:pr.requested x"),
            "-all:has:pr.requested & word(x)"
        );
        assert_eq!(tree("all:no:issue.assignees"), "all:-has:issue.assignees");
        assert_eq!(tree("all:is:pr.draft"), "all:yes:pr.draft");
        assert_eq!(
            spans("all:pr.title:\"a b\""),
            ["pr.title:\"a b\"", "pr.title", "\"a b\""]
        );
        let keys = parse("all:pr.draft:no").unwrap();
        let keys: Vec<&str> = keys.keys().iter().map(|key| key.name.as_str()).collect();
        assert_eq!(keys, ["pr.draft"]);
    }

    #[test]
    fn all_needs_a_condition_right_after_it() {
        let needs = "all: needs a condition right after the colon, as in all:pr.draft:no.";
        assert_eq!(fails("all:"), ("all:", needs.into()));
        assert_eq!(fails("is:pr all: pr.draft:no"), ("all:", needs.into()));
        assert_eq!(
            fails("all:-pr.draft:yes"),
            (
                "-",
                "all: takes a condition with no - in front, as in all:pr.draft:no.".into()
            )
        );
        let on_parts = "all: goes before a condition on parts, as in all:pr.draft:no.";
        assert_eq!(fails("all:login"), ("login", on_parts.into()));
        assert_eq!(fails("all:\"two words\"").0, "\"two words\"");
        assert_eq!(
            fails("all:all:pr.draft:no"),
            ("all", "One all: is enough.".into())
        );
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

    #[test]
    fn a_filter_lists_the_field_names_it_writes() {
        let filter = parse("is:pr -is:quiet login no:labels effort:>3,<1 is:unread").unwrap();
        let keys: Vec<&str> = filter.keys().iter().map(|key| key.name.as_str()).collect();
        assert_eq!(keys, ["quiet", "labels", "effort", "effort"]);
    }

    #[test]
    fn an_error_shows_carets_under_its_part_of_the_query() {
        let query = "café effortt:>3";
        let error = Query::new(query, &Registry::new([])).unwrap_err();
        let shown = error.show(query);
        let lines: Vec<&str> = shown.lines().collect();
        assert!(lines[0].starts_with("effortt is not a field."), "{shown}");
        assert_eq!(lines[1..], ["  café effortt:>3", "       ^^^^^^^"]);
        let error = parse("\"login").unwrap_err();
        assert_eq!(error.show("\"login").lines().last(), Some("  ^^^^^^"));
    }

    mod eval {
        use std::collections::BTreeMap;

        use jiff::Timestamp;

        use super::super::*;
        use crate::fields::{Context, Item, Registry};
        use crate::model::{Decision, Issue, IssueComment, Pr, ReviewState, Threads};
        use crate::records::{self, Records, STATUS, Seen};
        use crate::rules::{IssueRow, Row};

        fn at(day: i8) -> Timestamp {
            format!("2026-12-{day:02}T12:00:00Z").parse().unwrap()
        }

        fn pr() -> Row {
            Row {
                pr: Pr {
                    number: 7,
                    title: "Fix the Login page".into(),
                    url: String::new(),
                    author: "Ann".into(),
                    base: "main".into(),
                    head: "fix-login".into(),
                    base_oid: String::new(),
                    head_oid: "0123456789abcdef".into(),
                    is_draft: false,
                    is_fork: false,
                    updated_at: at(3),
                    decision: Some(Decision::ChangesRequested),
                    labels: vec!["ui".into()],
                    assignees: vec!["cat".into()],
                    requested: vec!["bob".into()],
                    reviews: Vec::new(),
                    pushed_at: None,
                    checks: None,
                    comments: Vec::new(),
                    threads: Threads::default(),
                    closes: Vec::new(),
                },
                standing: vec![("dan".into(), ReviewState::ChangesRequested)],
                changes_asked: None,
                depends_on: Some(5),
            }
        }

        fn issue() -> IssueRow {
            IssueRow {
                issue: Issue {
                    number: 9,
                    title: "Login fails on Safari".into(),
                    url: String::new(),
                    author: "eve".into(),
                    author_on_team: false,
                    created_at: at(1),
                    updated_at: at(9),
                    milestone: None,
                    labels: vec!["bug".into(), "Safari".into()],
                    assignees: Vec::new(),
                    thumbs_up: 0,
                    comment_count: 4,
                    comments: vec![IssueComment {
                        author: "me".into(),
                        on_team: true,
                        is_bot: false,
                        at: at(8),
                    }],
                    latest: None,
                    fixes: vec![7, 8],
                },
                quiet: true,
            }
        }

        fn passing_with(query: &str, rows: &[Item], records: &Records) -> Vec<u64> {
            let registry = Registry::new([]);
            let query = Query::new(query, &registry).unwrap_or_else(|e| panic!("{query}: {e}"));
            let cx = Context {
                viewer: "me",
                now: at(10),
                records,
                marks: Vec::new(),
            };
            rows.iter()
                .filter(|&&item| query.matches(item, &cx))
                .filter_map(|item| item.number())
                .collect()
        }

        fn passing(query: &str) -> Vec<u64> {
            let (pr, issue) = (pr(), issue());
            passing_with(
                query,
                &[Item::Pr(&pr), Item::Issue(&issue)],
                &Records::default(),
            )
        }

        fn fails(query: &str) -> (&str, String) {
            match Query::new(query, &Registry::new([])) {
                Ok(_) => panic!("{query} compiled"),
                Err(e) => (&query[e.span], e.message),
            }
        }

        #[test]
        fn an_empty_query_passes_everything() {
            assert_eq!(passing(""), [7, 9]);
        }

        #[test]
        fn is_pr_and_is_issue_ask_for_a_kind() {
            assert_eq!(passing("is:pr"), [7]);
            assert_eq!(passing("is:issue"), [9]);
            assert_eq!(passing("-is:pr"), [9]);
            assert_eq!(passing("is:pr,issue"), [7, 9]);
            assert_eq!(passing("is:unit"), [0; 0], "neither is a unit");
            assert_eq!(passing("kind:issue"), [9]);
            assert_eq!(passing("kind:unit"), [0; 0]);
        }

        #[test]
        fn spaces_mean_and_commas_or_and_a_minus_not() {
            assert_eq!(passing("is:pr label:ui"), [7]);
            assert_eq!(passing("is:pr label:bug"), [0; 0]);
            assert_eq!(passing("label:bug,ui"), [7, 9]);
            assert_eq!(passing("-label:bug,ui"), [0; 0]);
            assert_eq!(passing("-label:ui"), [9]);
        }

        #[test]
        fn text_matches_a_part_ignoring_case() {
            assert_eq!(passing("title:login"), [7, 9]);
            assert_eq!(passing("title:\"THE LOGIN\""), [7]);
            assert_eq!(passing("title:safari"), [9]);
            assert_eq!(passing("title:logout"), [0; 0]);
        }

        #[test]
        fn a_branch_matches_whole_ignoring_case() {
            assert_eq!(passing("base:main"), [7]);
            assert_eq!(passing("base:MAIN"), [7]);
            assert_eq!(
                passing("base:mai"),
                [0; 0],
                "a part of a branch is another branch"
            );
            assert_eq!(passing("-base:main"), [9], "an issue has no base");
        }

        #[test]
        fn people_take_a_login_or_at_me() {
            assert_eq!(passing("author:ann"), [7]);
            assert_eq!(passing("author:@ANN"), [7]);
            assert_eq!(passing("author:an"), [0; 0], "a login matches whole");
            assert_eq!(passing("requested:bob reviewed_by:dan assignee:cat"), [7]);
            assert_eq!(passing("involves:@me"), [9], "me commented on #9");
            assert_eq!(passing("involves:dan"), [7], "dan reviewed #7");
            assert_eq!(passing("author:\"@me\""), [0; 0], "in quotes it is a login");
        }

        #[test]
        fn a_select_field_matches_an_option_by_id_or_name() {
            assert_eq!(passing("status:changes_requested"), [7]);
            assert_eq!(passing("status:\"Changes Requested\""), [7]);
            assert_eq!(passing("status:FIX_OPEN"), [9]);
            assert_eq!(passing("status:reviewed,fix_open"), [9]);
            assert_eq!(passing("-status:reviewed"), [7, 9]);
        }

        #[test]
        fn tags_match_one_tag_whole_ignoring_case() {
            assert_eq!(passing("label:safari"), [9]);
            assert_eq!(passing("label:saf"), [0; 0]);
            assert_eq!(passing("label:\"Safari\""), [9]);
        }

        #[test]
        fn numbers_take_each_operator() {
            assert_eq!(passing("comments:4"), [9]);
            assert_eq!(passing("comments:>3"), [9]);
            assert_eq!(passing("comments:>4"), [0; 0]);
            assert_eq!(passing("comments:>=4"), [9]);
            assert_eq!(passing("comments:<4"), [0; 0]);
            assert_eq!(passing("comments:<=4"), [9]);
            assert_eq!(passing("number:<8"), [7]);
            assert_eq!(
                passing("comments:<5"),
                [9],
                "a pull request has no comment count"
            );
        }

        #[test]
        fn times_compare_how_long_ago() {
            assert_eq!(passing("updated:<7d"), [9]);
            assert_eq!(passing("updated:<=7d"), [7, 9]);
            assert_eq!(passing("updated:>1d"), [7]);
            assert_eq!(passing("updated:>=1d"), [7, 9]);
            assert_eq!(passing("updated:<25h"), [9]);
            assert_eq!(passing("updated:<1w"), [9]);
            assert_eq!(passing("updated:<30min"), [0; 0]);
        }

        #[test]
        fn a_yes_no_field_takes_is_or_yes_or_no() {
            assert_eq!(passing("is:quiet"), [9]);
            assert_eq!(passing("quiet:yes"), [9]);
            assert_eq!(passing("quiet:NO"), [0; 0]);
            assert_eq!(passing("-is:quiet"), [7]);
            assert_eq!(passing("is:draft"), [0; 0]);
            assert_eq!(passing("draft:no"), [7], "an issue has no draft field");
            assert_eq!(passing("-is:draft"), [7, 9]);
        }

        #[test]
        fn refs_take_a_number() {
            assert_eq!(passing("fixes:7"), [9]);
            assert_eq!(passing("fix:#8"), [9]);
            assert_eq!(passing("fixes:6"), [0; 0]);
            assert_eq!(passing("depends_on:5"), [7]);
        }

        #[test]
        fn has_and_no_ask_whether_a_field_has_a_value() {
            assert_eq!(passing("has:assignees"), [7]);
            assert_eq!(passing("no:assignees"), [9]);
            assert_eq!(passing("has:fixes"), [9]);
            assert_eq!(passing("no:note"), [7, 9]);
            assert_eq!(
                passing("has:draft"),
                [7],
                "a yes/no field always has a value"
            );
        }

        #[test]
        fn plain_words_search_title_author_number_and_labels_one_by_one() {
            assert_eq!(passing("login"), [7, 9]);
            assert_eq!(
                passing("LOGIN safari"),
                [9],
                "Safari in the title and a label"
            );
            assert_eq!(passing("ann"), [7], "the author");
            assert_eq!(passing("bug"), [9], "a label");
            assert_eq!(passing("#7"), [7]);
            assert_eq!(passing("9"), [9]);
            assert_eq!(passing("\"login page\""), [7], "quotes make a phrase");
            assert_eq!(passing("page login"), [7], "words in any order");
            assert_eq!(passing("-login"), [0; 0]);
        }

        #[test]
        fn is_unread_was_and_changed_read_the_inbox() {
            let (pr, issue) = (pr(), issue());
            let rows = [Item::Pr(&pr), Item::Issue(&issue)];
            let mut records = Records::default();
            let pull = records::Kind::Pr;
            let status = |id: &str| Seen::from([(STATUS.to_owned(), id.into())]);
            records.observe(pull, &[7], &[(7, status("author_responded"))], at(1));
            records.observe(
                records::Kind::Issue,
                &[9],
                &[(9, status("fix_open"))],
                at(1),
            );
            let passing = |query, records: &Records| passing_with(query, &rows, records);
            assert_eq!(passing("is:unread", &records), [0; 0], "the first read");
            assert_eq!(passing("is:read", &records), [7, 9]);
            records.observe(pull, &[7], &[(7, status("changes_requested"))], at(9));
            assert_eq!(passing("is:unread", &records), [7]);
            assert_eq!(passing("is:read", &records), [9]);
            assert_eq!(passing("was:author_responded", &records), [7]);
            assert_eq!(passing("was:\"Author Responded\"", &records), [7]);
            assert_eq!(passing("has:was", &records), [7]);
            assert_eq!(passing("changed:<2d", &records), [7]);
            assert_eq!(passing("changed:<1d", &records), [0; 0]);
            records.mark(7, true, at(10));
            assert_eq!(passing("is:unread", &records), [0; 0]);
            assert_eq!(passing("was:author_responded", &records), [0; 0]);
            assert_eq!(
                passing("changed:<2d", &records),
                [7],
                "it still changed then"
            );
        }

        #[test]
        fn a_query_knows_which_kinds_it_can_pass() {
            let registry = Registry::new([]);
            let kinds = |query: &str| {
                let query = Query::new(query, &registry).unwrap();
                (query.can_match(Kind::Pr), query.can_match(Kind::Issue))
            };
            assert_eq!(kinds(""), (true, true));
            assert_eq!(kinds("label:bug"), (true, true));
            assert_eq!(kinds("is:pr label:bug"), (true, false));
            assert_eq!(kinds("-is:pr"), (false, true));
            assert_eq!(kinds("is:pr,issue"), (true, true));
            assert_eq!(kinds("is:pr is:issue"), (false, false));
            assert_eq!(kinds("is:pr,unit"), (true, false));
            assert_eq!(kinds("-is:issue,unit"), (true, false));
            assert_eq!(kinds("-label:bug"), (true, true));
            assert_eq!(
                kinds("pr.draft:no"),
                (false, false),
                "only a unit has parts"
            );
            assert_eq!(kinds("all:pr.draft:no"), (false, false));
            assert_eq!(kinds("has:pr,issue"), (false, false));
            assert_eq!(kinds("-has:pr"), (true, true));
            let unit = Query::new("is:unit pr.draft:no", &registry).unwrap();
            assert!(unit.can_match(Kind::Unit));
        }

        #[test]
        fn a_condition_on_parts_holds_for_units_only() {
            assert_eq!(
                passing("pr.author:ann"),
                [0; 0],
                "a pull request has no parts"
            );
            assert_eq!(passing("has:pr"), [0; 0]);
            assert_eq!(passing("all:pr.draft:no"), [0; 0], "all: needs a part");
            assert_eq!(passing("-has:issue.assignees"), [7, 9]);
            assert_eq!(passing("no:merged"), [7, 9]);
        }

        #[test]
        fn a_field_after_a_part_is_looked_up_like_any_other() {
            let (at, message) = fails("is:unit pr.efort:3");
            assert_eq!(at, "efort");
            assert!(message.starts_with("efort is not a field."), "{message}");
            assert_eq!(fails("has:issue.nope").0, "nope");
            assert_eq!(fails("has:todo.nope").0, "nope");
            assert_eq!(fails("is:issue.todo").0, "todo");
            assert_eq!(fails("issue.by:@me").0, "by");
            assert_eq!(
                fails("pr.draft:maybe"),
                ("maybe", "draft takes yes or no, not maybe.".into())
            );
            assert_eq!(fails("is:pr.status").0, "status");
            assert_eq!(fails("pr:x").0, "pr", "a kind of part is not a field");
            assert_eq!(fails("pr.:x").0, "pr.");
        }

        #[test]
        fn all_takes_conditions_on_one_kind_of_part() {
            let on_parts = "all: goes before a condition on parts, as in all:pr.draft:no.";
            assert_eq!(fails("all:labels:bug"), ("labels", on_parts.into()));
            assert_eq!(fails("all:has:pr"), ("pr", on_parts.into()));
            assert_eq!(fails("all:is:unread"), ("is:unread", on_parts.into()));
            assert_eq!(
                fails("all:has:pr.requested,issue.assignees"),
                (
                    "issue.assignees",
                    "all: asks about one kind of part, and pr.requested and issue.assignees \
                     name two."
                        .into()
                )
            );
            assert!(Query::new("all:has:pr.requested,pr.assignees", &Registry::new([])).is_ok());
        }

        #[test]
        fn a_query_knows_whether_it_asks_for_the_viewer() {
            let registry = Registry::new([]);
            let names_me = |query: &str| Query::new(query, &registry).unwrap().names_me();
            assert!(names_me("involves:@me"));
            assert!(names_me("is:pr -author:ann,@me"));
            assert!(!names_me("author:ann \"@me\" title:@me"));
        }

        #[test]
        fn a_field_that_does_not_exist_is_an_error_that_lists_the_fields() {
            let (at, message) = fails("is:pr effortt:>3");
            assert_eq!(at, "effortt");
            assert!(
                message.starts_with("effortt is not a field. The fields are number, kind, title,"),
                "{message}"
            );
            assert!(message.contains(", involves, labels,"), "{message}");
            assert_eq!(fails("has:effort").0, "effort");
            assert_eq!(fails("-no:effort").0, "effort");
            let registry = Registry::new([("ci", 'c')]);
            let message = Query::new("x:1", &registry).unwrap_err().message;
            assert!(message.ends_with(", plugin.ci."), "{message}");
            assert!(Query::new("plugin.ci:✓", &registry).is_ok());
        }

        #[test]
        fn is_takes_a_kind_read_unread_or_a_yes_no_field() {
            let (part, message) = fails("is:open");
            assert_eq!(part, "open");
            assert!(
                message.starts_with(
                    "is: takes pr, issue, unit, todo, read, unread or a yes/no field, and open is \
                     none of them. The yes/no fields are draft, "
                ),
                "{message}"
            );
            assert!(message.contains(", quiet"), "{message}");
            assert_eq!(
                fails("-is:status"),
                (
                    "status",
                    "status is a select field, and is: takes a yes/no one. Write status:VALUE."
                        .into()
                )
            );
        }

        #[test]
        fn only_numbers_and_times_take_an_operator() {
            for (query, at, ty) in [
                ("title:>a", ">a", "text"),
                ("author:<=ann", "<=ann", "people"),
                ("status:>reviewed", ">reviewed", "select"),
                ("label:>=bug", ">=bug", "tags"),
                ("quiet:<yes", "<yes", "yes/no"),
                ("fixes:>7", ">7", "refs"),
            ] {
                let (part, message) = fails(query);
                assert_eq!(part, at, "{query}");
                let key = &query[..query.find(':').unwrap()];
                let key = if key == "label" { "labels" } else { key };
                let op = Op::WRITTEN
                    .into_iter()
                    .find(|op| at.starts_with(op.symbol()))
                    .unwrap();
                assert_eq!(
                    message,
                    format!(
                        "{key} is a {ty} field, and {} compares only numbers and times. Write \
                         {key}:VALUE.",
                        op.symbol()
                    ),
                    "{query}"
                );
            }
        }

        #[test]
        fn a_value_its_field_cannot_take_says_so() {
            assert_eq!(
                fails("comments:>three"),
                (
                    ">three",
                    "three is not a whole number, which comments takes, as in comments:>=3.".into()
                )
            );
            assert_eq!(
                fails("comments:\"3\"").0,
                "\"3\"",
                "a number in quotes is text"
            );
            assert_eq!(
                fails("updated:7d"),
                (
                    "7d",
                    "updated is a time. Say how long ago with < or >, as in updated:<7d.".into()
                )
            );
            assert_eq!(
                fails("changed:<1y"),
                (
                    "<1y",
                    "1y is not a time before now. Write a number and min, h, d or w, as in 7d."
                        .into()
                )
            );
            let (part, message) = fails("status:reviewd");
            assert_eq!(part, "reviewd");
            assert_eq!(
                message,
                "status has no option reviewd. Its options are not_reviewed, review_requested, \
                 changes_requested, author_responded, review_addressed, reviewed, new, assigned, \
                 answered, needs_reply, fix_open."
            );
            assert_eq!(
                fails("quiet:maybe"),
                ("maybe", "quiet takes yes or no, not maybe.".into())
            );
            assert_eq!(
                fails("fixes:abc"),
                (
                    "abc",
                    "fixes takes the number of a pull request or an issue, as in fixes:108, \
                     not abc."
                        .into()
                )
            );
            assert_eq!(fails("label:bug status:x,reviewed").0, "x", "after a comma");
        }

        #[test]
        fn a_plugin_mark_matches_whole() {
            let row = pr();
            let shown = BTreeMap::from([(
                7,
                crate::plugins::Shown {
                    mark: Some('✓'),
                    ..Default::default()
                },
            )]);
            let registry = Registry::new([("ci", 'c')]);
            let records = Records::default();
            let cx = Context {
                viewer: "me",
                now: at(10),
                records: &records,
                marks: vec![("ci", &shown)],
            };
            let passes = |query| {
                Query::new(query, &registry)
                    .unwrap()
                    .matches(Item::Pr(&row), &cx)
            };
            assert!(passes("plugin.ci:✓"));
            assert!(passes("has:plugin.ci"));
            assert!(!passes("plugin.ci:x"));
        }
    }
}
