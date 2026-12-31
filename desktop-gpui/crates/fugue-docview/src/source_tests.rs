//! Naming the language of a bare fence writes nothing into a text (FUG-716): what is judged, parsed and copied is what
//! came in, at every length it streams through. Only the name a header shows is added.

use gpui::SharedString;

use crate::depth;
use crate::parts::{drawn, of_message, Given, Verdict, View};

/// A closing fence indented less than the list item's content: the item ends and the line opens a fence of its own.
const SHORT_CLOSE: &str = "1. Start:\n\n   ```\n   npm start\n  ```\n\n2. Check:\n\n   ```\n   curl localhost:80\n   ```\n";

fn nested() -> String {
    format!("1. a\n\n   ```\n   x\n  ```\n\n   ```\n   ```\n\n{}", "<div>".repeat(40))
}

fn judge(_: usize, text: &SharedString) -> Verdict {
    if depth::drawable(text) {
        Verdict::Drawn
    } else {
        Verdict::Refused
    }
}

/// The texts the views are handed for `source`.
fn handed(source: &str) -> Vec<SharedString> {
    let whole = SharedString::from(source.to_owned());
    let parts = of_message(&whole, &mut judge).unwrap_or_else(|| vec![View::Prose(whole.clone())]);
    parts.iter().filter_map(|part| part.text().cloned()).collect()
}

#[test]
fn a_text_reaches_its_views_as_it_was_written() {
    let nested = nested();
    let documents =
        [SHORT_CLOSE, nested.as_str(), "Run:\n\n```\ngit status\n```\n", "- ```\n  cargo build\n  ```\n> ```\n> ls -la\n> ```\n"];
    for document in documents {
        for (end, _) in document.char_indices().skip(1).chain([(document.len(), ' ')]) {
            let streamed = &document[..end];
            for text in handed(streamed) {
                // A refused part is shown as written, inside a fence of the app's own.
                let written = text.starts_with('*') || text.starts_with("```as-written");
                assert!(written || streamed.contains(text.as_str()), "{streamed:?} gave {text:?}");
                assert!(depth::drawable(&text), "{streamed:?} hands on what cannot be drawn");
            }
        }
        let text = SharedString::from(document.to_owned());
        let mut room = 1 << 20;
        let parts = drawn(&text, &Given::new(&[]), &mut room).unwrap_or_else(|| panic!("no parts"));
        for text in parts.iter().filter_map(View::text) {
            assert!(text.starts_with('*') || document.contains(text.as_str()), "{text:?}");
        }
    }
}

#[test]
fn only_a_closed_bare_fence_is_named_and_math_never() {
    let named = |source: &str| {
        let parts = handed_parts(source);
        parts.into_iter().find_map(|part| match part {
            View::Code { language, .. } => Some(language.map(|l| l.to_string())),
            _ => None,
        })
    };
    assert_eq!(named("```\ngit status\n```\n"), Some(Some("bash".into())));
    assert_eq!(named("```\ngit status\n"), Some(None));
    assert_eq!(named("```rust\nlet a = 1;\n"), Some(Some("rust".into())));
    assert_eq!(named("$$\ngit status\n$$\n"), Some(None));
}

fn handed_parts(source: &str) -> Vec<View> {
    of_message(&SharedString::from(source.to_owned()), &mut judge).unwrap_or_default()
}
