//! What the host links by itself, from what a session said or ran and from a pull request: the
//! port of the rules of `workitems_observer.go`, with caps the Go host does not have.
//!
//! All of the text read here is untrusted: a prompt, what an agent wrote, what a tool returned,
//! a branch name and a pull request title. It can make only what these rules let it make.
//! - A link from the session to an item: at most [`SESSION_LINKS`] a session, and apart from
//!   them [`SESSION_SUGGESTIONS`] suggestions, counting every link the session has. Past that
//!   nothing new is linked and no item is made for it.
//! - A Jira item, only of a known project on the one configured site or of a browse address on a
//!   configured site, and only together with such a link. A mention makes none. A key names no
//!   item of a site the workspace does not configure.
//! - A snapshot, only from a configured tool that succeeded, only of the key its input named, and
//!   only of an item the session is linked to.
//! - A link that is there is written again only to confirm a suggestion, so its last time is
//!   when it was made or confirmed. Only the frozen Electron app orders by it.
//! - An item and its links are written together, and only while the vault has not been locked
//!   since the reading of the text began.
//!
//! Callers: `observer` and `refresh`.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use fugue_platform::errcode::Code;
use fugue_vault::{Snapshot, State, Vault};
use fugue_workitems::{
    default_key_prefix, detect_keys, parse_browse_url, parse_transcript_snapshot, project_from_key, validate_jira_key, AutoItem, AutoLink,
    KeyMatch, KnownProjects, LinkSource, LinkState, LinkTargetKind, MatchKind, WorkItems,
};
use fugue_workspace::config::{path_matches, McpTool};
use fugue_workspace::{read_git_branch, Root};

use super::pr::PullRequest;
use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::services::transcript::Transcripts;
use crate::services::workspace::WorkspaceHost;

/// The most keys of one text that are acted on.
pub(super) const KEYS_PER_TEXT: usize = 16;
/// The most items one session is linked to by the host.
pub(super) const SESSION_LINKS: usize = 64;
/// The most items suggested to one session: what an agent only mentions takes no place of a
/// link.
pub(super) const SESSION_SUGGESTIONS: usize = 16;
/// The most links of one target that are counted.
const LINK_ROWS: usize = 1024;
/// The most items one pull request is linked to.
pub(super) const PR_LINKS: usize = 8;
/// The most bytes of a text that is searched for keys.
pub(super) const SCANNED_BYTES: usize = 256 * 1024;
/// How long a repository may take to say its branch.
const BRANCH_WAIT: Duration = Duration::from_secs(2);

/// What one committed item of a session holds for the rules.
pub(super) enum Said {
    /// What the user sent.
    Prompt(String),
    /// What the agent wrote or a command named.
    Mention(String),
    Tool {
        name: String,
        input: String,
        output: String,
        succeeded: bool,
        at: Option<SystemTime>,
    },
}

/// What of a workspace the rules read.
pub(super) struct Facts {
    pub(super) workspace_id: String,
    /// The roots that may be used.
    pub(super) roots: Vec<Root>,
    pub(super) sites: Vec<String>,
    fields: Vec<String>,
    tools: Vec<McpTool>,
    pub(super) known: KnownProjects,
}

impl Facts {
    /// The keys of `text`, with browse addresses of `sites`.
    pub(super) fn keys(&self, text: &str, sites: &[String]) -> Vec<KeyMatch> {
        let mut end = text.len().min(SCANNED_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        // An address teaches its project to the set, for this text only.
        let mut known = self.known.clone();
        detect_keys(&text[..end], &mut known, sites)
    }

    /// The keys a request names in its branch and title, each once.
    pub(super) fn request_keys(&self, pr: &PullRequest) -> Vec<KeyMatch> {
        let mut found = self.keys(&pr.head, &[]);
        found.extend(self.keys(&pr.title, &self.sites));
        distinct(found)
    }
}

/// What a link points at and how many items the host may link to it.
struct Target {
    kind: LinkTargetKind,
    reference: String,
    cap: usize,
    /// The reference of a branch that is linked with the target, before it, as Go does.
    branch: Option<String>,
    /// The vault as it was when the reading of the text began.
    under: Snapshot,
}

/// Why a link was not made, when it may be made on another day.
#[derive(Clone, Copy)]
pub(super) enum Unlinked {
    /// An item that is not there yet, a spent budget or a failure.
    Later,
    /// A key that names nothing, in a workspace with no one site to make its item on.
    Nowhere,
}

/// Each key once, so that a text which repeats one takes one place. An address says more than a
/// bare key and takes its place.
fn distinct(found: Vec<KeyMatch>) -> Vec<KeyMatch> {
    let mut out: Vec<KeyMatch> = Vec::new();
    for each in found {
        let same = |kept: &&mut KeyMatch| {
            kept.key == each.key && (kept.site.is_empty() || each.site.is_empty() || kept.site.eq_ignore_ascii_case(&each.site))
        };
        match out.iter_mut().find(same) {
            Some(kept) if kept.site.is_empty() => *kept = each,
            Some(_) => {}
            None => out.push(each),
        }
    }
    out
}

/// The branch checked out at `root`, read where it may block.
pub(super) async fn branch_of(root: &str) -> Option<String> {
    let root = root.to_owned();
    let read = tokio::task::spawn_blocking(move || read_git_branch(&root));
    tokio::time::timeout(BRANCH_WAIT, read).await.ok()?.ok()?
}

/// The services the rules write through.
pub(super) struct Linker {
    pub(super) items: WorkItems,
    pub(super) workspaces: Arc<WorkspaceHost>,
    pub(super) transcripts: Arc<Transcripts>,
    pub(super) vault: Vault,
    pub(super) logger: Arc<HostLogger>,
}

impl Linker {
    pub(super) fn unlocked(&self) -> bool {
        self.vault.snapshot().state == State::Unlocked
    }

    /// The word of a failure and its code: never a text of the item.
    pub(super) fn warn(&self, what: &str, code: Code) {
        self.logger.log(LogLevel::Warn, &format!("work items: {what}: {code}"));
    }

    pub(super) async fn facts(&self, workspace_id: &str) -> Option<Facts> {
        let workspace = match self.workspaces.loaded_now(workspace_id).await {
            Ok(workspace) => workspace,
            Err(err) => {
                self.warn("read the workspace", err.code());
                return None;
            }
        };
        let jira = workspace.config.jira;
        let mut known = match self.items.known_projects(&jira.projects).await {
            Ok(known) => known,
            Err(err) => {
                self.warn("read the known projects", err.code());
                return None;
            }
        };
        let board = self.items.get_board(workspace_id).await.map(|board| board.key_prefix).unwrap_or_default();
        let prefix = [board, workspace.config.tasks_key_prefix].into_iter().find(|prefix| !prefix.is_empty());
        known.add(&prefix.unwrap_or_else(|| default_key_prefix(&workspace.name)));
        let (missing, invalid) = (workspace.missing_roots, workspace.invalid_roots);
        let roots = workspace.roots.into_iter().filter(|root| !missing.contains(&root.name) && !invalid.contains_key(&root.name));
        Some(Facts {
            workspace_id: workspace_id.to_owned(),
            roots: roots.collect(),
            sites: jira.sites,
            fields: jira.fields,
            tools: jira.mcp_tools,
            known,
        })
    }

    /// The item a key or address names, if it is there.
    async fn resolve(&self, facts: &Facts, found: &KeyMatch) -> Option<String> {
        if found.kind == MatchKind::Url {
            let jira = self.items.find_jira_by_key(&found.key).await.ok()?;
            return jira.into_iter().find(|item| item.external_site.eq_ignore_ascii_case(&found.site)).map(|item| item.item_id);
        }
        let mut local = self.items.find_local_by_key(&facts.workspace_id, &found.key).await.ok()?;
        if local.len() == 1 {
            return local.pop().map(|item| item.item_id);
        }
        let mut jira = self.items.find_jira_by_key(&found.key).await.ok()?;
        // Another client may use the same key on a site of theirs.
        jira.retain(|item| facts.sites.iter().any(|site| site.trim().eq_ignore_ascii_case(&item.external_site)));
        if jira.len() != 1 {
            return None;
        }
        jira.pop().map(|item| item.item_id)
    }

    /// The Jira item to make for a key that names none: on the site of its address, or on the one
    /// configured site.
    fn to_make(facts: &Facts, found: &KeyMatch) -> Option<AutoItem> {
        let site = match (found.kind, facts.sites.as_slice()) {
            (MatchKind::Url, _) => found.site.clone(),
            (MatchKind::Key, [site]) => site.clone(),
            _ => return None,
        };
        Some(AutoItem::Jira { workspace_id: facts.workspace_id.clone(), site, key: found.key.clone() })
    }

    async fn state_of(&self, item_id: &str, kind: LinkTargetKind, reference: &str) -> Result<Option<LinkState>, Unlinked> {
        let state = self.items.link_state(item_id, kind, reference).await;
        state.map_err(|err| {
            self.warn("read a link", err.code());
            Unlinked::Later
        })
    }

    /// Links the item `found` names to `target`, within its budgets. `made` counts the items
    /// this made, and no more are made once it is at `most`. A budget of the target that is
    /// spent is no reason to try again.
    async fn link(
        &self,
        facts: &Facts,
        found: &KeyMatch,
        target: &Target,
        (source, state, create): (LinkSource, LinkState, bool),
        (made, most): (&mut usize, usize),
    ) -> Result<(), Unlinked> {
        let rows = self.items.linked_items(target.kind, &target.reference, LINK_ROWS).await;
        let rows = rows.map_err(|err| {
            self.warn("read the links", err.code());
            Unlinked::Later
        })?;
        let suggested = rows.iter().filter(|(_, state)| *state == LinkState::Suggested).count();
        let full = rows.len() - suggested >= target.cap;
        let item = match self.resolve(facts, found).await {
            Some(item_id) => {
                let allowed = match self.state_of(&item_id, target.kind, &target.reference).await? {
                    Some(LinkState::Linked | LinkState::Dismissed) => true,
                    Some(LinkState::Suggested) => state == LinkState::Suggested || !full,
                    None if state == LinkState::Suggested => suggested < SESSION_SUGGESTIONS,
                    None => !full,
                };
                if !allowed {
                    return Ok(());
                }
                AutoItem::There(item_id)
            }
            None if !create => return Err(Unlinked::Later),
            None if full => return Ok(()),
            None => match Self::to_make(facts, found) {
                // No one site to make it on: looked at again only now and then.
                None => return Err(Unlinked::Nowhere),
                Some(_) if *made >= most => return Err(Unlinked::Later),
                Some(item) => item,
            },
        };
        let branch = target.branch.iter().map(|branch| (LinkTargetKind::Branch, branch.clone()));
        let targets = branch.chain([(target.kind, target.reference.clone())]).collect();
        let link = AutoLink { item, targets, source, state };
        let new = self.items.link_automatically(link, target.under.clone()).await.map_err(|err| {
            self.warn("link an item", err.code());
            Unlinked::Later
        })?;
        *made += usize::from(new);
        Ok(())
    }

    /// What one item of the session says. Nothing is done while the vault is locked.
    pub(super) async fn session(&self, session_id: &str, said: Said) {
        let under = self.vault.snapshot();
        if under.state != State::Unlocked {
            return;
        }
        let session = match self.transcripts.records().snapshot(session_id).await {
            Ok(session) => session,
            Err(_) => return self.warn("read the session", Code::Internal),
        };
        let Some(facts) = self.facts(&session.workspace_id).await else { return };
        let target = Target { kind: LinkTargetKind::Session, reference: session_id.to_owned(), cap: SESSION_LINKS, branch: None, under };
        match said {
            Said::Prompt(text) => {
                for found in distinct(facts.keys(&text, &facts.sites)).iter().take(KEYS_PER_TEXT) {
                    let how = (LinkSource::Prompt, LinkState::Linked, true);
                    // What is not linked now is linked when it is named again.
                    let _ = self.link(&facts, found, &target, how, (&mut 0, SESSION_LINKS)).await;
                }
                self.branch(&facts, &session.workspace_root, &target).await;
            }
            Said::Mention(text) => self.mention(&facts, &text, &target).await,
            Said::Tool { name, input, output, succeeded, at } => {
                let rule = facts.tools.iter().find(|tool| path_matches(&tool.pattern, &name) == Some(true));
                let Some(rule) = rule else { return self.mention(&facts, &output, &target).await };
                // A call that failed or was denied read nothing.
                if succeeded {
                    self.read_by_tool(&facts, &target, (&rule.key_input, &input), &output, at).await;
                }
            }
        }
    }

    /// Keys an agent only mentioned suggest items that exist already.
    async fn mention(&self, facts: &Facts, text: &str, target: &Target) {
        for found in distinct(facts.keys(text, &facts.sites)).iter().take(KEYS_PER_TEXT) {
            let how = (LinkSource::Mention, LinkState::Suggested, false);
            let _ = self.link(facts, found, target, how, (&mut 0, 0)).await;
        }
    }

    /// The keys of the branch of the session's root link the session and the branch.
    async fn branch(&self, facts: &Facts, root_name: &str, target: &Target) {
        let Some(root) = facts.roots.iter().find(|root| !root_name.is_empty() && root.name == root_name) else { return };
        let Some(branch) = branch_of(&root.path).await else { return };
        let branched = Some(format!("{}:{branch}", root.name));
        let with_branch = Target { reference: target.reference.clone(), branch: branched, under: target.under.clone(), ..*target };
        for found in distinct(facts.keys(&branch, &[])).iter().take(KEYS_PER_TEXT) {
            let how = (LinkSource::Branch, LinkState::Linked, true);
            let _ = self.link(facts, found, &with_branch, how, (&mut 0, SESSION_LINKS)).await;
        }
    }

    /// A tracker's tool: the key its input names is linked, and what it returned about that key
    /// is kept as the item's snapshot.
    async fn read_by_tool(&self, facts: &Facts, target: &Target, (key_input, input): (&str, &str), output: &str, at: Option<SystemTime>) {
        let Some(found) = named_by(facts, key_input, input) else { return };
        let how = (LinkSource::McpRead, LinkState::Linked, true);
        let _ = self.link(facts, &found, target, how, (&mut 0, SESSION_LINKS)).await;
        if output.trim().is_empty() {
            return;
        }
        let at = at.unwrap_or_else(SystemTime::now);
        let Some((_, snapshot)) = parse_transcript_snapshot(output, &facts.fields, at).filter(|(key, _)| *key == found.key) else {
            return self.logger.log(LogLevel::Debug, "work items: a tool result held no snapshot of the key asked for");
        };
        // The item the call named, on the site of its address.
        let Some(item_id) = self.resolve(facts, &found).await else { return };
        // Written only while this session is linked to it: a link the user dismissed stops it.
        if let Err(err) = self.items.upsert_snapshot_from(&item_id, snapshot, &target.reference, target.under.clone()).await {
            self.warn("keep a snapshot", err.code());
        }
    }

    /// The keys of the branch and title of one request link it. `made` counts the items made by
    /// one refresh, of which there are at most `most`. An error says that a key is left, the
    /// sooner of the two when there are both.
    pub(super) async fn pull_request(
        &self,
        facts: &Facts,
        pr: &PullRequest,
        (made, most): (&mut usize, usize),
        under: &Snapshot,
    ) -> Result<(), Unlinked> {
        let target = Target { kind: LinkTargetKind::Pr, reference: pr.reference(), cap: PR_LINKS, branch: None, under: under.clone() };
        let mut left = Ok(());
        for found in facts.request_keys(pr).iter().take(KEYS_PER_TEXT) {
            let how = (LinkSource::Pr, LinkState::Linked, true);
            if let Err(why) = self.link(facts, found, &target, how, (&mut *made, most)).await {
                if !matches!(left, Err(Unlinked::Later)) {
                    left = Err(why);
                }
            }
        }
        left
    }
}

/// The key the field `key_input` of a tool's input names: a browse address of a configured site
/// or a key.
fn named_by(facts: &Facts, key_input: &str, input: &str) -> Option<KeyMatch> {
    let input: serde_json::Value = serde_json::from_str(input).ok()?;
    let value = input.get(key_input)?.as_str()?.trim();
    if let Some((site, key)) = parse_browse_url(value) {
        let configured = facts.sites.iter().any(|known| known.trim().eq_ignore_ascii_case(&site));
        let project = project_from_key(&key).to_owned();
        return configured.then_some(KeyMatch { key, project, site, kind: MatchKind::Url });
    }
    validate_jira_key(value).ok()?;
    let project = project_from_key(value).to_owned();
    // As a key in a text: of a project that is known.
    facts.known.has(&project).then(|| KeyMatch { key: value.to_owned(), project, site: String::new(), kind: MatchKind::Key })
}
