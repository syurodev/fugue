//! The two fake modules, of different shapes.

use std::future::ready;

use super::*;

/// Items under a folder and an id, views, and reads that wait for a click under `far`.
pub(crate) struct Example;

impl UiModule for Example {
    fn id(&self) -> &'static str {
        "example"
    }

    fn screens(&self) -> Vec<Screen> {
        let editor = Screen::new("example.editor", "Example")
            .target("folder", 1100)
            .target("id", 1100)
            .view("form")
            .view("preview")
            .field(Field::new("title", "Title", Kind::Text).max_bytes(100))
            .field(Field::new("address", "Address", Kind::HostName))
            .field(Field::new("count", "Count", Kind::Int { min: -5, max: 999_999 }))
            .field(Field::new("mode", "Mode", Kind::Enum(&["alpha", "beta"])))
            .field(Field::new("enabled", "Enabled", Kind::Bool))
            .field(Field::new("file", "File", Kind::Path))
            .field(Field::new("parent", "Parent", Kind::Ref))
            .field(Field::new("notes", "Notes", Kind::Multiline { syntax: "text" }))
            .user_only("passphrase")
            .user_only("code");
        vec![editor, Screen::new("example.locked", "Locked").needs_vault()]
    }

    fn actions(&self) -> Vec<Action> {
        vec![Action::new("example.send", "Send", "example.editor")
            .count("sent")
            .count("failed")
            .field("state", FieldLife::Changes)
            .field("reference", FieldLife::Fixed)]
    }

    /// `alpha` only reads.
    fn effect(&self, _action: &str, _target: &Target, draft: &Draft) -> Effect {
        match draft.get("mode").and_then(Value::as_text) {
            Some("alpha") => Effect::Read,
            _ => Effect::Change,
        }
    }

    fn describe(&self, _action: &str, _target: &Target, draft: &Draft) -> String {
        format!("Send {}.", draft.get("title").and_then(Value::as_text).unwrap_or("it"))
    }

    fn resolve<'a>(&'a self, at: At<'a>, target: &'a Target) -> Answer<'a, Result<Found, TargetError>> {
        // The canonical form is lower case.
        let folder = target.get("folder").unwrap_or_default().to_lowercase();
        let id = target.get("id").unwrap_or_default().to_lowercase();
        let answers = |target| Ok(Found { target, saved: Saved::new(), load: Load::Auto });
        let found = match id.as_str() {
            // A module that answers a target its screen does not have.
            "empty" => answers(Target::default()),
            "short" => answers(Target::default().with("id", "1")),
            "bidi" => answers(item("a", "1\u{202e}")),
            "broken" => Err(TargetError::Failed(Error::new(ErrorCode::Internal, "the read failed"))),
            "1" | "2" if at.workspace == "w1" => Ok(Found {
                target: Target::default().with("folder", &folder).with("id", &id),
                saved: Saved::from([("title".to_string(), Value::Text("First".to_string()))]),
                load: if folder == "far" { Load::OnClick } else { Load::Auto },
            }),
            _ => Err(TargetError::NotVisible),
        };
        Box::pin(ready(found))
    }

    fn check<'a>(&'a self, _at: At<'a>, draft: &'a Draft, saved: &'a Saved) -> Answer<'a, Result<(), Invalid>> {
        let title = draft.get("title").and_then(Value::as_text);
        let parent = draft.get("parent").and_then(Value::as_text);
        let checked = match title {
            Some("boom") => Err(Invalid::Failed(Error::new(ErrorCode::Internal, "the check failed"))),
            Some("whole") => Err(Invalid::Whole),
            Some("bad") => Err(Invalid::Field("title")),
            // Only an item that is saved may be kept as it is.
            Some("same") if saved.is_empty() => Err(Invalid::Field("title")),
            _ if parent.is_some_and(|parent| parent != "root") => Err(Invalid::Field("parent")),
            _ => Ok(()),
        };
        Box::pin(ready(checked))
    }
}

/// The fields of an outcome of `sample.run`.
pub(crate) const LONG_FIELDS: [&str; 9] = ["f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9"];

/// No items: a form with a list, a stored secret by name, and fields that decide where they go.
pub(crate) struct Sample;

impl UiModule for Sample {
    fn id(&self) -> &'static str {
        "sample"
    }

    fn screens(&self) -> Vec<Screen> {
        let entry = vec![
            Field::new("label", "Label", Kind::Text).max_bytes(20),
            Field::new("address", "Address", Kind::HostName).role(Role::Endpoint),
            Field::new("port", "Port", Kind::Int { min: 1, max: 65535 }),
            Field::new("token", "Stored token", Kind::SecretRef),
        ];
        let bundle = Screen::new("sample.bundle", "Bundle")
            .field(Field::new("name", "Name", Kind::Text))
            .field(Field::new("access_token", "Stored token", Kind::SecretRef).role(Role::Endpoint))
            .field(Field::new("anchor", "Anchor", Kind::Text).role(Role::TrustAnchor))
            .field(Field::new("entries", "Entries", Kind::List(entry)))
            .field(Field::new("short", "Short", Kind::List(vec![Field::new("label", "Label", Kind::Text)])).max_bytes(10))
            .view("summary");
        // A screen with a target in a module that resolves none.
        vec![bundle, Screen::new("sample.bare", "Bare").target("id", 16)]
    }

    /// One that may go on for long, always changes, and has more fields than an outcome has room for.
    fn actions(&self) -> Vec<Action> {
        let run = Action::new("sample.run", "Run", "sample.bundle").count("done");
        vec![LONG_FIELDS.iter().fold(run, |run, name| run.field(name, FieldLife::Fixed))]
    }
}
