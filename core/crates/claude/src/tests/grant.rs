//! The session grant: only what is read into the closed set is offered, named and sent back.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use fugue_vendor_contract::Decision;
use serde_json::{json, Value};

use super::security::{Mask, SECRET};
use super::session::Dir;
use crate::Normalizer;

/// A project below a home directory, both real.
struct Places {
    root: Dir,
    home: String,
    project: String,
}

impl Places {
    fn new() -> Self {
        let root = Dir::new();
        let real = fs::canonicalize(&root.0).unwrap();
        let home = real.join("home");
        let project = home.join("work/project");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(real.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink("/", project.join("link")).unwrap();
        let text = |path: &Path| path.to_str().unwrap().to_owned();
        Self { home: text(&home), project: text(&project), root }
    }

    fn elsewhere(&self) -> String {
        fs::canonicalize(&self.root.0).unwrap().join("elsewhere").to_str().unwrap().to_owned()
    }

    fn normalizer(&self) -> Normalizer {
        let mut n = Normalizer::new("session-1", Arc::new(Mask));
        n.set_places(Path::new(&self.project), Some(Path::new(&self.home)));
        n.begin_turn("turn-1");
        n
    }

    /// The words of the grant offered for `suggestions`, and what allowing by it writes.
    fn offered(&self, suggestions: &Value) -> (Option<String>, String) {
        let mut n = self.normalizer();
        let ask = json!({"type":"control_request","request_id":"r","request":{"subtype":"can_use_tool",
            "tool_name":"Edit","input":{},"permission_suggestions":suggestions}});
        let card = n.normalize(ask.to_string().as_bytes()).unwrap().server_request.unwrap();
        let words = card.option_details.iter().find(|o| o.id == "allow_session").map(|o| o.kind.clone());
        assert_eq!(card.options.contains(&"allow_session".to_owned()), words.is_some());
        let decision = Decision { allow: true, allow_session: true, ..Decision::default() };
        (words, String::from_utf8(n.control_answer("r", &decision).unwrap()).unwrap())
    }
}

fn rules(rules: Value) -> Value {
    json!([{"type":"addRules","behavior":"allow","destination":"userSettings","rules":rules}])
}

fn rule(tool: &str, content: &str) -> Value {
    rules(json!([{"toolName":tool,"ruleContent":content}]))
}

fn directory(path: &str) -> Value {
    json!([{"type":"addDirectories","directories":[path],"destination":"localSettings"}])
}

fn mode(mode: &str) -> Value {
    json!([{"type":"setMode","mode":mode,"destination":"session"}])
}

#[test]
fn every_effect_is_named_and_sent_for_the_session_only() {
    let places = Places::new();
    let cases = [
        (mode("acceptEdits"), "This session: edit, move and delete files in the working directory without asking".to_owned()),
        (rule("Bash", "npm test:*"), "This session: Bash(npm test:*)".to_owned()),
        (rule("Read", "src/**"), "This session: Read(src/**)".to_owned()),
        (rule("Edit", &format!("/{}/**", places.elsewhere())), format!("This session: Edit(/{}/**)", places.elsewhere())),
        (rule("WebFetch", "domain:example.com"), "This session: WebFetch(domain:example.com)".to_owned()),
        (
            rules(json!([{"toolName":"WebSearch"},{"toolName":"mcp__db__query"}])),
            "This session: every WebSearch call; every mcp__db__query call".to_owned(),
        ),
        (rule("Bash", "git status"), "This session: Bash(git status)".to_owned()),
        (rule("Bash", "ls *"), "This session: Bash(ls *)".to_owned()),
        // Each can run any command and is offered all the same: the card shows the rule (ADR 0015).
        (rule("Bash", "git:*"), "This session: Bash(git:*)".to_owned()),
        (rule("Bash", "npm:*"), "This session: Bash(npm:*)".to_owned()),
        (rule("Bash", "cargo:*"), "This session: Bash(cargo:*)".to_owned()),
        (rule("Bash", "make:*"), "This session: Bash(make:*)".to_owned()),
        (rule("Bash", "docker:*"), "This session: Bash(docker:*)".to_owned()),
        (rule("Bash", "kubectl:*"), "This session: Bash(kubectl:*)".to_owned()),
        (rule("Bash", "go:*"), "This session: Bash(go:*)".to_owned()),
        (rule("Bash", "yarn:*"), "This session: Bash(yarn:*)".to_owned()),
        (rule("Bash", "pnpm:*"), "This session: Bash(pnpm:*)".to_owned()),
        (
            directory(&places.elsewhere()),
            format!("This session: read files in {}, and change them when edits are allowed", places.elsewhere()),
        ),
    ];
    for (suggestions, want) in cases {
        let (words, wrote) = places.offered(&suggestions);
        assert_eq!(words.as_deref(), Some(want.as_str()));
        assert!(wrote.contains(r#""destination":"session""#), "{wrote}");
        assert!(!wrote.contains("Settings"), "{wrote}");
    }
    let (_, wrote) = places.offered(&mode("acceptEdits"));
    let sent: Value = serde_json::from_str(&wrote).unwrap();
    assert_eq!(
        sent["response"]["response"]["updatedPermissions"],
        json!([{"type":"setMode","mode":"acceptEdits","destination":"session"}])
    );
}

#[test]
fn what_is_unknown_removes_widens_or_does_not_fit_offers_nothing() {
    let places = Places::new();
    let project = Path::new(&places.project);
    let above = project.parent().unwrap().to_str().unwrap().to_owned();
    let refused = [
        mode("bypassPermissions"),
        mode("auto"),
        mode("default"),
        json!([{"type":"removeRules","behavior":"deny","rules":[{"toolName":"Bash","ruleContent":"rm:*"}]}]),
        json!([{"type":"replaceRules","behavior":"allow","rules":[{"toolName":"Read"}]}]),
        json!([{"type":"addRules","behavior":"deny","rules":[{"toolName":"Read"}]}]),
        json!([{"type":"addRules","behavior":"allow","rules":[{"toolName":"Read"}],"more":true}]),
        json!([{"type":"addRules","behavior":"allow","rules":[{"toolName":"Read","more":1}]}]),
        json!([{"type":"addRules","behavior":"allow","rules":[{"toolName":"Read"}]},{"type":"new"}]),
        json!([{"type":"addRules","behavior":"allow","rules":[]}]),
        rules(json!([{"toolName":"Bash"}])),
        rules(json!([{"toolName":"Edit"}])),
        rules(json!([{"toolName":"Task"}])),
        rules(json!([{"toolName":"mcp__server"}])),
        rule("Bash", "*"),
        rule("Bash", ":*"),
        rule("Bash", "* install"),
        rule("Bash", ""),
        rule("Bash", "ls); directory /("),
        rule("Read", "//**"),
        rule("Read", "//*/x"),
        rule("Edit", "~/**"),
        rule("Edit", "/**"),
        rule("Edit", "../**"),
        rule("Read", "~other/x"),
        rule("Read", &format!("/{above}/**")),
        directory("/"),
        directory(&places.home),
        directory(&above),
        directory("relative"),
        directory(&format!("{}/link", places.project)),
        directory(&format!("{}/../../..", places.project)),
        directory(&format!("{}/absent", places.project)),
        rule("Bash", &"x".repeat(300)),
        rule("Bash", &format!("curl {SECRET}")),
        rule("Bash", "echo \u{202e}"),
        json!({}),
        json!([]),
        rules(json!([{"toolName":"Read"}])),
        rules(json!([{"toolName":"Glob"}])),
        rules(json!([{"toolName":"Grep"}])),
        rules(json!([{"toolName":"LS"}])),
        rule("WebFetch", "domain:*"),
        rule("WebFetch", "domain:*.example.com"),
        rule("WebFetch", "https://example.com/"),
        rule("Skill", "deploy"),
        rule("Bash", "b*"),
        rule("Bash", "b?sh -c true"),
        rule("Bash", "/bin/bash:*"),
        rule("Bash", "FOO=1 make:*"),
        rule("Bash", "true && bash:*"),
        rule("Bash", "cat x | sh"),
        rule("Read", "//proc/self/environ"),
        rule("Read", "//dev/**"),
        rule("Read", "//SYS/**"),
        rule("Read", &format!("/{}/**", places.home.to_uppercase())),
        directory("/proc/self"),
        directory("/dev"),
    ];
    let programs = [
        "bash",
        "sh",
        "zsh",
        "BASH",
        "sudo",
        "doas",
        "su",
        "env",
        "xargs",
        "nice",
        "nohup",
        "timeout",
        "python",
        "python3.12",
        "node",
        "perl",
        "ruby",
        "eval",
        "source",
        ".",
        "ssh",
        "npx",
        "uv",
        "find",
        "awk",
        "ipython",
        "pypy",
        "pypy3",
        "ts-node",
        "tsx",
        "Rscript",
        "pipx",
        "nix-shell",
        "coproc",
        "entr",
        "hyperfine",
        "xvfb-run",
        "fakeroot",
        "gosu",
        "cmd",
        "powershell",
        "pwsh",
        "bash.exe",
        "cmd.EXE",
        "PowerShell.Exe",
        "sudo.exe",
    ];
    let programs = programs.iter().flat_map(|name| [rule("Bash", &format!("{name}:*")), rule("Bash", &format!("{name} -c x"))]);
    for suggestions in refused.into_iter().chain(programs) {
        let (words, wrote) = places.offered(&suggestions);
        assert_eq!(words, None, "{suggestions}");
        assert!(!wrote.contains("updatedPermissions"), "{wrote}");
    }
}
