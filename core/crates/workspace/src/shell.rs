//! The shell rules of one workspace.

use fugue_shellrules::{self as rules, Options, TagPolicy};

use crate::config::{glob, EffectiveConfig, EnvTagRule};

/// What the rules say about a command Fugue is about to run.
#[derive(Clone, PartialEq, Eq)]
pub struct ShellEval {
    pub ask: bool,
    pub allowed: bool,
    pub risk: rules::Risk,
    pub rule: Option<rules::Rule>,
    /// A word of the command; it may hold a secret.
    pub target: String,
    pub env_tag: String,
}

/// The target is left out.
impl std::fmt::Debug for ShellEval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShellEval")
            .field("ask", &self.ask)
            .field("allowed", &self.allowed)
            .field("rule", &self.rule)
            .finish_non_exhaustive()
    }
}

/// The tag of the first rule whose pattern matches `target`.
pub fn resolve_env_tag<'a>(rules: &'a [EnvTagRule], target: &str) -> Option<&'a str> {
    rules.iter().find(|rule| !target.is_empty() && glob::matches(&rule.pattern, target) == Some(true)).map(|rule| rule.tag.as_str())
}

/// The word of the command that names a tagged target: one whose tag asks wins over an earlier
/// one that does not.
fn command_target(config: &EffectiveConfig, tags: &dyn TagPolicy, command: &str) -> (String, String) {
    let mut first: Option<(String, String)> = None;
    for parsed in rules::split(command).unwrap_or_default() {
        let values = parsed.env.iter().chain(&parsed.args).filter_map(|word| word.split_once('=').map(|(_, value)| value));
        let words = std::iter::once(parsed.name.as_str())
            .chain(parsed.args.iter().map(String::as_str))
            .chain(parsed.redirects.iter().map(String::as_str))
            .chain(values);
        for word in words {
            let Some(tag) = resolve_env_tag(&config.policy.env_tags, word) else {
                continue;
            };
            if tags.requires_confirmation(tag) {
                return (word.to_owned(), tag.to_owned());
            }
            first.get_or_insert_with(|| (word.to_owned(), tag.to_owned()));
        }
    }
    first.unwrap_or_default()
}

fn with_options<T>(config: &EffectiveConfig, tags: &dyn TagPolicy, target: &str, env_tag: &str, run: impl FnOnce(&Options<'_>) -> T) -> T {
    let roots: Vec<String> = config.roots.iter().map(|root| root.path.clone()).collect();
    run(&Options {
        roots: &roots,
        shell_ask: &config.policy.shell_ask,
        shell_allow: &config.policy.shell_allow,
        target,
        env_tag,
        tags: Some(tags),
    })
}

/// Judges `command` against the workspace's roots, lists and environment tags.
pub fn evaluate_shell(config: &EffectiveConfig, tags: &dyn TagPolicy, command: &str) -> ShellEval {
    let (target, env_tag) = command_target(config, tags, command);
    with_options(config, tags, &target, &env_tag, |options| {
        let verdict = rules::inspect(command, options);
        ShellEval {
            ask: verdict.ask,
            allowed: rules::is_allowed(command, options),
            risk: verdict.risk,
            rule: verdict.rule,
            target: target.clone(),
            env_tag: env_tag.clone(),
        }
    })
}

/// Whether `shell_allow` permits `command` on `target`.
pub fn is_shell_allowed(config: &EffectiveConfig, tags: &dyn TagPolicy, command: &str, target: &str) -> bool {
    let env_tag = resolve_env_tag(&config.policy.env_tags, target).unwrap_or_default();
    with_options(config, tags, target, env_tag, |options| rules::is_allowed(command, options))
}
