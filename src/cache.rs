//! The lists last read of GitHub for a repository, kept on disk for each account so that
//! the TUI can show them as it starts, while it reads GitHub again.
//! `docs/adr/0022-the-tui-starts-on-the-lists-it-read-last.md` says whose lists they
//! are and what rows from them leave alone.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::model::{IssueRef, Issues, Merged, Snapshot};

/// Changes when what is kept changes its shape or its meaning, so that lists an older
/// gh-tui wrote are not used.
const VERSION: u32 = 2;

/// Who reads GitHub: the host the `gh` CLI reads and the login it reads as, in lowercase,
/// as GitHub compares them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    host: String,
    login: String,
}

impl Account {
    pub fn login(&self) -> &str {
        &self.login
    }

    pub fn new(host: &str, login: &str) -> Self {
        Self {
            host: host.to_lowercase(),
            login: login.to_lowercase(),
        }
    }
}

/// The lists read last for a repository and an account, each as it was when its read
/// worked, and the folder they are kept in.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cached {
    #[serde(skip)]
    dir: PathBuf,
    version: u32,
    account: Account,
    /// `OWNER/NAME`, in lowercase.
    repo: String,
    pub prs: Option<Snapshot>,
    pub issues: Option<Issues>,
    pub merged: Option<(Merged, Vec<IssueRef>)>,
}

impl Cached {
    /// The lists kept in `dir` for `repo` (`OWNER/NAME`) as `account`. Empty when there are
    /// none, they cannot be read, or they say another repository, account or version.
    pub fn open(dir: &Path, account: Account, repo: &str) -> Self {
        let none = Self {
            dir: dir.to_owned(),
            version: VERSION,
            account,
            repo: repo.to_lowercase(),
            prs: None,
            issues: None,
            merged: None,
        };
        none.read().unwrap_or(none)
    }

    fn read(&self) -> Option<Self> {
        let text = std::fs::read_to_string(self.file()?).ok()?;
        let kept: Self = serde_json::from_str(&text).ok()?;
        let ours = kept.version == self.version
            && kept.account == self.account
            && kept.repo == self.repo
            && kept.prs.as_ref().is_none_or(|prs| self.is_for(&prs.viewer))
            && kept
                .issues
                .as_ref()
                .is_none_or(|issues| self.is_for(&issues.viewer));
        ours.then(|| Self {
            dir: self.dir.clone(),
            ..kept
        })
    }

    /// Whether `login`, the viewer GitHub gave, is the account the lists are kept for.
    pub fn is_for(&self, login: &str) -> bool {
        login.to_lowercase() == self.account.login
    }

    /// Keeps the lists, in place of those kept before, where only the owner can read them.
    pub fn write(&self) -> Result<()> {
        let path = self.file().context("no file for these lists")?;
        let parent = path.parent().context("no folder for these lists")?;
        let mut folders = std::fs::DirBuilder::new();
        folders.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folders, 0o700);
        folders
            .create(parent)
            .with_context(|| format!("could not create {}", parent.display()))?;
        let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let text = serde_json::to_vec(self)?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let written = options
            .open(&temp)
            .and_then(|mut out| out.write_all(&text))
            .and_then(|()| std::fs::rename(&temp, &path));
        if written.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        written.with_context(|| format!("could not write {}", path.display()))
    }

    /// `DIR/HOST/LOGIN/OWNER/NAME.json`. `None` when a part would not be one plain name.
    fn file(&self) -> Option<PathBuf> {
        let (owner, name) = self.repo.split_once('/')?;
        let parts = [self.account.host.as_str(), &self.account.login, owner, name];
        let plain = |part: &str| {
            !part.is_empty() && part != "." && part != ".." && !part.contains(['/', '\\', '\0'])
        };
        if !parts.into_iter().all(plain) {
            return None;
        }
        Some(
            self.dir
                .join(&self.account.host)
                .join(&self.account.login)
                .join(owner)
                .join(format!("{name}.json")),
        )
    }
}

/// The folder the lists are kept in, in gh-tui's folder in the cache home.
pub fn dir() -> Option<PathBuf> {
    let cache = match std::env::var_os("XDG_CACHE_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME")?).join(".cache"),
    };
    Some(cache.join("gh-tui").join("snapshots"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github;
    use serde_json::Value;

    const AT: &str = "2026-12-08T09:00:00Z";

    fn snapshot() -> Snapshot {
        let pages = include_str!("../tests/fixtures/rocket.json");
        github::parse("acme/rocket", pages, AT.parse().unwrap()).unwrap()
    }

    fn issues() -> Issues {
        let pages = include_str!("../tests/fixtures/issues.json");
        github::parse_issues("acme/rocket", pages, AT.parse().unwrap()).unwrap()
    }

    fn merged() -> Merged {
        let pages = include_str!("../tests/fixtures/merged.json");
        github::parse_merged("acme/rocket", pages, AT.parse().unwrap()).unwrap()
    }

    /// A folder of its own for the test `name`, empty.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gh-tui-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn ann() -> Account {
        Account::new("github.com", "ann")
    }

    /// Every list, kept in `dir` for ann.
    fn kept(dir: &Path) -> Cached {
        let mut cached = Cached::open(dir, ann(), "acme/rocket");
        cached.prs = Some(snapshot());
        cached.issues = Some(issues());
        let linked = IssueRef {
            number: 61,
            title: "Closed long ago".to_owned(),
        };
        cached.merged = Some((merged(), vec![linked]));
        cached
    }

    fn is_empty(cached: &Cached) -> bool {
        cached.prs.is_none() && cached.issues.is_none() && cached.merged.is_none()
    }

    #[test]
    fn lists_written_for_an_account_are_read_back_for_it() {
        let dir = scratch("back");
        let mut written = kept(&dir);
        written.merged = None;
        written.write().unwrap();

        let read = Cached::open(&dir, Account::new("GitHub.com", "Ann"), "Acme/Rocket");
        let prs = read.prs.unwrap();
        assert_eq!(prs.prs.len(), snapshot().prs.len());
        assert_eq!(prs.fetched_at, snapshot().fetched_at);
        assert_eq!(prs.prs[1].requested, ["ann", "flight-software"]);
        assert_eq!(read.issues.unwrap().issues.len(), issues().issues.len());
        assert!(read.merged.is_none());
        let file = dir.join("github.com/ann/acme/rocket.json");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&file), 0o600, "only the owner reads them");
            assert_eq!(
                mode(&dir.join("github.com")),
                0o700,
                "or sees whose they are"
            );
        }
        let left: Vec<_> = std::fs::read_dir(file.parent().unwrap()).unwrap().collect();
        assert_eq!(left.len(), 1, "no temporary file is left");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lists_that_are_missing_or_cannot_be_read_are_not_used() {
        let dir = scratch("unreadable");
        assert!(
            is_empty(&Cached::open(&dir, ann(), "acme/rocket")),
            "missing"
        );

        let file = dir.join("github.com/ann/acme/rocket.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        for text in ["", "not json", "{\"version\": 1}", "[1, 2"] {
            std::fs::write(&file, text).unwrap();
            let read = Cached::open(&dir, ann(), "acme/rocket");
            assert!(is_empty(&read), "{text:?}");
        }
        kept(&dir).write().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, &text[..text.len() / 2]).unwrap();
        assert!(
            is_empty(&Cached::open(&dir, ann(), "acme/rocket")),
            "cut short"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lists_kept_for_another_repository_account_or_version_are_not_used() {
        let dir = scratch("other");
        kept(&dir).write().unwrap();
        let bob = Account::new("github.com", "bob");
        assert!(is_empty(&Cached::open(&dir, bob, "acme/rocket")));
        let ghe = Account::new("ghe.example.com", "ann");
        assert!(is_empty(&Cached::open(&dir, ghe, "acme/rocket")));
        assert!(is_empty(&Cached::open(&dir, ann(), "acme/probe")));

        // A file in ann's place that says it is someone else's, or of another repository,
        // or of another version.
        let file = dir.join("github.com/ann/acme/rocket.json");
        let text = std::fs::read_to_string(&file).unwrap();
        let swaps = [
            ("\"login\":\"ann\"", "\"login\":\"bob\""),
            ("\"host\":\"github.com\"", "\"host\":\"ghe.example.com\""),
            ("\"repo\":\"acme/rocket\"", "\"repo\":\"acme/probe\""),
            ("\"version\":2", "\"version\":1"),
            ("\"viewer\":\"ann\"", "\"viewer\":\"bob\""),
        ];
        for (from, to) in swaps {
            assert!(text.contains(from), "{from}");
            std::fs::write(&file, text.replacen(from, to, 1)).unwrap();
            assert!(is_empty(&Cached::open(&dir, ann(), "acme/rocket")), "{to}");
        }
        let mut other = kept(&dir);
        other.issues.as_mut().unwrap().viewer = "bob".to_owned();
        other.write().unwrap();
        assert!(is_empty(&Cached::open(&dir, ann(), "acme/rocket")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lists_are_for_the_login_they_were_kept_for() {
        let cached = Cached::open(Path::new("/cache"), ann(), "acme/rocket");
        assert!(cached.is_for("ann") && cached.is_for("Ann"));
        assert!(!cached.is_for("bob"));
    }

    #[test]
    fn a_name_that_would_leave_its_folder_has_no_file() {
        let file =
            |account: Account, repo: &str| Cached::open(Path::new("/cache"), account, repo).file();
        assert!(file(ann(), "acme/rocket").is_some());
        for repo in [
            "../rocket",
            "acme/..",
            "acme",
            "acme/",
            "/rocket",
            "acme/rocket/x",
        ] {
            assert!(file(ann(), repo).is_none(), "{repo}");
        }
        assert!(file(Account::new("github.com", ".."), "acme/rocket").is_none());
        assert!(file(Account::new("", "ann"), "acme/rocket").is_none());
    }

    /// Every key of `value` below `path`, an array's items as `[]`.
    fn keys(value: &Value, path: &str, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    let path = format!("{path}.{key}");
                    if !out.contains(&path) {
                        out.push(path.clone());
                    }
                    keys(value, &path, out);
                }
            }
            Value::Array(items) => {
                for item in items {
                    keys(item, &format!("{path}[]"), out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn the_shape_of_what_is_kept_changes_only_with_its_version() {
        let mut shape = Vec::new();
        keys(
            &serde_json::to_value(kept(Path::new("/cache"))).unwrap(),
            "",
            &mut shape,
        );
        shape.sort();
        let shape = shape.join("\n");
        assert_eq!(
            shape,
            SHAPE.trim(),
            "What is kept changed its shape. Bump VERSION, so that files an older gh-tui \
             wrote are not read, then put the new shape in SHAPE."
        );
    }

    /// Every key of the lists kept, as [`keys`] lists them.
    const SHAPE: &str = "
.account
.account.host
.account.login
.issues
.issues.enabled
.issues.fetched_at
.issues.issues
.issues.issues[].assignees
.issues.issues[].author
.issues.issues[].author_on_team
.issues.issues[].comment_count
.issues.issues[].comments
.issues.issues[].comments[].at
.issues.issues[].comments[].author
.issues.issues[].comments[].is_bot
.issues.issues[].comments[].on_team
.issues.issues[].created_at
.issues.issues[].fixes
.issues.issues[].labels
.issues.issues[].latest
.issues.issues[].milestone
.issues.issues[].number
.issues.issues[].thumbs_up
.issues.issues[].title
.issues.issues[].updated_at
.issues.issues[].url
.issues.rate_remaining
.issues.viewer
.merged
.merged[].fetched_at
.merged[].prs
.merged[].prs[].author
.merged[].prs[].base
.merged[].prs[].closes
.merged[].prs[].closes[].number
.merged[].prs[].closes[].title
.merged[].prs[].head
.merged[].prs[].is_fork
.merged[].prs[].merged_at
.merged[].prs[].number
.merged[].prs[].title
.merged[].prs[].url
.merged[].rate_remaining
.merged[][].number
.merged[][].title
.prs
.prs.fetched_at
.prs.prs
.prs.prs[].assignees
.prs.prs[].author
.prs.prs[].base
.prs.prs[].checks
.prs.prs[].closes
.prs.prs[].closes[].number
.prs.prs[].closes[].title
.prs.prs[].comments
.prs.prs[].comments[].at
.prs.prs[].comments[].author
.prs.prs[].comments[].is_bot
.prs.prs[].decision
.prs.prs[].head
.prs.prs[].head_oid
.prs.prs[].is_draft
.prs.prs[].is_fork
.prs.prs[].labels
.prs.prs[].number
.prs.prs[].pushed_at
.prs.prs[].requested
.prs.prs[].reviews
.prs.prs[].reviews[].at
.prs.prs[].reviews[].author
.prs.prs[].reviews[].state
.prs.prs[].threads
.prs.prs[].threads.answered
.prs.prs[].threads.resolved
.prs.prs[].threads.seen
.prs.prs[].threads.total
.prs.prs[].title
.prs.prs[].updated_at
.prs.prs[].url
.prs.rate_remaining
.prs.repo
.prs.viewer
.repo
.version
";
}
