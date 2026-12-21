//! The config file and how the repository to show is found.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;

use crate::computed::{Computed, Extra};
use crate::rules::RepoRules;
use crate::stored::{self, FieldConfig};
use crate::units::UnitSettings;
use crate::views::{self, Defs};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffView {
    #[default]
    Unified,
    Split,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// How often the TUI reads GitHub again by itself. 0 turns that off.
    pub refresh_minutes: u64,
    pub theme: Theme,
    /// The theme a preview opens in. `t` switches it for the session.
    pub preview_theme: Theme,
    pub diff_view: DiffView,
    /// An issue with no comment or change for this many days is quiet. 0 turns that off.
    pub quiet_days: u32,
    /// The command whose Neovim draws the note tabs of an item's page, such as `["nvim"]`.
    /// Without it, gh-tui draws them.
    pub neovim: Option<Vec<String>>,
    /// Rules per repository, keyed by `OWNER/NAME`.
    pub repo: BTreeMap<String, RepoRules>,
    /// Settings per plugin, keyed by the plugin's name.
    pub plugin: BTreeMap<String, PluginSettings>,
    pub unread: Unread,
    pub units: UnitSettings,
    pub view: Defs,
    pub views: views::Settings,
    #[serde(deserialize_with = "stored::tables")]
    pub field: BTreeMap<String, FieldConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            refresh_minutes: 5,
            theme: Theme::default(),
            preview_theme: Theme::Dark,
            diff_view: DiffView::default(),
            quiet_days: 30,
            neovim: None,
            repo: BTreeMap::new(),
            plugin: BTreeMap::new(),
            unread: Unread::default(),
            units: UnitSettings::default(),
            view: Defs::default(),
            views: views::Settings::default(),
            field: BTreeMap::new(),
        }
    }
}

/// The `[unread]` section: which fields make an item unread when their value changes, when
/// an item counts as read, and whether the bottom row says what a read of GitHub changed.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Unread {
    pub fields: Vec<String>,
    pub read_when: ReadWhen,
    pub notify: bool,
}

impl Default for Unread {
    fn default() -> Self {
        Self {
            fields: vec!["status".to_owned()],
            read_when: ReadWhen::Details,
            notify: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReadWhen {
    /// Opening its details or its preview, or `u`.
    Details,
    /// Only `u`.
    Key,
}

/// What the config file changes about one plugin.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginSettings {
    /// False leaves the plugin out.
    pub enabled: bool,
    /// Keys by action name, in place of the ones the plugin's manifest gives.
    pub keys: BTreeMap<String, String>,
    /// Settings of the plugin's own, which each request it is sent carries.
    pub settings: Option<toml::Table>,
}

impl Default for PluginSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            keys: BTreeMap::new(),
            settings: None,
        }
    }
}

impl Config {
    /// Reads `path`, or the default config file when there is none, and checks its views.
    /// A config file that does not exist gives the defaults, unless it was asked for by
    /// path.
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let default_path = default_path();
        let (path, required) = match (path, &default_path) {
            (Some(path), _) => (path, true),
            (None, Some(path)) => (path.as_path(), false),
            (None, None) => return Ok(Self::default()),
        };
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .map_err(anyhow::Error::from)
                .and_then(|config| views::check(&config).map(|()| config))
                .with_context(|| format!("in config file {}", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound && !required => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("could not read {}", path.display())),
        }
    }

    pub fn rules(&self, repo: &str) -> RepoRules {
        let mut rules = self
            .written(repo)
            .map(|(_, rules)| rules.clone())
            .unwrap_or_default();
        rules.computed = Computed::new(self, Some(repo));
        rules
    }

    /// GitHub names ignore letter case.
    pub fn written(&self, repo: &str) -> Option<(&str, &RepoRules)> {
        self.repo
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(repo))
            .map(|(name, rules)| (name.as_str(), rules))
    }
}

fn default_path() -> Option<PathBuf> {
    Some(dir()?.join("config.toml"))
}

pub fn path(given: Option<&Path>) -> Option<PathBuf> {
    given.map(Path::to_path_buf).or_else(default_path)
}

pub fn add_extra(
    path: &Path,
    repo: Option<&str>,
    key: &str,
    extra: &Extra,
    ahead_of: Option<usize>,
    comment: &str,
) -> Result<()> {
    use toml_edit::{ArrayOfTables, DocumentMut, InlineTable, Item, Table, Value};

    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("could not read {}", path.display())),
    };
    let mut doc: DocumentMut = text
        .parse()
        .with_context(|| format!("in config file {}", path.display()))?;
    let mut keys = vec!["field", key];
    if let Some(repo) = repo {
        keys.splice(0..0, ["repo", repo]);
    }
    let mut table = doc.as_table_mut() as &mut dyn toml_edit::TableLike;
    for name in keys {
        let item = table.entry(name).or_insert_with(|| {
            let mut new = Table::new();
            new.set_implicit(true);
            Item::Table(new)
        });
        table = match item.as_table_like_mut() {
            Some(inner) => inner,
            None => bail!("in config file {}: `{name}` is not a table", path.display()),
        };
    }
    let mut rule = Table::new();
    rule.insert("before", toml_edit::value(&extra.before));
    rule.insert("when", toml_edit::value(&extra.when));
    rule.insert("then", toml_edit::value(&extra.then));
    let lines: Vec<String> = comment.lines().map(|line| format!("# {line}\n")).collect();
    let blank = if text.trim().is_empty() { "" } else { "\n" };
    rule.decor_mut()
        .set_prefix(format!("{blank}{}", lines.concat()));
    match table.get_mut("extra") {
        None => {
            let mut rules = ArrayOfTables::new();
            rules.push(rule);
            table.insert("extra", Item::ArrayOfTables(rules));
        }
        Some(Item::ArrayOfTables(rules)) => {
            let at = ahead_of.unwrap_or(rules.len()).min(rules.len());
            rules.insert(at, rule);
        }
        Some(Item::Value(Value::Array(rules))) => {
            let mut inline = InlineTable::new();
            for (name, value) in rule.iter() {
                if let Some(value) = value.as_value() {
                    inline.insert(name, value.clone());
                }
            }
            let at = ahead_of.unwrap_or(rules.len()).min(rules.len());
            rules.insert(at, inline);
        }
        Some(_) => bail!(
            "in config file {}: `extra` is not a list of rules",
            path.display()
        ),
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("could not create {}", dir.display()))?;
    }
    let temp = path.with_extension(format!("toml.{}.tmp", std::process::id()));
    std::fs::write(&temp, doc.to_string())
        .and_then(|()| std::fs::rename(&temp, path))
        .with_context(|| format!("could not write {}", path.display()))
}

/// gh-tui's folder in the config home: `~/.config/gh-tui`. It holds the config file and
/// the `plugins` folder.
pub fn dir() -> Option<PathBuf> {
    let config = match std::env::var_os("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
    };
    Some(config.join("gh-tui"))
}

/// The repository to show: `given` (`OWNER/NAME`), or the one the current folder's
/// `origin` remote points at.
pub fn repo(given: Option<&str>) -> Result<String> {
    if let Some(repo) = given {
        let parts: Vec<&str> = repo.split('/').collect();
        if parts.len() != 2 || parts.iter().any(|part| part.is_empty()) {
            bail!("`{repo}` is not OWNER/NAME");
        }
        return Ok(repo.to_owned());
    }
    let output = Command::new("git")
        .args(["remote", "get-url", "origin"])
        .stdin(Stdio::null())
        .output()
        .context("could not run `git`")?;
    let url = String::from_utf8_lossy(&output.stdout);
    repo_from_remote(url.trim()).context(
        "this folder has no `origin` remote on GitHub: run it inside a repository or pass -R OWNER/NAME",
    )
}

/// `OWNER/NAME` from a remote such as `git@github.com:owner/name.git` or
/// `https://github.com/owner/name`.
fn repo_from_remote(url: &str) -> Option<String> {
    let path = url.strip_suffix(".git").unwrap_or(url);
    let mut parts = path.rsplit(['/', ':']);
    let name = parts.next().filter(|part| !part.is_empty())?;
    let owner = parts.next().filter(|part| !part.is_empty())?;
    // Something must come before the owner: the host.
    parts.next()?;
    Some(format!("{owner}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remotes_in_the_usual_forms_give_owner_and_name() {
        for url in [
            "git@github.com:owner/name.git",
            "https://github.com/owner/name.git",
            "https://github.com/owner/name",
            "ssh://git@github.com/owner/name.git",
        ] {
            assert_eq!(
                repo_from_remote(url).as_deref(),
                Some("owner/name"),
                "{url}"
            );
        }
        assert_eq!(repo_from_remote(""), None);
        assert_eq!(repo_from_remote("name"), None);
    }

    fn extra(before: &str, when: &str, then: &str) -> Extra {
        Extra {
            before: before.into(),
            when: when.into(),
            then: then.into(),
        }
    }

    fn added(name: &str, text: Option<&str>, repo: Option<&str>, extra: &Extra) -> String {
        added_at(name, text, repo, extra, None)
    }

    fn added_at(
        name: &str,
        text: Option<&str>,
        repo: Option<&str>,
        extra: &Extra,
        ahead_of: Option<usize>,
    ) -> String {
        let dir = std::env::temp_dir().join(format!("gh-tui-extra-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("gh-tui/config.toml");
        if let Some(text) = text {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
        add_extra(
            &path,
            repo,
            "status",
            extra,
            ahead_of,
            "Made with R from #114.",
        )
        .unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        Config::load(Some(&path)).unwrap_or_else(|e| panic!("{e:#}\n{after}"));
        std::fs::remove_dir_all(&dir).unwrap();
        after
    }

    #[test]
    fn a_rule_goes_after_the_extra_rules_there_and_the_comments_stay() {
        let text = "# Read GitHub less often.\nrefresh_minutes = 10  # minutes\n\n\
                    # Failing checks hold it back.\n[[field.status.extra]]\n\
                    before = \"author_responded\"\n\
                    when = \"is:pr decision:changes_requested checks:failing\"\n\
                    then = \"changes_requested\"\n";
        let rule = extra(
            "reviewed",
            "is:pr has:reviewed_by label:docs",
            "not_reviewed",
        );
        let after = added("after", Some(text), None, &rule);
        assert_eq!(
            after,
            format!(
                "{text}\n# Made with R from #114.\n[[field.status.extra]]\nbefore = \"reviewed\"\n\
                 when = \"is:pr has:reviewed_by label:docs\"\nthen = \"not_reviewed\"\n"
            )
        );
    }

    #[test]
    fn a_rule_ahead_of_one_of_yours_goes_before_it_in_the_file_and_the_rules() {
        let yours = |when: &str| {
            format!(
                "[[field.status.extra]]\nbefore = \"author_responded\"\nwhen = \"{when}\"\n\
                 then = \"reviewed\"\n"
            )
        };
        let text = format!(
            "{}\n{}",
            yours("is:pr decision:changes_requested label:docs"),
            yours("is:pr decision:changes_requested checks:passing")
        );
        let rule = extra(
            "author_responded",
            "is:pr decision:changes_requested checks:passing author:bob",
            "changes_requested",
        );
        let after = added_at("ahead", Some(&text), None, &rule, Some(1));
        let at = |text: &str| after.find(text).unwrap();
        assert!(
            at("label:docs") < at("author:bob") && at("author:bob") < at("checks:passing\""),
            "{after}"
        );
        let config: Config = toml::from_str(&after).unwrap();
        let rules = config.rules("acme/rocket").computed;
        let status = rules.get("status").unwrap();
        let whens: Vec<&str> = status.rules[2..5].iter().map(|r| r.when.as_str()).collect();
        assert_eq!(
            whens,
            [
                "is:pr decision:changes_requested label:docs",
                "is:pr decision:changes_requested checks:passing author:bob",
                "is:pr decision:changes_requested checks:passing",
            ]
        );
    }

    #[test]
    fn a_rule_joins_extra_rules_written_inline_or_makes_the_file() {
        let rule = extra("new", "is:issue label:question", "answered");
        let text = "[field.status]\nextra = [\n  { before = \"reviewed\", when = \"is:pr\", \
                    then = \"reviewed\" },\n]\n";
        let after = added("inline", Some(text), None, &rule);
        assert!(
            after.starts_with("[field.status]\nextra = [\n  { before = \"reviewed\""),
            "{after}"
        );
        assert!(
            after.contains(
                "{ before = \"new\", when = \"is:issue label:question\", then = \"answered\" }"
            ),
            "{after}"
        );
        let made = added("new-file", None, None, &rule);
        assert_eq!(
            made,
            "# Made with R from #114.\n[[field.status.extra]]\nbefore = \"new\"\n\
             when = \"is:issue label:question\"\nthen = \"answered\"\n"
        );
    }

    #[test]
    fn a_rule_of_a_repository_with_its_own_rules_goes_in_its_table() {
        let text = "[repo.\"Acme/Rocket\"]\nskip_bases = [\"release\"]\n\n\
                    [repo.\"Acme/Rocket\".field.status]\nrules = [\n\
                    { when = \"is:pr has:requested\", then = \"review_requested\" },\n\
                    { when = \"is:pr\", then = \"not_reviewed\" },\n]\n";
        let rule = extra("not_reviewed", "is:pr label:docs", "review_requested");
        let after = added("repo", Some(text), Some("Acme/Rocket"), &rule);
        assert!(
            after.ends_with(
                "[[repo.\"Acme/Rocket\".field.status.extra]]\nbefore = \"not_reviewed\"\n\
                 when = \"is:pr label:docs\"\nthen = \"review_requested\"\n"
            ),
            "{after}"
        );
        let config: Config = toml::from_str(&after).unwrap();
        let rules = config.rules("acme/rocket").computed;
        assert_eq!(rules.problems(), []);
        let status = rules.get("status").unwrap();
        assert_eq!(
            status.rules[1].when, "is:pr label:docs",
            "just above not_reviewed"
        );
    }

    #[test]
    fn a_config_file_sets_rules_per_repository() {
        let config: Config = toml::from_str(
            r#"
            refresh_minutes = 0
            theme = "light"

            [repo."Owner/Name"]
            skip_bases = ["release"]
            ignore_reviewers = ["review-bot"]
            "#,
        )
        .unwrap();
        assert_eq!((config.refresh_minutes, config.theme), (0, Theme::Light));
        assert_eq!(
            (config.preview_theme, config.quiet_days),
            (Theme::Dark, 30),
            "the defaults stay"
        );
        let rules = config.rules("owner/name");
        assert_eq!(rules.skip_bases, ["release"]);
        assert!(!rules.include_drafts, "the default stays");
        assert!(config.rules("other/repo").skip_bases.is_empty());
        assert!(
            toml::from_str::<Config>("refresh = 1").is_err(),
            "a misspelt key"
        );
    }

    #[test]
    fn a_plugin_is_on_unless_the_config_turns_it_off() {
        let config: Config = toml::from_str(
            r#"
            [plugin.herdr]
            keys = { go = "H" }

            [plugin.other]
            enabled = false
            "#,
        )
        .unwrap();
        assert!(config.plugin["herdr"].enabled);
        assert_eq!(config.plugin["herdr"].keys["go"], "H");
        assert!(!config.plugin["other"].enabled);
        assert!(toml::from_str::<Config>("[plugin.x]\nenable = false").is_err());
    }

    #[test]
    fn opening_reads_an_item_and_a_change_is_told_unless_the_config_says_not() {
        assert_eq!(Config::default().unread.read_when, ReadWhen::Details);
        assert!(Config::default().unread.notify);
        let config: Config = toml::from_str("[unread]\nread_when = \"key\"").unwrap();
        assert_eq!(config.unread.read_when, ReadWhen::Key);
        assert!(config.unread.notify, "the default stays");
        let config: Config = toml::from_str("[unread]\nnotify = false").unwrap();
        assert!(!config.unread.notify);
        assert_eq!(
            config.unread.fields,
            ["status"],
            "status makes an item unread"
        );
        assert!(toml::from_str::<Config>("[unread]\nread_when = \"open\"").is_err());
    }
}
