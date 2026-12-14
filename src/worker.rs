//! The TUI's background thread. It reads GitHub when asked and at a set interval, makes
//! the changes to GitHub the user confirmed, and watches the records file for writes from
//! the command line. Changes and reads take turns, so a read never shows a pull request as
//! it was before a change that has been made.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime};

use crate::github;
use crate::model::{Issues, Snapshot};
use crate::records::{self, Records};

/// How often the records file is checked for a change.
const RECORDS_CHECK: Duration = Duration::from_secs(2);

pub enum Event {
    /// A read of GitHub has started.
    Fetching,
    Loaded(Result<Snapshot, String>),
    /// The open issues were read.
    Issues(Result<Issues, String>),
    /// The records file changed.
    Records(Result<Records, String>),
    /// The viewer was assigned to a pull request or an issue, which has these assignees
    /// now.
    Assigned(u64, Result<Vec<String>, String>),
}

enum Request {
    Refresh,
    /// Read the issues now, and with every read after this.
    Issues,
    /// Assign this login to this pull request or issue.
    Assign(u64, String),
}

pub struct Worker {
    requests: Sender<Request>,
    events: Receiver<Event>,
}

impl Worker {
    /// Starts the thread, which reads GitHub at once. `wake` is called after every event,
    /// to make the interface take it.
    pub fn spawn(
        repo: String,
        records_path: PathBuf,
        refresh_every: Option<Duration>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (requests, wanted) = mpsc::channel();
        let (send, events) = mpsc::channel();
        std::thread::spawn(move || {
            let emit = |event| {
                let sent = send.send(event).is_ok();
                wake();
                sent
            };
            let mut records_watch = RecordsWatch::new(records_path);
            let mut fetched: Option<Instant> = None;
            let mut read_prs = true;
            // Issues are read only once the Issues tab has asked for them.
            let mut issues_wanted = false;
            let mut read_issues = false;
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
                if read_prs || due {
                    emit(Event::Fetching);
                    let loaded = github::fetch(&repo).map_err(|e| format!("{e:#}"));
                    fetched = Some(Instant::now());
                    if !emit(Event::Loaded(loaded)) {
                        return;
                    }
                    read_issues |= issues_wanted;
                }
                if read_issues {
                    emit(Event::Fetching);
                    let loaded = github::fetch_issues(&repo).map_err(|e| format!("{e:#}"));
                    if !emit(Event::Issues(loaded)) {
                        return;
                    }
                }
                if let Some(records) = records_watch.changed()
                    && !emit(Event::Records(records))
                {
                    return;
                }
                let first = match wanted.recv_timeout(RECORDS_CHECK) {
                    Ok(request) => Some(request),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                // Several presses of the refresh key are one request.
                read_prs = false;
                read_issues = false;
                let waiting = std::iter::from_fn(|| wanted.try_recv().ok());
                for request in first.into_iter().chain(waiting) {
                    match request {
                        Request::Refresh => read_prs = true,
                        Request::Issues => {
                            read_issues |= !issues_wanted;
                            issues_wanted = true;
                        }
                        Request::Assign(number, login) => assigns.push((number, login)),
                    }
                }
            }
        });
        Self { requests, events }
    }

    /// Asks for a read of GitHub now.
    pub fn refresh(&self) {
        let _ = self.requests.send(Request::Refresh);
    }

    /// Asks for the open issues now, and with every read after this.
    pub fn want_issues(&self) {
        let _ = self.requests.send(Request::Issues);
    }

    /// Asks to assign `login` to pull request or issue `number`. The answer comes as
    /// [`Event::Assigned`].
    pub fn assign(&self, number: u64, login: String) {
        let _ = self.requests.send(Request::Assign(number, login));
    }

    /// The events that have arrived since the last call.
    pub fn events(&self) -> impl Iterator<Item = Event> + '_ {
        self.events.try_iter()
    }
}

/// Watches the records file for writes from the command line, such as `gh-tui note` and
/// `gh-tui set`.
struct RecordsWatch {
    path: PathBuf,
    seen: Option<SystemTime>,
}

impl RecordsWatch {
    fn new(path: PathBuf) -> Self {
        let seen = records::modified(&path);
        Self { path, seen }
    }

    /// The records as the file holds them, when it was written since the last call.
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

        // What `gh-tui set 114 addressed=partly` does.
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
        let (key, value) = stored::assign(&fields, 114, setting).unwrap();
        Records::update(&path, |records| records.set_field(114, &key, value)).unwrap();

        let records = watch.changed().expect("the file was written").unwrap();
        assert_eq!(records.field(114, "addressed").unwrap().v, "partly");
        assert!(watch.changed().is_none(), "once for each write");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
