//! Local todos, notes on pull requests and issues with their basis, the values of
//! fields of your own, kept the same way; and the inbox: the values gh-tui last saw on each
//! open one of the fields that make it unread, and whether you have read it since. Records
//! are kept in one JSON file per repository, which the TUI and the commands all write.
//! GitHub numbers issues and pull requests from one sequence, so a number never names both.
//! docs/adr/0003-unread-is-a-status-change.md says how the inbox decides what is unread.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context as _, Result};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::model::{Issue, Pr};

const ISSUE_BASIS: &str = "issue.";

pub const STATUS: &str = "status";

/// The values of the fields that make an item unread, by key, as JSON: `null` for no value.
pub type Seen = BTreeMap<String, serde_json::Value>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub by: String,
    pub at: Timestamp,
    /// The [`basis`] of the pull request as the reader saw it.
    pub basis: String,
}

/// A local todo stays in the file after it becomes an issue, as the start of its unit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Todo {
    pub title: String,
    pub note: String,
    pub by: String,
    pub at: Timestamp,
    pub done: Option<Timestamp>,
    pub issue: Option<u64>,
}

impl Todo {
    /// The local login can still be unknown when a todo is added offline.
    pub(crate) fn author<'a>(&'a self, viewer: &'a str) -> &'a str {
        if self.by == "@me" { viewer } else { &self.by }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Records {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub todos: BTreeMap<u64, Todo>,
    /// Zero before the first todo. Never reset, even after the last todo is removed.
    #[serde(default)]
    pub next_todo: u64,
    #[serde(default)]
    pub records: BTreeMap<u64, Record>,
    /// What each plugin keeps about pull requests and issues: by plugin name, then number,
    /// which GitHub never gives a pull request and an issue both. gh-tui stores it and
    /// hands it back to the plugin, and never reads it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plugins: BTreeMap<String, BTreeMap<u64, serde_json::Value>>,
    /// What gh-tui last saw of each open pull request and issue, by number. Items that are
    /// no longer open leave it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inbox: BTreeMap<u64, InboxItem>,
    /// Issues linked by hand to the pull requests that work on them, by pull request
    /// number. A unit of work counts them as it counts GitHub's closing references.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<u64, BTreeSet<u64>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<u64, BTreeMap<String, FieldValue>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldValue {
    /// As JSON: an option's id, a list of tags, a number, text, or true or false.
    pub v: serde_json::Value,
    pub by: String,
    pub at: Timestamp,
    pub basis: String,
    /// How long the value lasts: `change`, `push`, `rules`, `never` or a date.
    #[serde(default = "until_change")]
    pub until: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// For a value set by hand on a field worked out by rules: what the rules gave then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules_said: Option<String>,
    /// For a value set by hand: the values the rules read then, by field.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub seen: BTreeMap<String, serde_json::Value>,
}

fn until_change() -> String {
    "change".to_owned()
}

/// Whether an item of the inbox is a pull request or an issue. A read of GitHub reads one
/// kind, so it leaves the other kind's items alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Pr,
    Issue,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxItem {
    pub kind: Kind,
    /// The values gh-tui last saw of the fields `[unread] fields` names. See
    /// docs/adr/0001-records-file-skips-unknown-keys.md for why they are JSON values.
    #[serde(default)]
    pub seen: Seen,
    /// When gh-tui last saw a value change, or `None` if it never has.
    #[serde(default)]
    pub changed: Option<Timestamp>,
    /// When you read it, or `None` while it is unread.
    #[serde(default)]
    pub read: Option<Timestamp>,
    /// The values as you last read them, kept from before the change that made it unread.
    /// Empty for an item that came new.
    #[serde(default)]
    pub was: Seen,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub number: u64,
    pub key: String,
    pub from: serde_json::Value,
    pub to: serde_json::Value,
}

/// How a record relates to the pull request as it is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing<'a> {
    Current(&'a Record),
    /// The pull request has a new commit, review or comment since the record was written.
    Stale(&'a Record),
}

impl<'a> Standing<'a> {
    pub fn record(self) -> &'a Record {
        match self {
            Self::Current(record) | Self::Stale(record) => record,
        }
    }

    pub fn is_stale(self) -> bool {
        matches!(self, Self::Stale(_))
    }
}

/// Names the state of a pull request that a note is about: its head commit and the time of
/// its latest review or comment. Comments by bots do not count.
pub fn basis(pr: &Pr) -> String {
    let reviews = pr.reviews.iter().filter_map(|review| review.at);
    let comments = pr.comments.iter().filter(|c| !c.is_bot).map(|c| c.at);
    let last = reviews
        .chain(comments)
        .max()
        .map_or(0, Timestamp::as_second);
    let commit = pr.head_oid.get(..7).unwrap_or(&pr.head_oid);
    format!("{commit}.{last}")
}

pub fn is_issue_basis(basis: &str) -> bool {
    basis.starts_with(ISSUE_BASIS)
}

/// Names the state of an issue that a note is about: the time of its latest comment. A new
/// comment makes the note stale; comments by bots do not count.
pub fn issue_basis(issue: &Issue) -> String {
    let last = issue
        .comments
        .iter()
        .filter(|c| !c.is_bot)
        .map(|c| c.at)
        .max()
        .map_or(0, Timestamp::as_second);
    format!("{ISSUE_BASIS}{last}")
}

impl Records {
    pub fn standing(&self, pr: &Pr) -> Option<Standing<'_>> {
        self.standing_by(pr.number, &basis(pr))
    }

    pub fn issue_standing(&self, issue: &Issue) -> Option<Standing<'_>> {
        self.standing_by(issue.number, &issue_basis(issue))
    }

    fn standing_by(&self, number: u64, basis: &str) -> Option<Standing<'_>> {
        let record = self.records.get(&number)?;
        Some(if record.basis == basis {
            Standing::Current(record)
        } else {
            Standing::Stale(record)
        })
    }

    /// What `plugin` keeps about item `number`.
    pub fn plugin_data(&self, plugin: &str, number: u64) -> Option<&serde_json::Value> {
        self.plugins.get(plugin)?.get(&number)
    }

    /// Replaces what `plugin` keeps about item `number`. `null` removes it.
    pub fn set_plugin_data(&mut self, plugin: &str, number: u64, data: serde_json::Value) {
        if data.is_null() {
            if let Some(kept) = self.plugins.get_mut(plugin) {
                kept.remove(&number);
                if kept.is_empty() {
                    self.plugins.remove(plugin);
                }
            }
        } else {
            self.plugins
                .entry(plugin.to_owned())
                .or_default()
                .insert(number, data);
        }
    }

    /// Compares the values that a read of GitHub found for the items of `kind` with the
    /// ones gh-tui saw before, and gives what changed. A value that differs makes its item
    /// unread, and so does an item not seen before. When the inbox has no item of `kind`,
    /// as on the first read, every item starts as read. A field the inbox did not watch
    /// before starts as read too, and one it no longer watches leaves. `open` holds every
    /// open item of the kind, and `seen` those that have values; the other items of `kind`
    /// leave the inbox.
    pub fn observe(
        &mut self,
        kind: Kind,
        open: &[u64],
        seen: &[(u64, Seen)],
        now: Timestamp,
    ) -> Vec<Change> {
        self.inbox
            .retain(|number, item| item.kind != kind || open.contains(number));
        let first = !self.inbox.values().any(|item| item.kind == kind);
        let mut changes = Vec::new();
        for (number, values) in seen {
            let number = *number;
            let Some(item) = self.inbox.get_mut(&number).filter(|item| item.kind == kind) else {
                let item = if first {
                    InboxItem {
                        kind,
                        seen: values.clone(),
                        changed: None,
                        read: Some(now),
                        was: values.clone(),
                    }
                } else {
                    InboxItem {
                        kind,
                        seen: values.clone(),
                        changed: Some(now),
                        read: None,
                        was: Seen::new(),
                    }
                };
                self.inbox.insert(number, item);
                continue;
            };
            let moved: Vec<Change> = values
                .iter()
                .filter_map(|(key, to)| {
                    let from = item.seen.get(key).filter(|from| *from != to)?;
                    Some(Change {
                        number,
                        key: key.clone(),
                        from: from.clone(),
                        to: to.clone(),
                    })
                })
                .collect();
            if !moved.is_empty() {
                if item.read.is_some() {
                    item.was = item.seen.clone();
                }
                item.changed = Some(now);
                item.read = None;
            }
            item.seen = values.clone();
            changes.extend(moved);
        }
        changes
    }

    /// Keeps `seen` as item `number`'s values after a change you made in gh-tui, so it is
    /// read at once.
    pub fn set_here(&mut self, number: u64, kind: Kind, seen: Seen, now: Timestamp) {
        let item = self.inbox.entry(number).or_insert_with(|| InboxItem {
            kind,
            seen: Seen::new(),
            changed: None,
            read: None,
            was: Seen::new(),
        });
        if item.seen != seen {
            item.was = std::mem::replace(&mut item.seen, seen);
            item.changed = Some(now);
        }
        item.read = Some(now);
    }

    /// Marks item `number` read, or unread again. False when the inbox does not have it.
    pub fn mark(&mut self, number: u64, read: bool, now: Timestamp) -> bool {
        let Some(item) = self.inbox.get_mut(&number) else {
            return false;
        };
        if read {
            item.read.get_or_insert(now);
        } else {
            item.read = None;
        }
        true
    }

    /// True when item `number` changed, or came new, since you last read it.
    pub fn is_unread(&self, number: u64) -> bool {
        self.inbox
            .get(&number)
            .is_some_and(|item| item.read.is_none())
    }

    /// The status an unread item had when you last read it, by its id. `None` for an item
    /// that is read, or that came new.
    pub fn was(&self, number: u64) -> Option<&str> {
        let item = self.inbox.get(&number).filter(|item| item.read.is_none())?;
        item.was.get(STATUS)?.as_str()
    }

    pub fn field(&self, number: u64, key: &str) -> Option<&FieldValue> {
        self.fields.get(&number)?.get(key)
    }

    pub fn set_field(&mut self, number: u64, key: &str, value: Option<FieldValue>) {
        match value {
            Some(value) => {
                self.fields
                    .entry(number)
                    .or_default()
                    .insert(key.to_owned(), value);
            }
            None => {
                if let Some(kept) = self.fields.get_mut(&number) {
                    kept.remove(key);
                    if kept.is_empty() {
                        self.fields.remove(&number);
                    }
                }
            }
        }
    }

    pub fn link(&mut self, pr: u64, issue: u64) {
        self.links.entry(pr).or_default().insert(issue);
    }

    /// Removes the link of pull request `pr` to `issue`, or every link it has when `issue`
    /// is `None`.
    pub fn unlink(&mut self, pr: u64, issue: Option<u64>) {
        let Some(issue) = issue else {
            self.links.remove(&pr);
            return;
        };
        if let Some(linked) = self.links.get_mut(&pr) {
            linked.remove(&issue);
            if linked.is_empty() {
                self.links.remove(&pr);
            }
        }
    }

    /// Reads the file. A file that does not exist yet holds no records.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .with_context(|| format!("{} is not a records file", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("could not read {}", path.display())),
        }
    }

    /// Reads the file again, applies `change` and replaces the file, so that a write from
    /// the TUI and one from the command line do not undo each other. A change that changes
    /// nothing leaves the file as it is.
    pub fn update(path: &Path, change: impl FnOnce(&mut Self)) -> Result<Self> {
        Self::try_update(path, |records| {
            change(records);
            Ok(())
        })
    }

    pub(crate) fn try_update(
        path: &Path,
        change: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<Self> {
        let lock = lock_file(&path.with_extension("json.lock"))?;
        lock.lock()
            .with_context(|| format!("could not lock {}", path.display()))?;
        let mut records = Self::load(path)?;
        let before = records.clone();
        change(&mut records)?;
        if records == before {
            return Ok(records);
        }
        let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let text = serde_json::to_string_pretty(&records)? + "\n";
        let mut options = File::options();
        options.create(true).truncate(true).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let written = options
            .open(&temp)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .and_then(|()| std::fs::rename(&temp, path));
        if written.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        written.with_context(|| format!("could not write {}", path.display()))?;
        Ok(records)
    }
}

pub(crate) fn lock_file(path: &Path) -> Result<File> {
    let dir = path.parent().context("the records path has no folder")?;
    std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .with_context(|| format!("could not open {}", path.display()))
}

/// When the file was last written, or `None` when it does not exist.
pub fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

/// Where the records of `repo` (`OWNER/NAME`) are kept.
pub fn path(repo: &str) -> Result<PathBuf> {
    let data = match std::env::var_os("XDG_DATA_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => {
            PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".local/share")
        }
    };
    Ok(data
        .join("gh-tui")
        .join(format!("{}.json", repo.to_lowercase())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Comment, Review, ReviewState, Threads};

    fn at(day: i8) -> Timestamp {
        format!("2026-12-{day:02}T12:00:00Z").parse().unwrap()
    }

    fn pr() -> Pr {
        Pr {
            number: 7,
            title: "Title".into(),
            url: String::new(),
            author: "author".into(),
            base: "main".into(),
            head: "branch".into(),
            base_oid: String::new(),
            head_oid: "0123456789abcdef".into(),
            is_draft: false,
            is_fork: false,
            updated_at: at(1),
            decision: None,
            labels: Vec::new(),
            assignees: Vec::new(),
            requested: Vec::new(),
            reviews: vec![Review {
                author: "ann".into(),
                state: ReviewState::Commented,
                at: Some(at(2)),
            }],
            pushed_at: None,
            checks: None,
            comments: Vec::new(),
            threads: Threads::default(),
            closes: Vec::new(),
        }
    }

    fn record(pr: &Pr) -> Record {
        Record {
            note: "Read it.".into(),
            by: "me".into(),
            at: at(3),
            basis: basis(pr),
        }
    }

    #[test]
    fn a_record_goes_stale_on_a_push_a_review_or_a_persons_comment() {
        let mut pr = pr();
        assert_eq!(basis(&pr), format!("0123456.{}", at(2).as_second()));
        let mut records = Records::default();
        records.records.insert(7, record(&pr));
        assert!(!records.standing(&pr).unwrap().is_stale());

        pr.comments.push(Comment {
            author: "ci".into(),
            is_bot: true,
            at: at(4),
        });
        assert!(
            !records.standing(&pr).unwrap().is_stale(),
            "a bot's comment"
        );

        pr.comments.push(Comment {
            author: "ann".into(),
            is_bot: false,
            at: at(4),
        });
        assert!(records.standing(&pr).unwrap().is_stale());

        pr.comments.clear();
        pr.head_oid = "fedcba9876543210".into();
        assert!(records.standing(&pr).unwrap().is_stale());
    }

    #[test]
    fn an_issue_note_goes_stale_on_a_persons_comment_only() {
        use crate::model::IssueComment;
        let comment = |author: &str, is_bot: bool, day: i8| IssueComment {
            author: author.into(),
            on_team: false,
            is_bot,
            at: at(day),
        };
        let mut issue = Issue {
            number: 88,
            title: "Title".into(),
            url: String::new(),
            author: "kai".into(),
            author_on_team: false,
            created_at: at(1),
            updated_at: at(2),
            milestone: None,
            labels: Vec::new(),
            assignees: Vec::new(),
            thumbs_up: 0,
            comment_count: 1,
            comments: vec![comment("cy", false, 2)],
            latest: None,
            fixes: Vec::new(),
        };
        assert_eq!(issue_basis(&issue), format!("issue.{}", at(2).as_second()));
        let mut records = Records::default();
        records.records.insert(
            88,
            Record {
                note: "Waiting on #108.".into(),
                by: "me".into(),
                at: at(3),
                basis: issue_basis(&issue),
            },
        );
        assert!(!records.issue_standing(&issue).unwrap().is_stale());
        issue.comments.push(comment("ci", true, 4));
        assert!(!records.issue_standing(&issue).unwrap().is_stale());
        issue.comments.push(comment("kai", false, 5));
        assert!(records.issue_standing(&issue).unwrap().is_stale());
    }

    #[test]
    fn update_keeps_what_another_writer_added() {
        let dir = std::env::temp_dir().join(format!("gh-tui-test-{}", std::process::id()));
        let path = dir.join("owner/name.json");
        let pr = pr();
        Records::update(&path, |r| {
            r.records.insert(1, record(&pr));
        })
        .unwrap();
        let both = Records::update(&path, |r| {
            r.records.insert(2, record(&pr));
        })
        .unwrap();
        assert_eq!(both.records.len(), 2);
        assert_eq!(Records::load(&path).unwrap(), both);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"note\": \"Read it.\""), "{text}");
        assert!(!text.contains("plugins"), "no plugin has kept anything");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_key_this_version_does_not_know_loads_and_is_dropped_on_write() {
        let old = r#"{"records": {"7": {"note": "Read it.", "outstanding": "blocking",
            "by": "me", "at": "2026-12-03T12:00:00Z", "basis": "0123456.0"}}}"#;
        let records: Records = serde_json::from_str(old).unwrap();
        assert_eq!(records.records[&7].note, "Read it.");
        let text = serde_json::to_string(&records).unwrap();
        assert!(!text.contains("outstanding"), "{text}");
    }

    fn status(id: &str) -> Seen {
        Seen::from([(STATUS.to_owned(), id.into())])
    }

    fn read(records: &mut Records, seven: &str, eight: &str, day: i8) -> Vec<Change> {
        let seen = [(7, status(seven)), (8, status(eight))];
        records.observe(Kind::Pr, &[7, 8], &seen, at(day))
    }

    #[test]
    fn the_first_read_reads_everything() {
        let mut records = Records::default();
        assert!(read(&mut records, "reviewed", "not_reviewed", 1).is_empty());
        assert!(!records.is_unread(7) && !records.is_unread(8));
        assert_eq!(records.inbox[&7].read, Some(at(1)));
        assert_eq!(records.inbox[&7].changed, None);
        assert_eq!(records.was(7), None, "it is read");
    }

    #[test]
    fn a_change_makes_an_item_unread_until_you_read_it() {
        let mut records = Records::default();
        read(&mut records, "reviewed", "not_reviewed", 1);
        let changes = read(&mut records, "changes_requested", "not_reviewed", 2);
        assert_eq!(
            changes,
            [Change {
                number: 7,
                key: STATUS.into(),
                from: "reviewed".into(),
                to: "changes_requested".into()
            }]
        );
        assert!(records.is_unread(7) && !records.is_unread(8));
        assert_eq!(records.was(7), Some("reviewed"));
        assert_eq!(records.inbox[&7].changed, Some(at(2)));
        assert!(read(&mut records, "changes_requested", "not_reviewed", 3).is_empty());
        assert!(records.is_unread(7), "it stays unread");

        assert!(records.mark(7, true, at(4)));
        assert!(!records.is_unread(7));
        assert_eq!(records.inbox[&7].read, Some(at(4)));
        assert_eq!(
            records.inbox[&7].was[STATUS], "reviewed",
            "what it was stays, for a list that should not move"
        );
        assert!(records.mark(7, false, at(5)), "u both ways");
        assert!(records.is_unread(7));
        assert_eq!(records.was(7), Some("reviewed"));
        assert!(!records.mark(9, true, at(5)), "not in the inbox");
    }

    #[test]
    fn a_change_and_back_before_reading_stays_unread() {
        let mut records = Records::default();
        read(&mut records, "reviewed", "not_reviewed", 1);
        read(&mut records, "changes_requested", "not_reviewed", 2);
        let back = read(&mut records, "reviewed", "not_reviewed", 3);
        assert_eq!(back.len(), 1);
        assert!(records.is_unread(7));
        assert_eq!(records.was(7), Some("reviewed"), "what you read");
    }

    #[test]
    fn a_new_item_is_unread_and_one_no_longer_open_leaves() {
        let mut records = Records::default();
        records.observe(Kind::Pr, &[7], &[(7, status("reviewed"))], at(1));
        let changes = read(&mut records, "reviewed", "not_reviewed", 2);
        assert!(changes.is_empty(), "a new item changed nothing");
        assert!(records.is_unread(8));
        assert_eq!(records.was(8), None, "nothing before it");
        records.observe(Kind::Pr, &[8], &[(8, status("not_reviewed"))], at(3));
        assert!(!records.inbox.contains_key(&7), "closed");
        // A draft is open but has no status: it stays as it was.
        records.observe(Kind::Pr, &[8], &[], at(4));
        assert!(records.is_unread(8));
    }

    #[test]
    fn a_read_of_one_kind_leaves_the_other_alone() {
        let mut records = Records::default();
        read(&mut records, "reviewed", "not_reviewed", 1);
        // The first read of issues, long after that of pull requests.
        let issues = records.observe(Kind::Issue, &[88], &[(88, status("new"))], at(2));
        assert!(issues.is_empty());
        assert!(
            !records.is_unread(88),
            "the first read of issues reads them all"
        );
        records.observe(Kind::Pr, &[7], &[(7, status("reviewed"))], at(3));
        assert!(
            records.inbox.contains_key(&88),
            "a read of pull requests keeps issues"
        );
        assert!(!records.inbox.contains_key(&8));
        records.observe(Kind::Issue, &[], &[], at(4));
        assert!(!records.inbox.contains_key(&88));
        assert!(records.inbox.contains_key(&7), "and the other way round");
    }

    #[test]
    fn a_status_set_here_is_read_at_once() {
        let mut records = Records::default();
        records.observe(Kind::Issue, &[88], &[(88, status("new"))], at(1));
        records.set_here(88, Kind::Issue, status("assigned"), at(2));
        assert!(!records.is_unread(88));
        let next = records.observe(Kind::Issue, &[88], &[(88, status("assigned"))], at(3));
        assert!(next.is_empty(), "the next read finds nothing new");
        assert!(!records.is_unread(88));
    }

    #[test]
    fn any_field_the_inbox_watches_makes_an_item_unread() {
        let mut records = Records::default();
        let seen = |status: &str, addressed: serde_json::Value| {
            let mut seen = self::status(status);
            seen.insert("addressed".to_owned(), addressed);
            vec![(7, seen)]
        };
        records.observe(Kind::Pr, &[7], &[(7, status("author_responded"))], at(1));
        let added = records.observe(
            Kind::Pr,
            &[7],
            &seen("author_responded", json_null()),
            at(2),
        );
        assert!(
            added.is_empty(),
            "a field watched from now on starts as read"
        );
        assert!(!records.is_unread(7));
        let set = records.observe(
            Kind::Pr,
            &[7],
            &seen("author_responded", "yes".into()),
            at(3),
        );
        assert_eq!(
            set,
            [Change {
                number: 7,
                key: "addressed".into(),
                from: json_null(),
                to: "yes".into()
            }]
        );
        assert!(records.is_unread(7));
        assert_eq!(records.was(7), Some("author_responded"));
        records.mark(7, true, at(4));
        records.observe(Kind::Pr, &[7], &[(7, status("author_responded"))], at(5));
        assert!(!records.is_unread(7));
        assert!(
            !records.inbox[&7].seen.contains_key("addressed"),
            "a field no longer watched leaves"
        );
    }

    fn json_null() -> serde_json::Value {
        serde_json::Value::Null
    }

    #[test]
    fn the_inbox_is_kept_in_the_file() {
        let mut records = Records::default();
        read(&mut records, "reviewed", "not_reviewed", 1);
        read(&mut records, "changes_requested", "not_reviewed", 2);
        let text = serde_json::to_string_pretty(&records).unwrap();
        assert!(text.contains(r#""kind": "pr""#), "{text}");
        assert!(text.contains(
            r#""seen": {
        "status": "changes_requested"
      }"#
        ));
        assert!(text.contains(r#""read": null"#));
        let back: Records = serde_json::from_str(&text).unwrap();
        assert_eq!(back, records);
        let later = r#"{"inbox": {"7": {"kind": "pr", "seen": {"status": "reviewed",
            "addressed": true}, "changed": null, "read": null, "was": {}, "pinned": 1}}}"#;
        let later: Records = serde_json::from_str(later).unwrap();
        assert!(
            later.is_unread(7),
            "a field this version does not watch still loads"
        );
    }

    #[test]
    fn plugin_data_is_kept_per_plugin_and_null_removes_it() {
        let mut records: Records = serde_json::from_str(r#"{"records": {}}"#).unwrap();
        records.set_plugin_data("herdr", 7, serde_json::json!({"tab": "w1:t2"}));
        records.set_plugin_data("other", 7, serde_json::json!(1));
        let text = serde_json::to_string(&records).unwrap();
        let back: Records = serde_json::from_str(&text).unwrap();
        assert_eq!(back.plugin_data("herdr", 7).unwrap()["tab"], "w1:t2");
        assert_eq!(back.plugin_data("herdr", 8), None);
        records.set_plugin_data("herdr", 7, serde_json::Value::Null);
        assert_eq!(records.plugin_data("herdr", 7), None);
        assert!(!records.plugins.contains_key("herdr"), "an empty map goes");
        assert!(records.plugin_data("other", 7).is_some());
    }

    fn addressed(v: &str) -> FieldValue {
        FieldValue {
            v: v.into(),
            by: "me".into(),
            at: at(4),
            basis: "a1b2c3d.1765706400".into(),
            until: "change".into(),
            why: Some("The deadline point has no reply".into()),
            rules_said: None,
            seen: BTreeMap::new(),
        }
    }

    #[test]
    fn field_values_are_kept_per_item_and_cleared_one_at_a_time() {
        let mut records = Records::default();
        records.set_field(114, "addressed", Some(addressed("partly")));
        records.set_field(114, "effort", Some(addressed("3")));
        records.set_field(81, "effort", Some(addressed("2")));
        let text = serde_json::to_string_pretty(&records).unwrap();
        assert!(
            text.contains(
                r#""fields": {
    "81": {
      "effort": {
        "v": "2",
        "by": "me",
        "at": "2026-12-04T12:00:00Z",
        "basis": "a1b2c3d.1765706400",
        "until": "change",
        "why": "The deadline point has no reply"
      }
    },"#
            ),
            "{text}"
        );
        let mut back: Records = serde_json::from_str(&text).unwrap();
        assert_eq!(back, records);
        assert_eq!(back.field(114, "addressed").unwrap().v, "partly");
        back.set_field(114, "addressed", None);
        assert_eq!(back.field(114, "addressed"), None);
        assert!(back.field(114, "effort").is_some(), "the other field stays");
        back.set_field(114, "effort", None);
        back.set_field(81, "effort", None);
        assert!(!serde_json::to_string(&back).unwrap().contains("fields"));
    }

    #[test]
    fn a_records_file_from_before_fields_or_from_after_loads() {
        let old = r#"{"records": {}, "inbox": {}}"#;
        assert!(
            serde_json::from_str::<Records>(old)
                .unwrap()
                .fields
                .is_empty()
        );
        let later = r#"{"fields": {"104": {"status": {
            "v": "changes_requested", "by": "me", "at": "2026-12-14T10:00:00Z",
            "basis": "a1b2c3d.1765706400", "rules_said": "review_addressed",
            "seen": {"last_word": "outside", "latest_words": 1}, "pinned": true
        }}}}"#;
        let later: Records = serde_json::from_str(later).unwrap();
        let value = later.field(104, "status").unwrap();
        assert_eq!(
            (&value.v, value.until.as_str()),
            (&"changes_requested".into(), "change")
        );
        assert_eq!(value.rules_said.as_deref(), Some("review_addressed"));
        assert_eq!(value.seen["latest_words"], 1);
        let text = serde_json::to_string(&later).unwrap();
        assert!(
            text.contains(r#""rules_said":"review_addressed""#) && !text.contains("pinned"),
            "{text}"
        );
        assert!(is_issue_basis("issue.1765706400") && !is_issue_basis("a1b2c3d.0"));
    }

    #[test]
    fn links_are_kept_per_pull_request_and_removed_one_or_all() {
        let mut records = Records::default();
        records.link(104, 95);
        records.link(104, 96);
        records.link(104, 95);
        records.link(110, 88);
        let text = serde_json::to_string(&records).unwrap();
        assert!(
            text.contains(r#""links":{"104":[95,96],"110":[88]}"#),
            "{text}"
        );
        let mut back: Records = serde_json::from_str(&text).unwrap();
        assert_eq!(back, records);
        back.unlink(104, Some(95));
        assert_eq!(back.links[&104], BTreeSet::from([96]));
        back.unlink(104, Some(96));
        assert!(!back.links.contains_key(&104), "an empty set goes");
        back.unlink(110, None);
        assert!(!serde_json::to_string(&back).unwrap().contains("links"));
    }
}
