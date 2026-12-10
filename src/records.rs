//! What someone found by reading a pull request's review: a note and a verdict; or a note
//! on an issue, which has no verdict. Records are kept in one JSON file per repository,
//! which the TUI and the `note` command both write. GitHub numbers issues and pull
//! requests from one sequence, so a number never names both.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context as _, Result};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::model::{Issue, Pr};
use crate::rules::Row;

/// How the basis of an issue starts, so that the `note` command can tell an issue from a
/// pull request without asking GitHub.
pub const ISSUE_BASIS: &str = "issue.";

/// What is still outstanding on the pull request, in the reader's judgment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
pub enum Verdict {
    #[serde(rename = "none")]
    #[value(name = "none")]
    Nothing,
    #[serde(rename = "some")]
    #[value(name = "some")]
    Something,
    #[serde(rename = "blocking")]
    Blocking,
}

impl Verdict {
    pub const ALL: [Self; 3] = [Self::Nothing, Self::Something, Self::Blocking];

    pub fn words(self) -> &'static str {
        match self {
            Self::Nothing => "nothing outstanding",
            Self::Something => "some points open",
            Self::Blocking => "blocking point open",
        }
    }

    /// The name `note --verdict` takes: `none`, `some` or `blocking`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Nothing => "none",
            Self::Something => "some",
            Self::Blocking => "blocking",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub verdict: Option<Verdict>,
    pub by: String,
    pub at: Timestamp,
    /// The [`basis`] of the pull request as the reader saw it.
    pub basis: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Records {
    #[serde(default)]
    pub records: BTreeMap<u64, Record>,
    /// What each plugin keeps about pull requests: by plugin name, then pull request
    /// number. gh-tui stores it and hands it back to the plugin, and never reads it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plugins: BTreeMap<String, BTreeMap<u64, serde_json::Value>>,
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

/// Names the state of a pull request that a reading is about: its head commit and the
/// time of its latest review or comment. Comments by bots do not count.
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

    /// True when a rule only approximates the status and no current verdict says what a
    /// reader found.
    pub fn needs_reading(&self, row: &Row) -> bool {
        let read = matches!(
            self.standing(&row.pr),
            Some(Standing::Current(record)) if record.verdict.is_some()
        );
        row.is_approximate() && !read
    }

    /// What `plugin` keeps about pull request `pr`.
    pub fn plugin_data(&self, plugin: &str, pr: u64) -> Option<&serde_json::Value> {
        self.plugins.get(plugin)?.get(&pr)
    }

    /// Replaces what `plugin` keeps about pull request `pr`. `null` removes it.
    pub fn set_plugin_data(&mut self, plugin: &str, pr: u64, data: serde_json::Value) {
        if data.is_null() {
            if let Some(kept) = self.plugins.get_mut(plugin) {
                kept.remove(&pr);
                if kept.is_empty() {
                    self.plugins.remove(plugin);
                }
            }
        } else {
            self.plugins
                .entry(plugin.to_owned())
                .or_default()
                .insert(pr, data);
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
    /// the TUI and one from the command line do not undo each other.
    pub fn update(path: &Path, change: impl FnOnce(&mut Self)) -> Result<Self> {
        let mut records = Self::load(path)?;
        change(&mut records);
        let dir = path.parent().context("the records path has no folder")?;
        std::fs::create_dir_all(dir)
            .with_context(|| format!("could not create {}", dir.display()))?;
        let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let text = serde_json::to_string_pretty(&records)? + "\n";
        std::fs::write(&temp, text)
            .and_then(|()| std::fs::rename(&temp, path))
            .with_context(|| format!("could not write {}", path.display()))?;
        Ok(records)
    }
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
    use crate::rules::{RepoRules, Status, rows};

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
        }
    }

    fn record(pr: &Pr, verdict: Option<Verdict>) -> Record {
        Record {
            note: "Read it.".into(),
            verdict,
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
        records.records.insert(7, record(&pr, None));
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
                verdict: None,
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
    fn only_a_current_verdict_ends_the_need_for_reading() {
        let mut pr = pr();
        let snapshot = crate::model::Snapshot {
            repo: "owner/name".into(),
            viewer: "me".into(),
            fetched_at: at(8),
            rate_remaining: None,
            prs: vec![pr.clone()],
        };
        let row = rows(&snapshot, &RepoRules::default()).remove(0);
        assert_eq!(row.status, Status::Reviewed);

        let mut records = Records::default();
        assert!(records.needs_reading(&row));
        records.records.insert(7, record(&pr, None));
        assert!(records.needs_reading(&row), "a note alone is not a verdict");
        records
            .records
            .insert(7, record(&pr, Some(Verdict::Nothing)));
        assert!(!records.needs_reading(&row));

        pr.head_oid = "fedcba9876543210".into();
        records
            .records
            .insert(7, record(&pr, Some(Verdict::Nothing)));
        assert!(
            records.needs_reading(&row),
            "the verdict is about another commit"
        );
    }

    #[test]
    fn update_keeps_what_another_writer_added() {
        let dir = std::env::temp_dir().join(format!("gh-tui-test-{}", std::process::id()));
        let path = dir.join("owner/name.json");
        let pr = pr();
        Records::update(&path, |r| {
            r.records.insert(1, record(&pr, None));
        })
        .unwrap();
        let both = Records::update(&path, |r| {
            r.records.insert(2, record(&pr, Some(Verdict::Blocking)));
        })
        .unwrap();
        assert_eq!(both.records.len(), 2);
        assert_eq!(Records::load(&path).unwrap(), both);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"verdict\": \"blocking\""), "{text}");
        assert!(!text.contains("plugins"), "no plugin has kept anything");
        std::fs::remove_dir_all(dir).unwrap();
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
}
