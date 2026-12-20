use std::collections::BTreeMap;

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use serde_json::{Value as Json, json};

use super::picker::Purpose;
use super::text::{fit, wrap};
use super::{App, Tone, ago};
use crate::computed::{self, HandState};
use crate::fields::{Context, Item, Kind, Type, Value};
use crate::plugins;
use crate::records::FieldValue;
use crate::stored::{self, Setting, StoredField, Until, Watched};

const LABEL: usize = 12;
const NOTE_WIDTH: usize = 60;
const NOTE_LINES: usize = 3;
const MOST_STEPS: i64 = 20;

impl App {
    pub(super) fn item_of(&self, number: u64) -> Option<Item<'_>> {
        match self.row(number) {
            Some(row) => Some(Item::Pr(row)),
            None => self.issue_row(number).map(Item::Issue),
        }
    }

    fn settable(&self, kind: Kind) -> Vec<StoredField> {
        let all = stored::all_settable(&self.stored, &self.rules.computed);
        all.into_iter()
            .filter(|field| field.only.is_none_or(|only| only == kind))
            .filter(|field| !values(field, kind, &self.rules.computed).is_empty())
            .collect()
    }

    pub(super) fn open_fields(&mut self) {
        let Some(item) = self.target().and_then(|id| self.item(id)) else {
            return;
        };
        let Some(number) = item.number() else { return };
        let fields = self.settable(item.kind());
        if fields.is_empty() {
            self.toast(format!("#{number} has no field to set"), Tone::Info);
            return;
        }
        let cx = self.context(&self.records);
        let mut items = Vec::new();
        let mut until = BTreeMap::new();
        let mut current = None;
        for field in &fields {
            let key = field.key.as_str();
            let kept = self.records.field(number, key);
            let lasts = kept.and_then(|kept| kept.until.parse().ok());
            until.insert(field.key.clone(), lasts.unwrap_or(field.until));
            let rules = self.rules.computed.get(key).filter(|_| field.by_hand);
            let now = self.now_of(field, item, &cx);
            let said = rules.and_then(|rules| rules.rules_say(item, &cx));
            let by_hand = rules.and_then(|rules| rules.by_hand(item, &cx)).is_some();
            for (id, name) in values(field, item.kind(), &self.rules.computed) {
                let mut detail = key.to_owned();
                if now.as_deref() == Some(id.as_str()) {
                    detail.push_str(if by_hand { ", set by hand" } else { ", now" });
                }
                if by_hand && said == Some(id.as_str()) {
                    detail.push_str(", what the rules say");
                }
                let value = json!({ "key": key, "v": id });
                if current.is_none() && now.as_deref() == Some(id.as_str()) {
                    current = Some(value.clone());
                }
                items.push(plugins::Item {
                    label: name,
                    detail,
                    value,
                });
            }
            let (label, detail) = match rules {
                Some(rules) => {
                    let said = said.map_or("nothing", |id| rules.name_of(id));
                    ("↺ Back to the rules", format!("{key}, gives {said}"))
                }
                None => ("✕ No value", key.to_owned()),
            };
            items.push(plugins::Item {
                label: label.to_owned(),
                detail,
                value: json!({ "key": key, "v": null }),
            });
        }
        let purpose = Purpose::Fields { number, until };
        self.open_picker(purpose, &format!("Fields of #{number}"), items);
        if let (Some(picker), Some(current)) = (&mut self.picker, current) {
            picker.select_value(&current);
        }
        self.detail_open = true;
    }

    fn now_of(&self, field: &StoredField, item: Item, cx: &Context) -> Option<String> {
        match self.fields.get(&field.key)?.value(item, cx)? {
            Value::Select(id) => Some(id),
            Value::YesNo(yes) => Some(if yes { "yes" } else { "no" }.to_owned()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }

    pub(super) fn cycle_until(&mut self, back: bool) {
        let Some(picker) = &self.picker else {
            return;
        };
        let Purpose::Fields { number, until } = &picker.purpose else {
            return;
        };
        let Some(key) = picker.selected_value().and_then(|v| v["key"].as_str()) else {
            return;
        };
        let Some(kind) = self.item_of(*number).map(Item::kind) else {
            return;
        };
        let Some(field) = self.settable(kind).into_iter().find(|f| f.key == key) else {
            return;
        };
        let now = until.get(key).copied().unwrap_or(field.until);
        let ways = untils(&field, kind, now);
        let at = ways.iter().position(|&way| way == now).unwrap_or(0);
        let next = if back {
            ways[(at + ways.len() - 1) % ways.len()]
        } else {
            ways[(at + 1) % ways.len()]
        };
        let key = key.to_owned();
        if let Some(picker) = &mut self.picker
            && let Purpose::Fields { until, .. } = &mut picker.purpose
        {
            until.insert(key, next);
        }
    }

    pub(super) fn note_fields(&mut self) {
        let Some(picker) = &self.picker else {
            return;
        };
        let Purpose::Fields { number, until } = &picker.purpose else {
            return;
        };
        let selected = picker.selected_value().cloned();
        let lines = self.fields_note(*number, until, selected.as_ref());
        if let Some(picker) = &mut self.picker {
            picker.note = lines;
        }
    }

    fn fields_note(
        &self,
        number: u64,
        until: &BTreeMap<String, Until>,
        selected: Option<&Json>,
    ) -> Vec<Line<'static>> {
        let p = self.palette;
        let (Some(item), Some(selected)) = (self.item_of(number), selected) else {
            return Vec::new();
        };
        let key = selected["key"].as_str().unwrap_or_default();
        let Some(field) = self
            .settable(item.kind())
            .into_iter()
            .find(|f| f.key == key)
        else {
            return Vec::new();
        };
        let lasts = until.get(key).copied().unwrap_or(field.until);
        let mut ways = vec![Span::styled("Until  ", p.overlay1)];
        for way in untils(&field, item.kind(), lasts) {
            let (text, style) = if way == lasts {
                (
                    format!("[{}]", short(way)),
                    Style::new().fg(p.lavender).bold(),
                )
            } else {
                (short(way), Style::new().fg(p.overlay1))
            };
            ways.push(Span::styled(text, style));
            ways.push(Span::raw("  "));
        }
        let cx = self.context(&self.records);
        let rules = self.rules.computed.get(key).filter(|_| field.by_hand);
        let said = rules.and_then(|rules| rules.rules_say(item, &cx));
        let ends = match (selected["v"].as_str(), rules) {
            (None, Some(_)) => "Clears the value set by hand: the rules decide again.".to_owned(),
            (None, None) => format!("Clears {key}."),
            (Some(id), Some(rules)) if said == Some(id) => format!(
                "The rules give {} too, so this clears the value set by hand.",
                rules.name_of(id)
            ),
            (Some(_), _) => {
                let said = match (rules, said) {
                    (Some(rules), Some(id)) => rules.name_of(id).to_owned(),
                    _ => "nothing".to_owned(),
                };
                ends(lasts, item.kind(), &said)
            }
        };
        let mut lines = vec![Line::from(ways)];
        let ends = wrap(&ends, NOTE_WIDTH).into_iter();
        lines.extend(ends.map(|text| Line::styled(text, p.subtext0)));
        lines.resize(NOTE_LINES, Line::default());
        lines
    }

    pub(super) fn set_value(&mut self, number: u64, key: &str, v: Option<&str>, until: Until) {
        let Some(item) = self.item_of(number) else {
            self.toast(format!("#{number} is no longer open"), Tone::Bad);
            return;
        };
        let cx = self.context(&self.records);
        let rules = self.rules.computed.get(key).filter(|f| f.manual.is_some());
        let said = rules.and_then(|rules| rules.rules_say(item, &cx));
        let agrees = v.is_some() && v == said;
        let v = if agrees { None } else { v };
        let assignment = format!("{key}={}", v.unwrap_or_default());
        let until_text = until.to_string();
        let setting = Setting {
            assignment: &assignment,
            basis: None,
            by: self.who(),
            until: Some(&until_text),
            why: None,
            at: self.now(),
        };
        let kept = stored::kept(&self.stored, &self.rules.computed, item, &cx, setting);
        let (key, value) = match kept {
            Ok(kept) => kept,
            Err(e) => {
                self.toast(format!("{e:#}"), Tone::Bad);
                return;
            }
        };
        let name = |id: &str| match rules {
            Some(rules) => rules.name_of(id).to_owned(),
            None => id.to_owned(),
        };
        let message = match (&value, rules) {
            _ if agrees => format!(
                "The rules give {} too, so nothing is set by hand on #{number}",
                name(said.unwrap_or_default())
            ),
            (None, Some(_)) => format!(
                "#{number} follows the rules again: {}",
                name(said.unwrap_or("no value"))
            ),
            (None, None) => format!("Cleared {key} on #{number}"),
            (Some(value), Some(_)) => format!(
                "Set #{number} to {} by hand, until {}. R makes a rule from it.",
                name(value.v.as_str().unwrap_or_default()),
                until_words(until, item.kind(), &name(said.unwrap_or("nothing")))
            ),
            (Some(value), None) => {
                let shown = stored::value(
                    &self.fields.get(&key).map_or(Type::Text, |f| f.ty.clone()),
                    &value.v,
                );
                let shown =
                    shown.map_or_else(|| value.v.to_string(), |shown| self.words(&key, &shown));
                format!("Set {key} to {shown} on #{number}")
            }
        };
        let watched = Watched {
            registry: &self.fields,
            watching: &self.unread_fields,
            viewer: &self.viewer,
        };
        let kept = stored::keep(
            &self.records_path,
            vec![(item, key, value)],
            &watched,
            self.now(),
        );
        match kept {
            Ok(records) => {
                self.records = records;
                self.toast(message, Tone::Good);
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
        self.keep_selection_listed();
    }

    pub(super) fn who(&self) -> String {
        if self.viewer.is_empty() {
            std::env::var("USER").unwrap_or_else(|_| "unknown".to_owned())
        } else {
            self.viewer.clone()
        }
    }

    fn words(&self, key: &str, value: &Value) -> String {
        match (value, self.fields.get(key).map(|field| &field.ty)) {
            (Value::Select(id), Some(Type::Select(options))) => options
                .iter()
                .find(|option| option.id == *id)
                .map_or_else(|| id.clone(), |option| option.name.clone()),
            (Value::YesNo(yes), _) => if *yes { "yes" } else { "no" }.to_owned(),
            (Value::Number(n), _) => n.to_string(),
            (Value::Text(text) | Value::Select(text), _) => text.clone(),
            (Value::Tags(tags) | Value::People(tags), _) => tags.join(", "),
            (Value::Time(at), _) => at.to_string(),
            (Value::Refs(numbers), _) => {
                let refs: Vec<String> = numbers.iter().map(|n| format!("#{n}")).collect();
                refs.join(", ")
            }
        }
    }

    pub(super) fn hand_lines(
        &self,
        field: &computed::Field,
        item: Item,
        cx: &Context,
        width: usize,
    ) -> Vec<Line<'static>> {
        let p = self.palette;
        let Some(hand) = field.hand(item, cx) else {
            return Vec::new();
        };
        let kept = hand.kept;
        let said = field.rules_say(item, cx);
        let said_name = said.map_or("nothing", |id| field.name_of(id)).to_owned();
        let until = kept.until.parse().unwrap_or(Until::Change);
        let then = kept
            .rules_said
            .as_deref()
            .map_or("nothing", |id| field.name_of(id));
        let by = self.by_whom(kept, cx);
        let mut lines = Vec::new();
        let para = |lines: &mut Vec<Line<'static>>, text: &str, style: Style| {
            lines.extend(
                wrap(text, width)
                    .into_iter()
                    .map(|t| Line::styled(t, style)),
            );
        };
        match hand.state {
            HandState::Live if field.by_hand(item, cx).is_none() => {
                let set = kept.v.as_str().map_or("a value", |id| field.name_of(id));
                let text = format!(
                    "{set} is set by hand by {by}, until {}, and a rule above where values set \
                     by hand go wins over it.",
                    until_words(until, item.kind(), then)
                );
                para(&mut lines, &text, Style::new().fg(p.subtext0));
            }
            HandState::Live => {
                let text = format!(
                    "Set by hand by {by}, until {}.",
                    until_words(until, item.kind(), then)
                );
                para(&mut lines, &text, Style::new().fg(p.subtext0));
                let mut says = vec![Span::styled("The rules say ", p.overlay1)];
                let color = said.map_or(p.overlay1, |id| {
                    self.option_color(&field.key, id).unwrap_or(p.text)
                });
                says.push(Span::styled(said_name, color));
                says.push(Span::styled(".", p.overlay1));
                lines.push(Line::from(fit(says, width)));
                if let Some(why) = &kept.why {
                    para(
                        &mut lines,
                        &format!("Why: {why}"),
                        Style::new().fg(p.subtext0),
                    );
                }
                lines.push(Line::from(fit(
                    vec![
                        Span::styled("R", Style::new().fg(p.lavender).bold()),
                        Span::styled(" makes a rule from it.", p.overlay1),
                    ],
                    width,
                )));
            }
            HandState::Ended => {
                let set = kept.v.as_str().map_or("a value", |id| field.name_of(id));
                let text = format!(
                    "{set} was set by hand by {by}, until {}. That has passed, so the rules \
                     decide again, and e clears it.",
                    until_words(until, item.kind(), then)
                );
                para(&mut lines, &text, Style::new().fg(p.yellow));
            }
            HandState::Retired => {}
        }
        lines
    }

    fn by_whom(&self, kept: &FieldValue, cx: &Context) -> String {
        let who = if kept.by == cx.viewer {
            "you"
        } else {
            &kept.by
        };
        format!("{who} {} ago", ago(kept.at, cx.now))
    }

    pub(super) fn field_lines(&self, item: Item, width: usize) -> Vec<Line<'static>> {
        let p = self.palette;
        let cx = self.context(&self.records);
        let mut lines = Vec::new();
        for field in &self.stored {
            if field.only.is_some_and(|only| only != item.kind()) {
                continue;
            }
            let Some(kept) = item.number().and_then(|n| cx.records.field(n, &field.key)) else {
                continue;
            };
            let Some(value) = stored::value(&field.ty, &kept.v) else {
                continue;
            };
            let ended = stored::ended(kept, item, cx.now, None);
            let color = match &value {
                _ if ended => p.overlay0,
                Value::Select(id) => {
                    let named = field.colors.get(id).and_then(|color| p.named(color));
                    named.unwrap_or(p.text)
                }
                _ => p.text,
            };
            let mut spans = vec![
                Span::styled(format!("{:<LABEL$}", field.name), p.overlay1),
                Span::styled(
                    self.words(&field.key, &value),
                    Style::new().fg(color).bold(),
                ),
                Span::styled(format!(" · {}", self.by_whom(kept, &cx)), p.overlay1),
            ];
            if ended {
                spans.push(Span::styled(", ended", p.yellow));
            }
            if lines.is_empty() {
                lines.push(Line::default());
            }
            lines.push(Line::from(fit(spans, width)));
            if let Some(why) = &kept.why {
                for text in wrap(why, width.saturating_sub(LABEL).max(8)) {
                    lines.push(Line::from(vec![
                        Span::raw(" ".repeat(LABEL)),
                        Span::styled(text, p.subtext0),
                    ]));
                }
            }
        }
        lines
    }

    pub(super) fn has_hand(&self, item: Item) -> bool {
        let cx = self.context(&self.records);
        let mut fields = self.rules.computed.fields().iter();
        fields.any(|field| field.by_hand(item, &cx).is_some())
    }
}

fn values(field: &StoredField, kind: Kind, computed: &computed::Computed) -> Vec<(String, String)> {
    match &field.ty {
        Type::Select(options) => {
            let rules = computed.get(&field.key).filter(|_| field.by_hand);
            let fits = |id: &str| rules.is_none_or(|rules| rules.fits(id, kind));
            let options = options.iter().filter(|option| fits(&option.id));
            options.map(|o| (o.id.clone(), o.name.clone())).collect()
        }
        Type::YesNo => ["yes", "no"].map(|w| (w.to_owned(), w.to_owned())).into(),
        Type::Scale { min, max } if max - min <= MOST_STEPS => (*min..=*max)
            .map(|n| (n.to_string(), n.to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

fn untils(field: &StoredField, kind: Kind, now: Until) -> Vec<Until> {
    let mut ways = vec![Until::Change];
    if kind == Kind::Pr {
        ways.push(Until::Push);
    }
    if field.by_hand {
        ways.push(Until::Rules);
    }
    if let Until::Date(_) = now {
        ways.push(now);
    }
    ways.push(Until::Never);
    ways
}

fn short(until: Until) -> String {
    match until {
        Until::Change => "any change".to_owned(),
        Until::Push => "next push".to_owned(),
        Until::Rules => "rules change".to_owned(),
        Until::Never => "never".to_owned(),
        Until::Date(date) => date.to_string(),
    }
}

fn until_words(until: Until, kind: Kind, rules: &str) -> String {
    match (until, kind) {
        (Until::Change, Kind::Issue) => "the next comment".to_owned(),
        (Until::Change, _) => "the next push, review or comment".to_owned(),
        (Until::Push, _) => "the next push".to_owned(),
        (Until::Rules, _) => format!("the rules give something other than {rules}"),
        (Until::Never, _) => "you clear it".to_owned(),
        (Until::Date(date), _) => date.to_string(),
    }
}

fn ends(until: Until, kind: Kind, rules: &str) -> String {
    match (until, kind) {
        (Until::Change, Kind::Issue) => "Ends at the next comment by a person.".to_owned(),
        (Until::Change, _) => "Ends at the next push, review or comment by a person.".to_owned(),
        (Until::Push, _) => "Ends at the next push.".to_owned(),
        (Until::Rules, _) => format!("Ends when the rules give something other than {rules}."),
        (Until::Never, _) => "Stays until you clear it.".to_owned(),
        (Until::Date(date), _) => format!("Ends once {date} has passed."),
    }
}
