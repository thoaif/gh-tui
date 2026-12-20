use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::computed::{self, Extra};
use crate::fields::{Context, Item, Kind, Registry};
use crate::filter::{self, Filter, Op, Query, Test};
use crate::records::{FieldValue, Seen, is_issue_basis};

const MOST_CONDITIONS: usize = 6;

pub struct Hand<'a> {
    pub number: u64,
    pub kind: Kind,
    pub kept: &'a FieldValue,
}

pub struct Suggestion {
    pub kind: Kind,
    pub from: String,
    pub to: String,
    pub numbers: Vec<u64>,
    pub gave: Option<(usize, String)>,
    pub others: usize,
    pub conditions: Vec<(String, usize, usize)>,
    pub rule: Option<(Extra, Vec<u64>)>,
}

pub fn hands<'a>(
    fields: &'a BTreeMap<u64, BTreeMap<String, FieldValue>>,
    field: &str,
) -> Vec<Hand<'a>> {
    let kept = fields.iter().filter_map(|(&number, values)| {
        let kept = values.get(field)?;
        let changed = kept.rules_said.as_deref() != kept.v.as_str();
        (changed && !kept.seen.is_empty() && kept.v.is_string()).then(|| Hand {
            number,
            kind: if is_issue_basis(&kept.basis) {
                Kind::Issue
            } else {
                Kind::Pr
            },
            kept,
        })
    });
    kept.collect()
}

pub fn suggest(
    field: &computed::Field,
    registry: &Registry,
    hands: &[Hand],
    items: &[Item],
    cx: &Context,
) -> Vec<Suggestion> {
    let mut groups: BTreeMap<(u8, String, String), Vec<&Hand>> = BTreeMap::new();
    for hand in hands {
        let from = hand.kept.rules_said.clone().unwrap_or_default();
        let to = hand.kept.v.as_str().unwrap_or_default().to_owned();
        let kind = u8::from(hand.kind == Kind::Issue);
        groups.entry((kind, from, to)).or_default().push(hand);
    }
    let mut suggestions = Vec::new();
    for ((kind, from, to), group) in groups {
        let kind = if kind == 1 { Kind::Issue } else { Kind::Pr };
        let others: Vec<Seen> = items
            .iter()
            .filter(|item| item.kind() == kind)
            .filter(|&&item| field.by_hand(item, cx).is_none())
            .filter(|&&item| field.rules_say(item, cx) == Some(from.as_str()))
            .map(|&item| field.seen(item, cx))
            .collect();
        let held: Vec<BTreeSet<String>> = group
            .iter()
            .map(|hand| conditions(&hand.kept.seen))
            .collect();
        let now: Vec<BTreeSet<String>> = others.iter().map(conditions).collect();
        let mut counted: Vec<(String, usize, usize)> = held
            .iter()
            .flatten()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|cond| {
                let on = held.iter().filter(|set| set.contains(cond)).count();
                let off = now.iter().filter(|set| set.contains(cond)).count();
                (cond.clone(), on, off)
            })
            .filter(|&(_, on, _)| on * 2 >= group.len())
            .collect();
        let rate = |count: usize, of: usize| count as f64 / of.max(1) as f64;
        let score = |&(_, on, off): &(String, usize, usize)| {
            rate(on, group.len()) - rate(off, others.len())
        };
        counted.sort_by(|a, b| score(b).total_cmp(&score(a)).then(a.0.cmp(&b.0)));
        let gave = field.rules.iter().enumerate().find(|(_, rule)| {
            let Ok(when) = filter::parse(&rule.when) else {
                return false;
            };
            rule.then == from
                && group
                    .iter()
                    .all(|hand| holds(&when, kind, &hand.kept.seen, registry) == Some(true))
        });
        let gave = gave.map(|(at, rule)| (at + 1, rule.when.clone()));
        let base = gave.as_ref().map(|(_, when)| computed::conditions(when));
        let new = |cond: &str| {
            base.as_ref()
                .is_none_or(|base| !base.iter().any(|b| b == cond))
        };
        let best = counted.iter().find(|(cond, on, off)| {
            *on == group.len() && new(cond) && score(&(cond.clone(), *on, *off)) > 0.0
        });
        let best = best.filter(|_| !others.is_empty());
        let rule = best.and_then(|(cond, _, _)| {
            let mut when = match &gave {
                Some((_, when)) => vec![when.clone()],
                None => vec![kind_term(kind).to_owned()],
            };
            when.push(cond.clone());
            let first = field.extra_at(&from);
            let gave_at = gave
                .as_ref()
                .map_or(field.rules.len(), |(place, _)| place - 1);
            let seen: Vec<&Seen> = group.iter().map(|hand| &hand.kept.seen).collect();
            for rule in &field.rules[first.unwrap_or(gave_at).min(gave_at)..gave_at] {
                if rule.then == from || rule.then == to {
                    continue;
                }
                let failed = computed::conditions(&rule.when).into_iter().find(|term| {
                    filter::parse(term).is_ok_and(|term| {
                        seen.iter()
                            .all(|seen| holds(&term, kind, seen, registry) == Some(false))
                    })
                });
                if let Some(term) = failed {
                    when.push(negated(&term));
                }
            }
            let extra = Extra {
                before: from.clone(),
                when: when.join(" "),
                then: to.clone(),
            };
            let changes = changes(field, registry, &extra, kind, items, cx)?;
            Some((extra, changes))
        });
        counted.truncate(MOST_CONDITIONS);
        suggestions.push(Suggestion {
            kind,
            numbers: group.iter().map(|hand| hand.number).collect(),
            from,
            to,
            gave,
            others: others.len(),
            conditions: counted,
            rule,
        });
    }
    suggestions
}

pub fn report(field: &computed::Field, suggestions: &[Suggestion]) -> String {
    let mut out = String::new();
    let count: usize = suggestions.iter().map(|s| s.numbers.len()).sum();
    if count == 0 {
        let _ = writeln!(
            out,
            "Nothing set by hand on {} changed what its rules gave and kept what they read.",
            field.key
        );
        return out;
    }
    let _ = writeln!(
        out,
        "{count} value{} of {} set by hand. These rules are only suggestions: gh-tui applies \
         none of them.",
        if count == 1 { "" } else { "s" },
        field.key
    );
    for suggestion in suggestions {
        let noun = match suggestion.kind {
            Kind::Issue => "issue",
            _ => "pull request",
        };
        let numbers: Vec<String> = suggestion.numbers.iter().map(|n| format!("#{n}")).collect();
        let (from, to) = (
            field.name_of(&suggestion.from),
            field.name_of(&suggestion.to),
        );
        let _ = writeln!(
            out,
            "\n{from} → {to}, on {} {noun}{}: {}",
            numbers.len(),
            if numbers.len() == 1 { "" } else { "s" },
            numbers.join(", ")
        );
        if let Some((place, when)) = &suggestion.gave {
            let _ = writeln!(out, "  Rule {place} gave {from}: {when}");
        }
        let width = suggestion
            .conditions
            .iter()
            .map(|(cond, _, _)| cond.len())
            .max()
            .unwrap_or(0)
            .max("Condition".len());
        let _ = writeln!(
            out,
            "  {:<width$}  {:>8}  {:>8}",
            "Condition", "yours", "others"
        );
        for (cond, on, off) in &suggestion.conditions {
            let yours = format!("{on} of {}", suggestion.numbers.len());
            let others = format!("{off} of {}", suggestion.others);
            let _ = writeln!(out, "  {cond:<width$}  {yours:>8}  {others:>8}");
        }
        let _ = writeln!(
            out,
            "  The others are the open {noun}s the rules give {from} now, with nothing set by hand."
        );
        match &suggestion.rule {
            Some((extra, changes)) => {
                let numbers: Vec<String> = changes.iter().map(|n| format!("#{n}")).collect();
                let _ = writeln!(
                    out,
                    "  A rule to try. It would change {} open {noun}{} now{}{}",
                    changes.len(),
                    if changes.len() == 1 { "" } else { "s" },
                    if changes.is_empty() { "" } else { ": " },
                    numbers.join(", ")
                );
                let _ = writeln!(out, "\n    [[field.{}.extra]]", field.key);
                let _ = writeln!(out, "    before = \"{}\"", extra.before);
                let _ = writeln!(out, "    when = '{}'", extra.when);
                let _ = writeln!(out, "    then = \"{}\"", extra.then);
            }
            None if suggestion.others == 0 => {
                let _ = writeln!(
                    out,
                    "  No rule to try: no open {noun} has {from} now, to tell these apart from."
                );
            }
            None => {
                let _ = writeln!(
                    out,
                    "  No rule to try: no condition held on all of them and holds on fewer of the \
                     others. When the reason takes reading, set a field of your own that rules \
                     read, as addressed is."
                );
            }
        }
    }
    out
}

fn conditions(seen: &Seen) -> BTreeSet<String> {
    let mut conds = BTreeSet::new();
    for (key, value) in seen {
        let cond = match value {
            serde_json::Value::Null => format!("no:{key}"),
            serde_json::Value::Bool(yes) => format!("{key}:{}", if *yes { "yes" } else { "no" }),
            serde_json::Value::String(id) if id.contains([' ', ',', '"']) => {
                format!("{key}:\"{}\"", id.replace('"', ""))
            }
            serde_json::Value::String(id) => format!("{key}:{id}"),
            serde_json::Value::Number(n) => format!("{key}:{n}"),
            serde_json::Value::Array(_) | serde_json::Value::Object(_) => format!("has:{key}"),
        };
        conds.insert(cond);
    }
    conds
}

fn holds(filter: &Filter, kind: Kind, seen: &Seen, registry: &Registry) -> Option<bool> {
    match filter {
        Filter::And(filters) => {
            let mut all = Some(true);
            for filter in filters {
                match holds(filter, kind, seen, registry) {
                    Some(false) => return Some(false),
                    Some(true) => {}
                    None => all = None,
                }
            }
            all
        }
        Filter::Or(filters) => {
            let mut any = Some(false);
            for filter in filters {
                match holds(filter, kind, seen, registry) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => any = None,
                }
            }
            any
        }
        Filter::Not(inner) => holds(inner, kind, seen, registry).map(|holds| !holds),
        Filter::Every(_) => None,
        Filter::Cond(cond) => {
            let value = |key: &filter::Key| {
                if key.part().is_some() {
                    return None;
                }
                seen.get(&registry.get(&key.name)?.key)
            };
            match &cond.test {
                Test::Kind(wanted) => Some(*wanted == kind),
                Test::Has(key) => {
                    let value = value(key)?;
                    Some(!value.is_null() && value.as_array().is_none_or(|list| !list.is_empty()))
                }
                Test::Yes(key) => value(key)?.as_bool(),
                Test::Field(key, operand) => {
                    let value = value(key)?;
                    let text = operand.text.to_lowercase();
                    match value {
                        serde_json::Value::Null => Some(false),
                        serde_json::Value::Bool(yes) => Some(*yes == (text == "yes")),
                        serde_json::Value::String(id) if operand.op == Op::Match => {
                            Some(id.to_lowercase() == text)
                        }
                        serde_json::Value::Number(n) => {
                            let (n, wanted) = (n.as_i64()?, text.parse::<i64>().ok()?);
                            Some(match operand.op {
                                Op::Match => n == wanted,
                                Op::Lt => n < wanted,
                                Op::Le => n <= wanted,
                                Op::Gt => n > wanted,
                                Op::Ge => n >= wanted,
                            })
                        }
                        serde_json::Value::Array(list) if !operand.is_me() => {
                            Some(list.iter().any(|one| {
                                one.as_str().is_some_and(|one| one.to_lowercase() == text)
                            }))
                        }
                        _ => None,
                    }
                }
                Test::Unread(_) | Test::Word(_) => None,
            }
        }
    }
}

fn negated(term: &str) -> String {
    if let Some(rest) = term.strip_prefix('-') {
        rest.to_owned()
    } else if let Some(rest) = term.strip_prefix("no:") {
        format!("has:{rest}")
    } else if let Some(rest) = term.strip_prefix("has:") {
        format!("no:{rest}")
    } else {
        format!("-{term}")
    }
}

fn kind_term(kind: Kind) -> &'static str {
    match kind {
        Kind::Issue => "is:issue",
        _ => "is:pr",
    }
}

fn changes(
    field: &computed::Field,
    registry: &Registry,
    extra: &Extra,
    kind: Kind,
    items: &[Item],
    cx: &Context,
) -> Option<Vec<u64>> {
    let query = Query::new(&extra.when, registry).ok()?;
    let at = field.extra_at(&extra.before)?;
    let changed = items
        .iter()
        .filter(|item| item.kind() == kind)
        .filter(|&&item| {
            let first = field.rule(item, cx).map(|(place, _)| place - 1);
            query.matches(item, cx)
                && first.is_none_or(|first| first >= at)
                && field.rules_say(item, cx) != Some(extra.then.as_str())
        });
    Some(changed.filter_map(|item| item.number()).collect())
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;
    use crate::config::Config;
    use crate::records::Records;
    use crate::rules::{self, Row};

    fn now() -> Timestamp {
        "2026-12-08T09:00:00Z".parse().unwrap()
    }

    fn rows() -> Vec<Row> {
        let pages = include_str!("../tests/fixtures/rocket.json");
        let snapshot = crate::github::parse("acme/rocket", pages, now()).unwrap();
        rules::rows(&snapshot, &Config::default().rules("acme/rocket"))
    }

    #[test]
    fn a_change_made_by_hand_finds_what_held_on_it_and_not_on_the_others() {
        let rules = Config::default().rules("acme/rocket");
        let field = rules.computed.get("status").unwrap();
        let registry = Registry::new([]).with_computed(rules.computed.fields());
        let mut rows = rows();
        let row = rows.iter_mut().find(|row| row.pr.number == 103).unwrap();
        row.pr.requested = vec!["dee".into()];
        let items: Vec<Item> = rows.iter().map(Item::Pr).collect();
        let at = |number: u64| {
            *items
                .iter()
                .find(|item| item.number() == Some(number))
                .unwrap()
        };
        let mut records = Records::default();
        let cx = Context {
            viewer: "ann",
            now: now(),
            records: &Records::default(),
            marks: Vec::new(),
        };
        assert_eq!(field.rules_say(at(105), &cx), Some("changes_requested"));
        assert_eq!(field.rules_say(at(103), &cx), Some("changes_requested"));
        let kept = FieldValue {
            v: "reviewed".into(),
            by: "ann".into(),
            at: now(),
            basis: crate::records::basis(&at(105).pr().unwrap().pr),
            until: "never".into(),
            why: None,
            rules_said: None,
            seen: BTreeMap::new(),
        };
        let kept = field.set_by_hand(at(105), &cx, kept).unwrap();
        records.set_field(105, "status", Some(kept));
        let hands = hands(&records.fields, "status");
        assert_eq!(hands.len(), 1);
        let cx = Context {
            records: &records,
            ..cx
        };
        let found = suggest(field, &registry, &hands, &items, &cx);
        let [one] = &found[..] else {
            panic!("one change: {}", found.len());
        };
        assert_eq!(
            (one.from.as_str(), one.to.as_str()),
            ("changes_requested", "reviewed")
        );
        assert_eq!(
            (one.numbers.clone(), one.others),
            (vec![105], 1),
            "#103 is the other"
        );
        assert_eq!(
            one.gave,
            Some((4, "is:pr decision:changes_requested".to_owned()))
        );
        assert_eq!(
            one.conditions[0],
            ("no:requested".to_owned(), 1, 0),
            "it held on #105 and not on #103"
        );
        assert!(
            one.conditions
                .contains(&("decision:changes_requested".to_owned(), 1, 1))
        );
        let (rule, changes) = one.rule.as_ref().expect("a rule to try");
        assert_eq!(rule.before, "changes_requested");
        assert_eq!(rule.then, "reviewed");
        assert_eq!(
            rule.when, "is:pr decision:changes_requested no:requested -responded:yes",
            "it goes above the rule of author_responded, which must not match"
        );
        assert_eq!(changes, &[105], "#103 has a review requested");

        let report = report(field, &found);
        assert!(
            report.starts_with("1 value of status set by hand. These rules are only suggestions:"),
            "{report}"
        );
        assert!(report.contains("\nChanges Requested → Reviewed, on 1 pull request: #105\n"));
        assert!(
            report.contains("  Rule 4 gave Changes Requested: is:pr decision:changes_requested\n")
        );
        assert!(
            report.contains("\n  no:requested                  1 of 1    0 of 1\n"),
            "{report}"
        );
        assert!(report.contains(
            "\n    when = 'is:pr decision:changes_requested no:requested -responded:yes'\n"
        ));
        assert!(report.contains("It would change 1 open pull request now: #105\n"));
    }

    #[test]
    fn values_that_agree_with_the_rules_or_keep_nothing_teach_nothing() {
        let mut records = Records::default();
        let value = |v: &str, said: Option<&str>, seen: bool| FieldValue {
            v: v.into(),
            by: "ann".into(),
            at: now(),
            basis: "issue.0".into(),
            until: "change".into(),
            why: None,
            rules_said: said.map(str::to_owned),
            seen: if seen {
                BTreeMap::from([("last_word".to_owned(), "outside".into())])
            } else {
                BTreeMap::new()
            },
        };
        records.set_field(
            72,
            "status",
            Some(value("answered", Some("needs_reply"), true)),
        );
        records.set_field(
            81,
            "status",
            Some(value("assigned", Some("assigned"), true)),
        );
        records.set_field(
            85,
            "status",
            Some(value("answered", Some("assigned"), false)),
        );
        let hands = hands(&records.fields, "status");
        let numbers: Vec<(u64, Kind)> = hands.iter().map(|hand| (hand.number, hand.kind)).collect();
        assert_eq!(numbers, [(72, Kind::Issue)]);
    }
}
