//! The compiled shortcut and alias tables.

use crate::config::schema::{AliasMap, ShortcutConfig, SnippetConfig};
use crate::term::profile::PathStyle;
use crate::win::paths;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetCondition {
    /// Normalized lowercase command names (e.g. `["agy", "claude"]`).
    pub commands: Vec<String>,
    pub expansion: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    /// Token typed on the command line (e.g. `--bypass`).
    pub trigger: String,
    /// Default expansion when no condition matches; empty means conditional-only.
    pub expansion: String,
    pub conditions: Vec<SnippetCondition>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    pub id: String,
    pub label: String,
    /// The token typed on the command line, including its sigil: `@tibet`.
    pub sigil: String,
    pub path: String,
    pub icon: String,
    pub color: Option<String>,
    /// Parent folder name for bulk-added subfolder shortcuts; `None` for manual shortcuts.
    pub group: Option<String>,
    pub order: i32,
}

impl Shortcut {
    /// The replacement text for this shortcut in a given shell.
    pub fn expansion(&self, style: PathStyle) -> String {
        paths::for_shell(&self.path, style)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tables {
    pub shortcuts: Vec<Shortcut>,
    /// First-word aliases: `gs` -> `git status`.
    pub aliases: Vec<(String, String)>,
    /// Custom snippets expandable anywhere on a command line, with optional command conditions.
    pub snippets: Vec<Snippet>,
}

impl Tables {
    #[cfg(test)]
    pub fn from_config(shortcuts: &[ShortcutConfig], aliases: &AliasMap) -> (Self, Vec<String>) {
        Self::from_all(shortcuts, aliases, &[])
    }

    pub fn from_all(
        shortcuts: &[ShortcutConfig],
        aliases: &AliasMap,
        snippets: &[SnippetConfig],
    ) -> (Self, Vec<String>) {
        let mut problems = Vec::new();
        let mut out = Vec::new();

        for (i, cfg) in shortcuts.iter().enumerate() {
            if cfg.path.trim().is_empty() {
                problems.push(format!("shortcut #{} has no path", i + 1));
                continue;
            }
            let id = if cfg.id.trim().is_empty() {
                problems.push(format!("shortcut #{} has no id", i + 1));
                continue;
            } else {
                cfg.id.trim().to_string()
            };

            // A sigil is a token typed at a command line, so it has to be one word and it has to
            // be ASCII: expansion works by sending backspaces, and counting those correctly for
            // multi-byte input is not something a shell's echo makes possible to verify.
            let sigil = if cfg.sigil.trim().is_empty() {
                format!("@{id}")
            } else {
                cfg.sigil.trim().to_string()
            };
            if sigil.contains(char::is_whitespace) || !sigil.is_ascii() {
                problems.push(format!(
                    "shortcut \"{id}\": sigil \"{sigil}\" must be one ASCII word"
                ));
                continue;
            }

            out.push(Shortcut {
                label: if cfg.label.trim().is_empty() {
                    id.clone()
                } else {
                    cfg.label.clone()
                },
                id,
                sigil,
                path: cfg.path.clone(),
                icon: if cfg.icon.trim().is_empty() {
                    "builtin:folder".into()
                } else {
                    cfg.icon.clone()
                },
                color: cfg.color.clone().filter(|c| !c.trim().is_empty()),
                group: cfg
                    .group
                    .as_deref()
                    .map(str::trim)
                    .filter(|g| !g.is_empty())
                    .map(str::to_owned),
                order: cfg.order,
            });
        }

        // The order the user gave, then by label. Lookup is by exact match so nothing here can
        // shadow anything — but this *is* the order the completion menu offers, and a list that
        // reordered itself as it narrowed would move the row under the highlight.
        out.sort_by(|a, b| {
            a.order
                .cmp(&b.order)
                .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
        });

        let mut alias_list: Vec<(String, String)> = aliases
            .iter()
            .filter(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty())
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        alias_list.sort_by(|a, b| a.0.cmp(&b.0));

        let mut snippet_list = Vec::new();
        for (i, cfg) in snippets.iter().enumerate() {
            let trigger = cfg.trigger.trim();
            if trigger.is_empty() {
                if !cfg.expansion.trim().is_empty()
                    || cfg
                        .conditions
                        .iter()
                        .any(|c| !c.command.trim().is_empty() || !c.expansion.trim().is_empty())
                {
                    problems.push(format!("snippet #{} has no trigger", i + 1));
                }
                continue;
            }
            if trigger.contains(char::is_whitespace) || !trigger.is_ascii() {
                problems.push(format!(
                    "snippet \"{trigger}\": trigger must be one ASCII word"
                ));
                continue;
            }
            let default_expansion = cfg.expansion.trim();
            if default_expansion.contains(['\n', '\r', '\t']) {
                problems.push(format!(
                    "snippet \"{trigger}\": expansion cannot contain tabs or newlines"
                ));
                continue;
            }

            let mut conditions = Vec::new();
            for cond in &cfg.conditions {
                let exp = cond.expansion.trim();
                if exp.contains(['\n', '\r', '\t']) {
                    problems.push(format!(
                        "snippet \"{trigger}\": conditional expansion cannot contain tabs or newlines"
                    ));
                    continue;
                }
                let commands: Vec<String> = cond
                    .command
                    .split(',')
                    .filter_map(normalize_command_name)
                    .collect();
                if commands.is_empty() || exp.is_empty() {
                    continue;
                }
                conditions.push(SnippetCondition {
                    commands,
                    expansion: exp.to_string(),
                });
            }

            if default_expansion.is_empty() && conditions.is_empty() {
                continue;
            }

            snippet_list.push(Snippet {
                trigger: trigger.to_string(),
                expansion: default_expansion.to_string(),
                conditions,
            });
        }

        (
            Tables {
                shortcuts: out,
                aliases: alias_list,
                snippets: snippet_list,
            },
            problems,
        )
    }

    pub fn find_sigil(&self, token: &str) -> Option<&Shortcut> {
        self.shortcuts
            .iter()
            .find(|s| s.sigil.eq_ignore_ascii_case(token))
    }

    pub fn find_alias(&self, word: &str) -> Option<&str> {
        self.aliases
            .iter()
            .find(|(k, _)| k == word)
            .map(|(_, v)| v.as_str())
    }

    /// Resolve a snippet for `token` given the current segment's command (`cmd`) and the
    /// immediately preceding token (`prev`). Conditional rules are checked in order; the default
    /// expansion is used when no condition matches.
    pub fn find_snippet(
        &self,
        token: &str,
        cmd: Option<&str>,
        prev: Option<&str>,
    ) -> Option<&str> {
        let snippet = self
            .snippets
            .iter()
            .find(|s| s.trigger.eq_ignore_ascii_case(token))?;
        let norm_cmd = cmd.and_then(normalize_command_name);
        let norm_prev = prev.and_then(normalize_command_name);

        for cond in &snippet.conditions {
            let matched = cond.commands.iter().any(|wanted| {
                norm_cmd.as_deref() == Some(wanted.as_str())
                    || norm_prev.as_deref() == Some(wanted.as_str())
            });
            if matched {
                return Some(cond.expansion.as_str());
            }
        }
        (!snippet.expansion.is_empty()).then_some(snippet.expansion.as_str())
    }

    /// Find the most specific shortcut whose folder contains `cwd` (exact match or ancestor).
    pub fn find_shortcut_for_cwd(&self, cwd: &str) -> Option<&Shortcut> {
        let cwd_key = normalize_dir_key(cwd)?;
        self.shortcuts
            .iter()
            .filter_map(|shortcut| {
                let key = normalize_dir_key(&shortcut.path)?;
                let matches = cwd_key == key
                    || (cwd_key.starts_with(&key)
                        && cwd_key.as_bytes().get(key.len()) == Some(&b'\\'));
                matches.then_some((key.len(), shortcut))
            })
            .max_by_key(|(len, _)| *len)
            .map(|(_, shortcut)| shortcut)
    }
}

fn normalize_dir_key(raw: &str) -> Option<String> {
    let path = crate::win::repo_icon::normalize_cwd(raw)?;
    let s = path.to_string_lossy();
    let normalized = s
        .trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    (!normalized.is_empty()).then_some(normalized)
}

/// Normalize a command token for snippet condition matching: strip surrounding quotes and path
/// prefix, lowercase, and strip common Windows executable extensions (`.exe`, `.cmd`, `.bat`, `.ps1`).
pub fn normalize_command_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    let stripped = base
        .strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".cmd"))
        .or_else(|| base.strip_suffix(".bat"))
        .or_else(|| base.strip_suffix(".ps1"))
        .unwrap_or(&base);
    (!stripped.is_empty()).then(|| stripped.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(id: &str, path: &str) -> ShortcutConfig {
        ShortcutConfig {
            id: id.into(),
            label: String::new(),
            sigil: String::new(),
            path: path.into(),
            icon: String::new(),
            color: None,
            group: None,
            order: 0,
        }
    }

    #[test]
    fn exact_sigil_lookup_ignores_ascii_case() {
        let mut shortcut = cfg("nyx", r"C:\Nyx");
        shortcut.sigil = "@NyX".into();
        let (tables, _) = Tables::from_config(&[shortcut], &Default::default());
        for token in ["@nyx", "@NYX", "@NyX"] {
            assert_eq!(tables.find_sigil(token).unwrap().id, "nyx");
        }
    }

    #[test]
    fn a_missing_sigil_defaults_to_the_id() {
        let (t, problems) = Tables::from_config(&[cfg("tibet", r"C:\x")], &Default::default());
        assert!(problems.is_empty());
        assert_eq!(t.shortcuts[0].sigil, "@tibet");
        assert_eq!(t.shortcuts[0].label, "tibet");
        assert_eq!(t.shortcuts[0].icon, "builtin:folder");
    }

    #[test]
    fn a_shortcut_without_a_path_is_reported_not_silently_dropped() {
        let (t, problems) = Tables::from_config(&[cfg("broken", "")], &Default::default());
        assert!(t.shortcuts.is_empty());
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("path"));
    }

    #[test]
    fn a_sigil_with_a_space_is_refused() {
        // Expansion replaces the token before the cursor, and a token cannot contain a space.
        let mut c = cfg("x", r"C:\x");
        c.sigil = "@my folder".into();
        let (t, problems) = Tables::from_config(&[c], &Default::default());
        assert!(t.shortcuts.is_empty());
        assert!(problems[0].contains("one ASCII word"));
    }

    #[test]
    fn a_non_ascii_sigil_is_refused() {
        // Backspace counting against a shell's echo is only sound for ASCII.
        let mut c = cfg("x", r"C:\x");
        c.sigil = "@café".into();
        let (t, problems) = Tables::from_config(&[c], &Default::default());
        assert!(t.shortcuts.is_empty());
        assert!(problems[0].contains("one ASCII word"));
    }

    #[test]
    fn expansion_is_per_shell() {
        let (t, _) = Tables::from_config(
            &[cfg("tibet", r"C:\Users\Nihil\Desktop\Free Tibet")],
            &Default::default(),
        );
        let s = &t.shortcuts[0];
        assert_eq!(
            s.expansion(PathStyle::Windows),
            "\"C:\\Users\\Nihil\\Desktop\\Free Tibet\""
        );
        assert_eq!(
            s.expansion(PathStyle::Msys),
            "'/c/Users/Nihil/Desktop/Free Tibet'"
        );
        assert_eq!(
            s.expansion(PathStyle::Wsl),
            "\"$(wslpath -u 'C:\\Users\\Nihil\\Desktop\\Free Tibet')\""
        );
    }

    #[test]
    fn ordering_follows_order_then_label() {
        let mut a = cfg("a", r"C:\a");
        a.order = 20;
        a.label = "Zebra".into();
        let mut b = cfg("b", r"C:\b");
        b.order = 10;
        b.label = "Apple".into();
        let (t, _) = Tables::from_config(&[a, b], &Default::default());
        assert_eq!(t.shortcuts[0].label, "Apple");
        assert_eq!(t.shortcuts[1].label, "Zebra");
    }

    #[test]
    fn aliases_skip_blank_entries() {
        let mut map = AliasMap::new();
        map.insert("gs".into(), "git status".into());
        map.insert("empty".into(), "  ".into());
        let (t, _) = Tables::from_config(&[], &map);
        assert_eq!(t.find_alias("gs"), Some("git status"));
        assert_eq!(t.find_alias("empty"), None);
    }

    #[test]
    fn find_shortcut_for_cwd_matches_exact_nested_and_deepest() {
        let parent = cfg("gloria", r"C:\Users\you\Desktop\projectGloria");
        let child = ShortcutConfig {
            label: "Nyx".into(),
            ..cfg("nyx", r"C:\Users\you\Desktop\projectGloria\Nyx")
        };
        let (t, _) = Tables::from_config(&[parent, child], &Default::default());

        assert_eq!(
            t.find_shortcut_for_cwd(r"C:\Users\you\Desktop\projectGloria\Nyx")
                .map(|s| s.label.as_str()),
            Some("Nyx")
        );
        assert_eq!(
            t.find_shortcut_for_cwd(r"C:\Users\you\Desktop\projectGloria\Nyx\src\ui")
                .map(|s| s.label.as_str()),
            Some("Nyx")
        );
        // Path boundary check: Nyx2 must not match Nyx, so it falls back to projectGloria.
        assert_eq!(
            t.find_shortcut_for_cwd(r"C:\Users\you\Desktop\projectGloria\Nyx2")
                .map(|s| s.id.as_str()),
            Some("gloria")
        );
        // WSL path normalization works too.
        assert_eq!(
            t.find_shortcut_for_cwd("/mnt/c/Users/you/Desktop/projectGloria/Nyx/src")
                .map(|s| s.label.as_str()),
            Some("Nyx")
        );
        assert!(t.find_shortcut_for_cwd(r"C:\Windows").is_none());
    }

    #[test]
    fn snippet_conditions_match_command_or_prev_and_fall_back_to_default() {
        use crate::config::schema::{SnippetConditionConfig, SnippetConfig};

        let snippets = vec![SnippetConfig {
            trigger: "--bypass".into(),
            expansion: "--dangerously-skip-permissions".into(),
            conditions: vec![
                SnippetConditionConfig {
                    command: "codex".into(),
                    expansion: "--yolo".into(),
                },
                SnippetConditionConfig {
                    command: "agy, claude".into(),
                    expansion: "--dangerously-skip-permissions".into(),
                },
            ],
        }];
        let (t, problems) = Tables::from_all(&[], &Default::default(), &snippets);
        assert!(problems.is_empty(), "{problems:?}");

        assert_eq!(t.find_snippet("--bypass", Some("codex"), Some("codex")), Some("--yolo"));
        assert_eq!(
            t.find_snippet("--bypass", Some(r"C:\tools\Codex.EXE"), Some("--model")),
            Some("--yolo")
        );
        assert_eq!(t.find_snippet("--bypass", Some("npx"), Some("codex")), Some("--yolo"));
        assert_eq!(
            t.find_snippet("--bypass", Some("claude"), Some("claude")),
            Some("--dangerously-skip-permissions")
        );
        assert_eq!(
            t.find_snippet("--BYPASS", Some("agy"), Some("--fast")),
            Some("--dangerously-skip-permissions")
        );
        assert_eq!(
            t.find_snippet("--bypass", Some("other"), Some("other")),
            Some("--dangerously-skip-permissions")
        );
    }

    #[test]
    fn conditional_only_snippet_does_not_expand_for_unmatched_command() {
        use crate::config::schema::{SnippetConditionConfig, SnippetConfig};

        let snippets = vec![SnippetConfig {
            trigger: "--bypass".into(),
            expansion: String::new(),
            conditions: vec![SnippetConditionConfig {
                command: "codex".into(),
                expansion: "--yolo".into(),
            }],
        }];
        let (t, problems) = Tables::from_all(&[], &Default::default(), &snippets);
        assert!(problems.is_empty());
        assert_eq!(t.find_snippet("--bypass", Some("codex"), Some("codex")), Some("--yolo"));
        assert_eq!(t.find_snippet("--bypass", Some("echo"), Some("echo")), None);
    }

    #[test]
    fn snippet_with_whitespace_trigger_is_reported() {
        use crate::config::schema::SnippetConfig;

        let snippets = vec![SnippetConfig {
            trigger: "bad trigger".into(),
            expansion: "--yolo".into(),
            conditions: vec![],
        }];
        let (t, problems) = Tables::from_all(&[], &Default::default(), &snippets);
        assert!(t.snippets.is_empty());
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("one ASCII word"));
    }
}
