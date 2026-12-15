//! The config file and how the repository to show is found.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;

use crate::computed::Computed;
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

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// How often the TUI reads GitHub again by itself. 0 turns that off.
    pub refresh_minutes: u64,
    pub theme: Theme,
    /// The theme a preview opens in. `t` switches it for the session.
    pub preview_theme: Theme,
    /// An issue with no comment or change for this many days is quiet. 0 turns that off.
    pub quiet_days: u32,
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
            quiet_days: 30,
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
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginSettings {
    /// False leaves the plugin out.
    pub enabled: bool,
    /// Keys by action name, in place of the ones the plugin's manifest gives.
    pub keys: BTreeMap<String, String>,
}

impl Default for PluginSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            keys: BTreeMap::new(),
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
