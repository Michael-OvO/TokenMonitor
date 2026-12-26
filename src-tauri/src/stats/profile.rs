//! Claude cost by log root ("profile"): one row per root listed in
//! `CLAUDE_CONFIG_DIR`, the default directories as one, and TokenMonitor's
//! OTel ledger of headless runs on its own, last.

use crate::stats::change::ConversationKeys;
use crate::usage::integrations::{ClaudeRoot, ClaudeRootKind};
use crate::usage::parser::ParsedEntry;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileUsage {
    pub kind: ClaudeRootKind,
    /// The name given to the directory in Settings; else, for a listed root,
    /// the config directory's name, with a parent added while two listed
    /// roots would share one. The frontend names the others.
    pub name: Option<String>,
    /// The config directories behind the row (a root without its `projects`).
    pub paths: Vec<String>,
    pub cost: f64,
    pub tokens: u64,
    pub session_count: u32,
}

#[derive(Default)]
struct ProfileAcc<'a> {
    rows: usize,
    cost: f64,
    tokens: u64,
    sessions: rustc_hash::FxHashSet<&'a str>,
}

/// `rows` are live session rows already kept to the tab and period, each with
/// the index in `roots` of the root it came from. `None` unless two or more
/// profiles, the headless ledger not counted, have rows.
pub fn aggregate_profile_stats<'a>(
    roots: &[ClaudeRoot],
    rows: impl Iterator<Item = (&'a ParsedEntry, u16)>,
) -> Option<Vec<ProfileUsage>> {
    // Each listed root is a profile; the defaults share one, as does the ledger.
    let mut groups: Vec<(ClaudeRootKind, Vec<usize>)> = Vec::new();
    let mut group_of = Vec::with_capacity(roots.len());
    for (index, root) in roots.iter().enumerate() {
        let shared = (root.kind != ClaudeRootKind::Root)
            .then(|| groups.iter().position(|(kind, _)| *kind == root.kind))
            .flatten();
        let group = shared.unwrap_or_else(|| {
            groups.push((root.kind, Vec::new()));
            groups.len() - 1
        });
        groups[group].1.push(index);
        group_of.push(group);
    }
    // One profile can't be broken down (the usual case: no `CLAUDE_CONFIG_DIR`,
    // the defaults plus the ledger): skip the pass over the rows.
    let possible = groups
        .iter()
        .filter(|(kind, _)| *kind != ClaudeRootKind::Headless)
        .count();
    if possible < 2 {
        return None;
    }

    let mut accs: Vec<ProfileAcc> = groups.iter().map(|_| ProfileAcc::default()).collect();
    let mut keys = ConversationKeys::default();
    for (entry, root) in rows {
        let Some(&group) = group_of.get(usize::from(root)) else {
            continue;
        };
        let acc = &mut accs[group];
        acc.rows += 1;
        acc.cost += entry.cost_usd();
        acc.tokens += entry.total_tokens();
        // Subagent rows fold into the conversation that spawned them.
        acc.sessions.insert(keys.get(&entry.session_key).0);
    }

    let profiles = groups
        .iter()
        .zip(&accs)
        .filter(|((kind, _), acc)| *kind != ClaudeRootKind::Headless && acc.rows > 0)
        .count();
    if profiles < 2 {
        return None;
    }

    let config_dirs: Vec<&Path> = roots.iter().map(|root| config_dir(&root.path)).collect();
    let listed: Vec<usize> = (0..roots.len())
        .filter(|&i| roots[i].kind == ClaudeRootKind::Root)
        .collect();
    let listed_names = distinct_names(&listed.iter().map(|&i| config_dirs[i]).collect::<Vec<_>>());
    let name_of = |index: usize| {
        listed
            .iter()
            .position(|&i| i == index)
            .map(|at| listed_names[at].clone())
    };

    let mut out: Vec<ProfileUsage> = groups
        .iter()
        .zip(accs)
        .filter(|(_, acc)| acc.rows > 0)
        .map(|((kind, members), acc)| ProfileUsage {
            kind: *kind,
            // A name given in Settings wins; the ledger keeps the frontend's.
            name: match kind {
                ClaudeRootKind::Headless => None,
                _ => members
                    .iter()
                    .find_map(|&i| roots[i].alias.clone())
                    .or_else(|| name_of(members[0])),
            },
            paths: members
                .iter()
                .map(|&i| config_dirs[i].to_string_lossy().into_owned())
                .collect(),
            cost: acc.cost,
            tokens: acc.tokens,
            session_count: u32::try_from(acc.sessions.len()).unwrap_or(u32::MAX),
        })
        .collect();
    // Profiles by cost; the headless ledger is not a profile, so it goes last.
    out.sort_by(|a, b| {
        (a.kind == ClaudeRootKind::Headless)
            .cmp(&(b.kind == ClaudeRootKind::Headless))
            .then(b.cost.total_cmp(&a.cost))
    });
    Some(out)
}

/// A Claude root's config directory: the root without its `projects` folder.
pub(crate) fn config_dir(root: &Path) -> &Path {
    match (root.file_name(), root.parent()) {
        (Some(name), Some(parent)) if name == "projects" && !parent.as_os_str().is_empty() => {
            parent
        }
        _ => root,
    }
}

/// Each directory's last component, with parents added while two names are
/// the same (ignoring ASCII case); the full path when the parents run out.
pub(crate) fn distinct_names(dirs: &[&Path]) -> Vec<String> {
    let parts: Vec<Vec<String>> = dirs
        .iter()
        .map(|dir| {
            dir.components()
                .filter_map(|c| match c {
                    Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect()
        })
        .collect();
    let mut depth = vec![1_usize; dirs.len()];
    loop {
        let names: Vec<String> = dirs
            .iter()
            .zip(&parts)
            .zip(&depth)
            .map(|((dir, parts), &depth)| {
                if depth > parts.len() {
                    dir.to_string_lossy().into_owned()
                } else {
                    parts[parts.len() - depth..].join(std::path::MAIN_SEPARATOR_STR)
                }
            })
            .collect();
        let mut grew = false;
        for i in 0..names.len() {
            let clash = names
                .iter()
                .enumerate()
                .any(|(j, name)| j != i && name.eq_ignore_ascii_case(&names[i]));
            if clash && depth[i] <= parts[i].len() {
                depth[i] += 1;
                grew = true;
            }
        }
        if !grew {
            return names;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::subagent::AgentScope;
    use chrono::Local;
    use std::path::PathBuf;

    fn entry(session_key: &str, model: &str, input_tokens: u64) -> ParsedEntry {
        ParsedEntry {
            timestamp: Local::now(),
            model: model.into(),
            input_tokens,
            output_tokens: 0,
            cache_creation_5m_tokens: 0,
            cache_creation_1h_tokens: 0,
            cache_read_tokens: 0,
            web_search_requests: 0,
            billed_cost: None,
            unique_hash: None,
            session_key: session_key.into(),
            agent_scope: if session_key.contains(":subagent:") {
                AgentScope::Subagent
            } else {
                AgentScope::Main
            },
            session_meta: None,
        }
    }

    fn root(path: &str, kind: ClaudeRootKind) -> ClaudeRoot {
        ClaudeRoot::new(PathBuf::from(path), kind)
    }

    fn aggregate(roots: &[ClaudeRoot], rows: &[(ParsedEntry, u16)]) -> Option<Vec<ProfileUsage>> {
        aggregate_profile_stats(roots, rows.iter().map(|(entry, root)| (entry, *root)))
    }

    const SONNET: &str = "claude-sonnet-4-5";

    #[test]
    fn listed_roots_are_profiles_and_the_headless_ledger_comes_last() {
        let roots = [
            root("/home/u/.claude/projects", ClaudeRootKind::Root),
            root("/home/u/AccountB-Code/projects", ClaudeRootKind::Root),
            root("/data/claude-otel", ClaudeRootKind::Headless),
        ];
        let rows = [
            (entry("claude:a1:main", SONNET, 1_000), 0),
            // A subagent folds into the conversation that spawned it.
            (entry("claude:a1:subagent:x", SONNET, 1_000), 0),
            (entry("claude:b1:main", SONNET, 5_000), 1),
            (entry("claude:b2:main", SONNET, 5_000), 1),
            // The ledger costs the most, but still goes last.
            (entry("claude:h1:main", SONNET, 50_000), 2),
        ];
        let stats = aggregate(&roots, &rows).expect("two profiles have usage");

        let kinds: Vec<_> = stats.iter().map(|p| p.kind).collect();
        assert_eq!(
            kinds,
            [
                ClaudeRootKind::Root,
                ClaudeRootKind::Root,
                ClaudeRootKind::Headless
            ]
        );
        assert_eq!(stats[0].name.as_deref(), Some("AccountB-Code"));
        assert_eq!(stats[0].session_count, 2);
        assert_eq!(stats[0].tokens, 10_000);
        assert_eq!(stats[1].name.as_deref(), Some(".claude"));
        assert_eq!(stats[1].session_count, 1);
        assert_eq!(stats[1].tokens, 2_000);
        assert_eq!(
            stats[1].paths,
            [Path::new("/home/u/.claude").to_string_lossy()]
        );
        assert!(stats[0].cost > stats[1].cost && stats[1].cost > 0.0);
        assert_eq!(stats[2].name, None);
        assert_eq!(
            stats[2].paths,
            [Path::new("/data/claude-otel").to_string_lossy()]
        );
    }

    #[test]
    fn default_directories_are_one_profile() {
        let roots = [
            root("/cfg/claude/projects", ClaudeRootKind::Default),
            root("/home/u/.claude/projects", ClaudeRootKind::Default),
            root("/work/.claude/projects", ClaudeRootKind::Root),
        ];
        let rows = [
            (entry("claude:d1:main", SONNET, 1_000), 0),
            (entry("claude:d2:main", SONNET, 1_000), 1),
            (entry("claude:w1:main", SONNET, 1_000), 2),
        ];
        let stats = aggregate(&roots, &rows).expect("default and a listed root");

        assert_eq!(stats.len(), 2);
        let default = stats
            .iter()
            .find(|p| p.kind == ClaudeRootKind::Default)
            .unwrap();
        assert_eq!(default.name, None);
        assert_eq!(default.session_count, 2);
        assert_eq!(default.paths.len(), 2);
    }

    #[test]
    fn names_given_in_settings_win() {
        let mut default = root("/home/u/.claude/projects", ClaudeRootKind::Default);
        default.alias = Some("Personal".into());
        let mut listed = root("/work/AccountB/projects", ClaudeRootKind::Root);
        listed.alias = Some("Work".into());
        let roots = [
            root("/cfg/claude/projects", ClaudeRootKind::Default),
            default,
            listed,
        ];
        let rows = [
            (entry("claude:d1:main", SONNET, 1_000), 0),
            (entry("claude:w1:main", SONNET, 2_000), 2),
        ];
        let stats = aggregate(&roots, &rows).unwrap();
        let names: Vec<_> = stats.iter().map(|p| (p.kind, p.name.as_deref())).collect();
        assert_eq!(
            names,
            [
                (ClaudeRootKind::Root, Some("Work")),
                // The default directories stay one row, under the name given.
                (ClaudeRootKind::Default, Some("Personal")),
            ]
        );
    }

    #[test]
    fn listed_roots_with_one_name_get_their_parents() {
        let roots = [
            root("/x/work/.claude/projects", ClaudeRootKind::Root),
            root("/y/home/.claude/projects", ClaudeRootKind::Root),
            root("/z/AccountB", ClaudeRootKind::Root),
        ];
        let rows = [
            (entry("claude:a:main", SONNET, 1_000), 0),
            (entry("claude:b:main", SONNET, 2_000), 1),
            (entry("claude:c:main", SONNET, 3_000), 2),
        ];
        let stats = aggregate(&roots, &rows).unwrap();
        let mut names: Vec<_> = stats.iter().map(|p| p.name.clone().unwrap()).collect();
        names.sort();
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(
            names,
            [
                "AccountB".to_string(),
                format!("home{sep}.claude"),
                format!("work{sep}.claude"),
            ]
        );
    }

    #[test]
    fn names_fall_back_to_the_full_path() {
        // The same name all the way up (ASCII case aside): the full paths.
        let a = Path::new("/a/.claude");
        let b = Path::new("/A/.claude");
        assert_eq!(
            distinct_names(&[a, b]),
            [a.to_string_lossy(), b.to_string_lossy()]
        );
        // A relative root that is just `projects` has no parent to show.
        assert_eq!(config_dir(Path::new("projects")), Path::new("projects"));
    }

    #[test]
    fn no_breakdown_below_two_profiles() {
        let listed = [
            root("/a/projects", ClaudeRootKind::Root),
            root("/b/projects", ClaudeRootKind::Root),
            root("/otel", ClaudeRootKind::Headless),
        ];
        // One listed root plus the ledger: the ledger is not a profile.
        let rows = [
            (entry("claude:a:main", SONNET, 1_000), 0),
            (entry("claude:h:main", SONNET, 1_000), 2),
        ];
        assert!(aggregate(&listed, &rows).is_none());
        // Two listed roots, only one with usage in the period.
        assert!(aggregate(&listed, &rows[..1]).is_none());

        // Both default directories with logs, plus the ledger: one profile.
        let defaults = [
            root("/cfg/claude/projects", ClaudeRootKind::Default),
            root("/home/.claude/projects", ClaudeRootKind::Default),
            root("/otel", ClaudeRootKind::Headless),
        ];
        let rows = [
            (entry("claude:d1:main", SONNET, 1_000), 0),
            (entry("claude:d2:main", SONNET, 1_000), 1),
            (entry("claude:h:main", SONNET, 1_000), 2),
        ];
        assert!(aggregate(&defaults, &rows).is_none());
    }
}
