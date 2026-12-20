use ratatui::Frame;
use ratatui::layout::{Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear};

use super::text::{fit, wrap};
use super::{App, Hit, Tone, centered};
use crate::computed::{self, Extra, HandState};
use crate::config::{self, Config};
use crate::fields::{Context, Item, Kind, Registry, Value};
use crate::filter::Query;
use crate::stored::{self, StoredField, Watched};

const MOST_CHANGES: usize = 6;

pub(super) struct MakeRule {
    pub number: u64,
    pub kind: Kind,
    pub key: String,
    pub then: String,
    pub conds: Vec<Cond>,
    pub selected: usize,
}

pub(super) struct Cond {
    pub text: String,
    pub ticked: bool,
    pub from_rule: bool,
    pub fixed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RuleHit {
    Cond(usize),
    Save,
    Drop,
}

struct Effect {
    before: String,
    place: usize,
    ahead_of: Option<usize>,
    by_hand: Vec<(u64, String)>,
    others: Vec<(u64, String)>,
}

impl MakeRule {
    pub fn when(&self) -> String {
        let ticked = self.conds.iter().filter(|cond| cond.ticked);
        let texts: Vec<&str> = ticked.map(|cond| cond.text.as_str()).collect();
        texts.join(" ")
    }

    pub fn toggle(&mut self, place: usize) {
        if let Some(cond) = self.conds.get_mut(place).filter(|cond| !cond.fixed) {
            cond.ticked = !cond.ticked;
        }
    }

    pub fn move_by(&mut self, by: isize) {
        let last = self.conds.len().saturating_sub(1) as isize;
        self.selected = (self.selected as isize + by).clamp(0, last) as usize;
    }
}

impl App {
    pub(super) fn open_rule(&mut self) {
        let Some(item) = self.target().and_then(|id| self.item(id)) else {
            return;
        };
        let Some(number) = item.number() else { return };
        let cx = self.context(&self.records);
        let hand = self.rules.computed.fields().iter().find_map(|field| {
            let kept = field.by_hand(item, &cx)?;
            Some((field, kept.v.as_str()?.to_owned()))
        });
        let Some((field, then)) = hand else {
            let message = format!("#{number} follows the rules. Set a value by hand with e first.");
            self.toast(message, Tone::Info);
            return;
        };
        let conds = conditions(field, item, &cx, &self.fields, &self.stored);
        let rule = MakeRule {
            number,
            kind: item.kind(),
            key: field.key.clone(),
            then,
            conds,
            selected: 0,
        };
        self.help_open = false;
        self.rule = Some(rule);
    }

    fn effect(&self, rule: &MakeRule) -> Result<Effect, String> {
        let field = self
            .rules
            .computed
            .get(&rule.key)
            .ok_or("the field has gone")?;
        let query = Query::new(&rule.when(), &self.fields).map_err(|e| e.message)?;
        let item = self
            .item_of(rule.number)
            .ok_or("the item is no longer open")?;
        let cx = self.context(&self.records);
        let base = |at: usize| !field.rules[at].is_extra();
        let matched = field.rule(item, &cx).map(|(place, _)| place - 1);
        let last = (0..field.rules.len()).rev().find(|&at| base(at));
        let anchor = (matched.unwrap_or(field.rules.len())..field.rules.len())
            .find(|&at| base(at))
            .or(last)
            .ok_or("its rules have none to go before")?;
        let before = field.rules[anchor].then.clone();
        let ahead_of = matched.and_then(|m| Some((m, field.rules[m].extra_place()?)));
        let at = match ahead_of {
            Some((m, _)) => m,
            None => field.extra_at(&before).unwrap_or(anchor),
        };
        let ahead_of = ahead_of.map(|(_, place)| place);
        let items: Vec<Item> = match rule.kind {
            Kind::Pr => self.rows.iter().map(Item::Pr).collect(),
            _ => self.issue_rows.iter().map(Item::Issue).collect(),
        };
        let mut by_hand = Vec::new();
        let mut others = Vec::new();
        for other in items {
            let Some(number) = other.number() else {
                continue;
            };
            let first = field.rule(other, &cx).map(|(place, _)| place - 1);
            let said = field.rules_say(other, &cx);
            let gives = query.matches(other, &cx) && first.is_none_or(|first| first >= at);
            if !gives || said == Some(rule.then.as_str()) {
                continue;
            }
            let hand = field
                .hand(other, &cx)
                .filter(|h| h.state == HandState::Live);
            match hand.and_then(|hand| hand.kept.v.as_str()) {
                Some(set) => by_hand.push((number, set.to_owned())),
                None => others.push((number, said.unwrap_or_default().to_owned())),
            }
        }
        Ok(Effect {
            before,
            place: at + 1,
            ahead_of,
            by_hand,
            others,
        })
    }

    pub(super) fn save_rule(&mut self) {
        let Some(rule) = self.rule.take() else {
            return;
        };
        let effect = match self.effect(&rule) {
            Ok(effect) => effect,
            Err(why) => {
                self.toast(format!("No rule made: {why}"), Tone::Bad);
                return;
            }
        };
        let Some(path) = self.config_path.clone() else {
            self.toast("gh-tui knows no config file to write".to_owned(), Tone::Bad);
            return;
        };
        let field = self.rules.computed.get(&rule.key);
        let name = |id: &str| field.map_or(id, |field| field.name_of(id)).to_owned();
        let said = self.item_of(rule.number).and_then(|item| {
            let cx = self.context(&self.records);
            field?.rules_say(item, &cx).map(name)
        });
        let extra = Extra {
            before: effect.before.clone(),
            when: rule.when(),
            then: rule.then.clone(),
        };
        let repo = self
            .config
            .written(&self.repo)
            .filter(|(_, rules)| rules.field.contains_key(&rule.key))
            .map(|(name, _)| name.to_owned());
        let comment = format!(
            "Made with R from #{} on {}: you set {} where the rules gave {}.",
            rule.number,
            self.now().strftime("%Y-%m-%d"),
            name(&rule.then),
            said.unwrap_or_else(|| "nothing".to_owned()),
        );
        let written = config::add_extra(
            &path,
            repo.as_deref(),
            &rule.key,
            &extra,
            effect.ahead_of,
            &comment,
        )
        .and_then(|()| Config::load(Some(&path)));
        let config = match written {
            Ok(config) => config,
            Err(e) => {
                self.toast(format!("No rule made: {e:#}"), Tone::Bad);
                return;
            }
        };
        let retired: Vec<u64> = effect
            .by_hand
            .iter()
            .filter(|(_, set)| *set == rule.then)
            .map(|&(number, _)| number)
            .collect();
        self.use_config(config);
        let values: Vec<(Item, String, Option<crate::records::FieldValue>)> = retired
            .iter()
            .filter_map(|&number| Some((self.item_of(number)?, rule.key.clone(), None)))
            .collect();
        let watched = Watched {
            registry: &self.fields,
            watching: &self.unread_fields,
            viewer: &self.viewer,
        };
        let kept = stored::keep(&self.records_path, values, &watched, self.now());
        match kept {
            Ok(records) => self.records = records,
            Err(e) => self.error = Some(format!("{e:#}")),
        }
        let file = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let mut message = format!("Added a rule to {file}, as rule {}.", effect.place);
        if !retired.is_empty() {
            let numbers: Vec<String> = retired.iter().map(|n| format!("#{n}")).collect();
            message.push_str(&format!(
                " It gives what you set by hand on {}, so that is cleared.",
                numbers.join(", ")
            ));
        }
        self.toast(message, Tone::Good);
        self.keep_selection_listed();
    }

    fn use_config(&mut self, config: Config) {
        self.rules = config.rules(&self.repo);
        if let Ok(stored) = stored::fields(&config, &self.repo) {
            self.stored = stored;
        }
        self.config = config;
        self.compile_fields();
    }

    pub(super) fn rule_popup(&mut self, frame: &mut Frame, area: Rect) {
        let Some(rule) = &self.rule else {
            return;
        };
        let p = self.palette;
        let field = self.rules.computed.get(&rule.key);
        let name = |id: &str| field.map_or(id, |field| field.name_of(id)).to_owned();
        let color = |id: &str| self.option_color(&rule.key, id).unwrap_or(p.text);
        let width = 76.min(area.width.saturating_sub(4));
        let room = width.saturating_sub(4) as usize;
        let effect = self.effect(rule);
        let cx = self.context(&self.records);
        let said = self.item_of(rule.number).and_then(|item| {
            field?
                .rule(item, &cx)
                .map(|(place, r)| (place, r.then.clone()))
        });

        let mut lines: Vec<(Line<'static>, Option<RuleHit>)> = vec![(Line::default(), None)];
        let mut top = vec![
            Span::styled("You set ", p.text),
            Span::styled(name(&rule.then), Style::new().fg(color(&rule.then)).bold()),
        ];
        match &said {
            Some((place, id)) => top.extend([
                Span::styled(". The rules say ", p.text),
                Span::styled(name(id), color(id)),
                Span::styled(format!(", from rule {place}."), p.text),
            ]),
            None => top.push(Span::styled(". No rule matches.", p.text)),
        }
        lines.push((Line::from(fit(top, room)), None));
        lines.push((Line::default(), None));
        lines.push((Line::styled("When", Style::new().fg(p.text).bold()), None));
        for (place, cond) in rule.conds.iter().enumerate() {
            let on = place == rule.selected;
            let bg = if on { p.surface0 } else { p.base };
            let tick = if cond.ticked { "[x] " } else { "[ ] " };
            let tick_color = if cond.ticked { p.green } else { p.overlay1 };
            let text_style = Style::new()
                .fg(if cond.ticked { p.text } else { p.overlay1 })
                .bg(bg);
            let text_style = if on { text_style.bold() } else { text_style };
            let why = if cond.fixed {
                "always".to_owned()
            } else if cond.from_rule {
                "from the rule that matched".to_owned()
            } else {
                format!("true on #{}", rule.number)
            };
            let bar = if on { "▌" } else { " " };
            let used = 1 + tick.len() + super::text::width(&cond.text);
            let gap = room.saturating_sub(used + why.len()).max(1);
            let spans = vec![
                Span::styled(bar, Style::new().fg(p.lavender).bg(bg)),
                Span::styled(tick, Style::new().fg(tick_color).bg(bg)),
                Span::styled(cond.text.clone(), text_style),
                Span::styled(" ".repeat(gap), Style::new().bg(bg)),
                Span::styled(why, Style::new().fg(p.overlay0).bg(bg)),
            ];
            lines.push((Line::from(fit(spans, room)), Some(RuleHit::Cond(place))));
        }
        lines.push((
            Line::from(vec![
                Span::styled("Then  ", Style::new().fg(p.text).bold()),
                Span::styled(name(&rule.then), Style::new().fg(color(&rule.then)).bold()),
            ]),
            None,
        ));
        lines.push((Line::default(), None));
        let label = Span::styled(format!("{:<9}", "Changes"), Style::new().fg(p.text).bold());
        let indent = || Span::raw(" ".repeat(9));
        match &effect {
            Err(why) => {
                let spans = vec![label, Span::styled(why.clone(), p.red)];
                lines.push((Line::from(fit(spans, room)), None));
            }
            Ok(effect) => {
                let mut rows: Vec<Vec<Span<'static>>> = Vec::new();
                for (number, set) in &effect.by_hand {
                    let said = if *set == rule.then {
                        "set by hand: the rule gives it, so it is cleared".to_owned()
                    } else {
                        format!("set by hand to {}, which stays", name(set))
                    };
                    rows.push(vec![
                        Span::styled(format!("#{number}  "), Style::new().fg(p.text).bold()),
                        Span::styled(said, p.subtext0),
                    ]);
                }
                for (number, said) in &effect.others {
                    rows.push(vec![
                        Span::styled(format!("#{number}  "), Style::new().fg(p.text).bold()),
                        Span::styled(name(said), color(said)),
                        Span::styled(" → ", p.overlay1),
                        Span::styled(name(&rule.then), color(&rule.then)),
                    ]);
                }
                if rows.is_empty() {
                    rows.push(vec![Span::styled("None of the open ones.", p.overlay1)]);
                }
                let more = rows.len().saturating_sub(MOST_CHANGES);
                rows.truncate(MOST_CHANGES);
                if more > 0 {
                    rows.push(vec![Span::styled(format!("and {more} more"), p.overlay1)]);
                }
                for (at, mut spans) in rows.into_iter().enumerate() {
                    spans.insert(0, if at == 0 { label.clone() } else { indent() });
                    lines.push((Line::from(fit(spans, room)), None));
                }
                if effect.by_hand.is_empty() && !effect.others.is_empty() {
                    let none = "None of them is set by hand: the rule decides them.";
                    lines.push((
                        Line::from(vec![indent(), Span::styled(none, p.peach)]),
                        None,
                    ));
                }
                lines.push((Line::default(), None));
                let file = self
                    .config_path
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .map_or("the config file".to_owned(), |name| {
                        name.to_string_lossy().into_owned()
                    });
                let saved = format!(
                    "Saved in {file} as an extra rule before = \"{}\", which makes it rule {}.",
                    effect.before, effect.place
                );
                for text in wrap(&saved, room) {
                    lines.push((Line::styled(text, p.overlay1), None));
                }
            }
        }
        lines.push((Line::default(), None));

        let height = (lines.len() as u16 + 3).min(area.height.saturating_sub(2));
        let at = centered(area, width, height);
        frame.render_widget(Clear, at);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(p.lavender))
            .title(Line::styled(
                format!(" Make a rule from #{} ", rule.number),
                Style::new().fg(p.text).bold(),
            ))
            .title_top(Line::styled(" esc ", p.overlay1).right_aligned())
            .style(Style::new().bg(p.base));
        let inner = block.inner(at).inner(Margin::new(1, 0));
        frame.render_widget(block, at);
        let mut hits = Vec::new();
        let room = inner.height.saturating_sub(1) as usize;
        let selected = lines
            .iter()
            .position(|(_, hit)| *hit == Some(RuleHit::Cond(rule.selected)))
            .unwrap_or(0);
        let skip = (selected + 2).saturating_sub(room);
        for ((line, hit), y) in lines
            .into_iter()
            .skip(skip)
            .zip(inner.y..inner.bottom().saturating_sub(1))
        {
            let row = Rect {
                y,
                height: 1,
                ..inner
            };
            frame.render_widget(line, row);
            if let Some(hit) = hit {
                hits.push((row, Hit::Rule(hit)));
            }
        }
        let keys = [
            ("space", "tick", None),
            ("enter", "save", Some(RuleHit::Save)),
            ("esc", "drop", Some(RuleHit::Drop)),
        ];
        let used: u16 = keys
            .iter()
            .map(|(k, l, _)| (k.len() + 1 + l.len() + 3) as u16)
            .sum::<u16>()
            - 3;
        let y = inner.bottom().saturating_sub(1);
        let mut x = inner.right().saturating_sub(used).max(inner.x);
        for (key, label, hit) in keys {
            let line = Line::from(vec![
                Span::styled(key, Style::new().fg(p.lavender).bold()),
                Span::styled(format!(" {label}"), p.overlay1),
            ]);
            let cell = Rect::new(x, y, line.width() as u16, 1).intersection(inner);
            frame.render_widget(line, cell);
            if let Some(hit) = hit {
                hits.push((cell, Hit::Rule(hit)));
            }
            x = cell.right() + 3;
        }
        self.hits.push((area, Hit::Nothing));
        self.hits.extend(hits);
    }
}

fn conditions(
    field: &computed::Field,
    item: Item,
    cx: &Context,
    registry: &Registry,
    stored: &[StoredField],
) -> Vec<Cond> {
    let kind = match item.kind() {
        Kind::Issue => "is:issue",
        _ => "is:pr",
    };
    let mut conds = vec![Cond {
        text: kind.to_owned(),
        ticked: true,
        from_rule: false,
        fixed: true,
    }];
    let mut add = |text: String, from_rule: bool| {
        if !conds.iter().any(|cond| cond.text == text) {
            conds.push(Cond {
                ticked: from_rule,
                text,
                from_rule,
                fixed: false,
            });
        }
    };
    if let Some((_, rule)) = field.rule(item, cx) {
        for text in computed::conditions(&rule.when) {
            add(text, true);
        }
    }
    let mut keys: Vec<String> = field.seen(item, cx).into_keys().collect();
    for key in ["checks", "labels", "author", "base", "draft"] {
        keys.push(key.to_owned());
    }
    keys.extend(stored.iter().map(|field| field.key.clone()));
    for key in keys {
        let Some(read) = registry.get(&key) else {
            continue;
        };
        if read.only.is_some_and(|only| only != item.kind()) || read.computed().is_some() {
            continue;
        }
        let key = read.key.as_str();
        let texts = match read.value(item, cx) {
            None => vec![format!("no:{key}")],
            Some(Value::Select(id)) => vec![format!("{key}:{}", quoted(&id))],
            Some(Value::YesNo(yes)) => vec![format!("{key}:{}", if yes { "yes" } else { "no" })],
            Some(Value::Number(n)) => vec![format!("{key}:{n}")],
            Some(Value::Text(text)) if key == "base" => vec![format!("{key}:{}", quoted(&text))],
            Some(Value::Tags(tags)) => {
                let name = if key == "labels" { "label" } else { key };
                tags.iter()
                    .map(|tag| format!("{name}:{}", quoted(tag)))
                    .collect()
            }
            Some(Value::People(logins)) if key == "author" => logins
                .iter()
                .map(|login| format!("author:{login}"))
                .collect(),
            Some(_) => vec![format!("has:{key}")],
        };
        for text in texts {
            add(text, false);
        }
    }
    conds
        .retain(|cond| Query::new(&cond.text, registry).is_ok_and(|query| query.matches(item, cx)));
    conds
}

fn quoted(text: &str) -> String {
    if text.contains([' ', ',', '"', '(', ')']) {
        format!("\"{}\"", text.replace('"', ""))
    } else {
        text.to_owned()
    }
}
