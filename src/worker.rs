//! The worker serializes GitHub reads and confirmed writes, and caches the lists
//! for the next start. The TUI polls the records file independently so a slow
//! request can't delay local edits.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime};

use jiff::Timestamp;

use crate::cache::Cached;
use crate::github;
use crate::model::{Issue, IssueRef, Issues, Merged, Pr, Snapshot};
use crate::records::{self, Records, Todo};
use crate::units::{self, UnitSettings};

/// How often the records file is checked for a change.
const RECORDS_CHECK: Duration = Duration::from_secs(2);

pub enum Event {
    /// A read of GitHub has started.
    Fetching,
    Loaded(Result<Snapshot, String>),
    /// The open issues were read.
    Issues(Result<Issues, String>),
    Merged(Result<(Merged, Vec<IssueRef>), String>),
    /// The records file changed.
    Records(Result<Records, String>),
    /// The viewer was assigned to a pull request or an issue, which has these assignees
    /// now.
    Assigned(u64, Result<Vec<String>, String>),
    Created(u64, Box<Result<(Records, Issue), String>>),
}

enum Request {
    Refresh,
    /// Read the issues now, and with every read after this.
    Issues,
    Units,
    /// Assign this login to this pull request or issue.
    Assign(u64, String),
    CreateIssue(u64, Todo, String, String),
}

pub struct Worker {
    requests: Sender<Request>,
    events: Receiver<Event>,
    records: RecordsWatch,
    next_check: Instant,
}

impl Worker {
    /// Starts the thread, which reads GitHub at once. Each list read replaces its part of
    /// `cache`, which is kept when a read changed it. `wake` is called after every event, to
    /// make the interface take it.
    pub fn spawn(
        repo: String,
        records_path: PathBuf,
        refresh_every: Option<Duration>,
        units: UnitSettings,
        mut cache: Option<Cached>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (requests, wanted) = mpsc::channel();
        let (send, events) = mpsc::channel();
        let records = RecordsWatch::new(records_path.clone());
        std::thread::spawn(move || {
            let emit = |event| {
                let sent = send.send(event).is_ok();
                wake();
                sent
            };
            let mut fetched: Option<Instant> = None;
            let mut read_prs = true;
            let mut issues_wanted = false;
            let mut read_issues = false;
            let mut units_wanted = false;
            let mut read_units = false;
            // The lists the units are read with, the cached ones until GitHub's come.
            let cached = cache.as_ref();
            let mut prs: Vec<Pr> = cached
                .and_then(|cache| cache.prs.as_ref())
                .map(|snapshot| snapshot.prs.clone())
                .unwrap_or_default();
            let mut issues: Vec<Issue> = cached
                .and_then(|cache| cache.issues.as_ref())
                .map(|read| read.issues.clone())
                .unwrap_or_default();
            let mut assigns: Vec<(u64, String)> = Vec::new();
            loop {
                for (number, login) in assigns.drain(..) {
                    let assigned =
                        github::assign(&repo, number, &login).map_err(|e| format!("{e:#}"));
                    if !emit(Event::Assigned(number, assigned)) {
                        return;
                    }
                }
                let due = fetched
                    .zip(refresh_every)
                    .is_some_and(|(at, every)| at.elapsed() >= every);
                let mut changed = false;
                if read_prs || due {
                    emit(Event::Fetching);
                    let loaded = github::fetch(&repo).map_err(|e| format!("{e:#}"));
                    fetched = Some(Instant::now());
                    if let Ok(snapshot) = &loaded {
                        prs.clone_from(&snapshot.prs);
                        // A read as another login is not kept in this account's place.
                        cache = cache.filter(|cache| cache.is_for(&snapshot.viewer));
                        if let Some(cache) = &mut cache {
                            cache.prs = Some(snapshot.clone());
                            changed = true;
                        }
                    }
                    if !emit(Event::Loaded(loaded)) {
                        return;
                    }
                    read_issues |= issues_wanted;
                    read_units |= units_wanted;
                }
                if read_issues {
                    emit(Event::Fetching);
                    let loaded = github::fetch_issues(&repo).map_err(|e| format!("{e:#}"));
                    if let Ok(read) = &loaded {
                        issues.clone_from(&read.issues);
                        cache = cache.filter(|cache| cache.is_for(&read.viewer));
                        if let Some(cache) = &mut cache {
                            cache.issues = Some(read.clone());
                            changed = true;
                        }
                    }
                    if !emit(Event::Issues(loaded)) {
                        return;
                    }
                }
                if read_units {
                    emit(Event::Fetching);
                    let read = read_merged(&repo, &units, &records_path, &prs, &issues);
                    if let (Ok(read), Some(cache)) = (&read, &mut cache) {
                        cache.merged = Some(read.clone());
                        changed = true;
                    }
                    if !emit(Event::Merged(read.map_err(|e| format!("{e:#}")))) {
                        return;
                    }
                }
                // Lists that cannot be kept cost the next start only its head start.
                if changed && let Some(cache) = &cache {
                    let _ = cache.write();
                }
                let first = match wanted.recv_timeout(RECORDS_CHECK) {
                    Ok(request) => Some(request),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                // Several presses of the refresh key are one request.
                read_prs = false;
                read_issues = false;
                read_units = false;
                let waiting = std::iter::from_fn(|| wanted.try_recv().ok());
                for request in first.into_iter().chain(waiting) {
                    match request {
                        Request::Refresh => read_prs = true,
                        Request::Issues => {
                            read_issues = true;
                            issues_wanted = true;
                        }
                        Request::Units => {
                            read_units |= !units_wanted;
                            units_wanted = true;
                        }
                        Request::Assign(number, login) => assigns.push((number, login)),
                        Request::CreateIssue(id, expected, title, body) => {
                            let created = crate::todo::create_issue(
                                &records_path,
                                &repo,
                                id,
                                &expected,
                                &title,
                                &body,
                            )
                            .map_err(|error| format!("{error:#}"));
                            if !emit(Event::Created(id, Box::new(created))) {
                                return;
                            }
                        }
                    }
                }
            }
        });
        Self {
            requests,
            events,
            records,
            next_check: Instant::now(),
        }
    }

    /// Asks for a read of GitHub now.
    pub fn refresh(&self) {
        let _ = self.requests.send(Request::Refresh);
    }

    /// Asks for the open issues now, and with every read after this.
    pub fn want_issues(&self) {
        let _ = self.requests.send(Request::Issues);
    }

    pub fn want_units(&self) {
        let _ = self.requests.send(Request::Units);
    }

    /// Asks to assign `login` to pull request or issue `number`. The answer comes as
    /// [`Event::Assigned`].
    pub fn assign(&self, number: u64, login: String) {
        let _ = self.requests.send(Request::Assign(number, login));
    }

    pub fn create_issue(&self, id: u64, expected: Todo, title: String, body: String) -> bool {
        self.requests
            .send(Request::CreateIssue(id, expected, title, body))
            .is_ok()
    }

    /// The events that have arrived since the last call.
    pub fn events(&mut self) -> impl Iterator<Item = Event> + '_ {
        let local = if Instant::now() >= self.next_check {
            self.next_check = Instant::now() + RECORDS_CHECK;
            self.records.changed().map(Event::Records)
        } else {
            None
        };
        local.into_iter().chain(self.events.try_iter())
    }
}

fn read_merged(
    repo: &str,
    units: &UnitSettings,
    records_path: &Path,
    prs: &[Pr],
    issues: &[Issue],
) -> anyhow::Result<(Merged, Vec<IssueRef>)> {
    let now = Timestamp::now();
    let merged = match units.done_since(now) {
        Some(since) => github::fetch_merged(repo, since)?,
        None => Merged {
            fetched_at: now,
            rate_remaining: None,
            prs: Vec::new(),
        },
    };
    let links = Records::load(records_path)?.links;
    let wanted = units::links_to_read(prs, issues, &merged.prs, &links);
    let linked = github::fetch_issue_refs(repo, &wanted)?;
    Ok((merged, linked))
}

struct RecordsWatch {
    path: PathBuf,
    seen: Option<SystemTime>,
}

impl RecordsWatch {
    fn new(path: PathBuf) -> Self {
        // Include writes between App::new and the first frame.
        Self { path, seen: None }
    }

    fn changed(&mut self) -> Option<Result<Records, String>> {
        let modified = records::modified(&self.path);
        if modified == self.seen {
            return None;
        }
        self.seen = modified;
        Some(Records::load(&self.path).map_err(|e| format!("{e:#}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::stored::{self, Setting};

    #[test]
    fn a_value_set_from_the_command_line_reaches_the_tui() {
        let dir = std::env::temp_dir().join(format!("gh-tui-watch-{}", std::process::id()));
        let path = dir.join("acme/rocket.json");
        let mut watch = RecordsWatch::new(path.clone());
        assert!(watch.changed().is_none(), "no file yet");

        let config: Config = toml::from_str(
            r#"
            [field.addressed]
            on = "pr"
            options = ["yes", "partly", "no"]
            "#,
        )
        .unwrap();
        let fields = stored::fields(&config, "acme/rocket").unwrap();
        let setting = Setting {
            assignment: "addressed=partly",
            basis: Some("a1b2c3d.1765706400".into()),
            by: "me".into(),
            until: None,
            why: None,
            at: "2026-12-14T10:00:00Z".parse().unwrap(),
        };
        let (key, value) = stored::assign(&fields, &Default::default(), 114, setting).unwrap();
        Records::update(&path, |records| records.set_field(114, &key, value)).unwrap();

        let records = watch.changed().expect("the file was written").unwrap();
        assert_eq!(records.field(114, "addressed").unwrap().v, "partly");
        assert!(watch.changed().is_none(), "once for each write");
        let mut started = RecordsWatch::new(path);
        assert!(started.changed().is_some(), "catch writes during startup");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// Diff reads can span many REST pages and also run in a standalone preview, where
/// the list worker never starts. One queue keeps reads and viewed writes in order.
pub(crate) mod diffs {
    use std::collections::HashMap;
    use std::sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    };

    use crate::github::diff;
    use crate::model::{Diff, DiffInfo};

    pub enum Request {
        All(u64),
        Since(String, String),
        Commit(String),
        Viewed {
            number: u64,
            info: Arc<DiffInfo>,
            path: String,
            mark: bool,
        },
    }

    pub enum Reply {
        All(Arc<DiffInfo>, Arc<Diff>),
        Since(Result<Arc<Diff>, String>),
        Commit(Arc<Diff>),
        Viewed(String, bool),
    }

    pub type Pending = Receiver<Result<Reply, String>>;
    pub struct Worker(Sender<(Request, Sender<Result<Reply, String>>)>);

    impl Worker {
        pub fn start(repo: String) -> Self {
            let (send, receive) = mpsc::channel::<(Request, Sender<_>)>();
            std::thread::spawn(move || {
                let mut patches = HashMap::new();
                for (request, reply) in receive {
                    let result = read(&repo, request, &mut patches);
                    let _ = reply.send(result.map_err(|e| format!("{e:#}")));
                }
            });
            Self(send)
        }

        pub fn send(&self, request: Request) -> Pending {
            let (send, receive) = mpsc::channel();
            let _ = self.0.send((request, send));
            receive
        }
    }

    #[derive(Hash, PartialEq, Eq)]
    enum Key {
        Pull(u64, String, String),
        Compare(String, String),
        Commit(String),
    }

    fn read(
        repo: &str,
        request: Request,
        patches: &mut HashMap<Key, Arc<Diff>>,
    ) -> anyhow::Result<Reply> {
        let mut cached = |key: Key, fetch: &dyn Fn() -> anyhow::Result<Diff>| {
            if let Some(patch) = patches.get(&key) {
                return Ok::<_, anyhow::Error>(Arc::clone(patch));
            }
            let patch = Arc::new(fetch()?);
            patches.insert(key, Arc::clone(&patch));
            Ok(patch)
        };
        Ok(match request {
            Request::All(number) => {
                let info = diff::info(repo, number)?;
                let key = Key::Pull(number, info.base.clone(), info.head.clone());
                let changes = cached(key, &|| diff::all(repo, number, &info))?;
                Reply::All(Arc::new(info), changes)
            }
            Request::Since(base, head) => {
                let key = Key::Compare(base.clone(), head.clone());
                Reply::Since(
                    cached(key, &|| diff::since(repo, &base, &head)).map_err(|e| format!("{e:#}")),
                )
            }
            Request::Commit(oid) => Reply::Commit(cached(Key::Commit(oid.clone()), &|| {
                diff::commit(repo, &oid)
            })?),
            Request::Viewed {
                number,
                info,
                path,
                mark,
            } => {
                diff::check_revision(repo, number, &info)?;
                diff::set_viewed(&info.id, &path, mark)?;
                Reply::Viewed(path, mark)
            }
        })
    }
}
