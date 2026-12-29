//! What the model is told of the memory tools: the names, the words and the argument schemas,
//! started from the ones the Go host served (`fugue_memory_write` says one sentence more since).
//! `testdata/tools.txt` is them; a change of a tool changes it.

use crate::{instructions_preamble, ToolName};

#[test]
fn every_tool_declares_the_words_and_arguments_on_file() {
    let declared = ToolName::ALL.map(|name| {
        let tool = name.tool();
        assert!(serde_json::from_str::<serde_json::Value>(tool.input_schema).is_ok(), "{}", tool.name);
        format!("tool {} {:?}\n{}\n{}\n", tool.name, tool.descriptor.risk, tool.description, tool.input_schema)
    });
    let told = format!("{}instructions\n{}\n", declared.concat(), instructions_preamble());
    assert_eq!(told, include_str!("../../testdata/tools.txt"));
}
