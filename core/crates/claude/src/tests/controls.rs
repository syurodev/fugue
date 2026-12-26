use fugue_vendor_contract::{CommandResult, LoginState, Observation};
use serde_json::json;

use super::{read, Plain};
use crate::*;

#[test]
fn bounds_on_what_reaches_argv_or_a_request() {
    assert!(validate_model("").and(validate_model("claude-sonnet-5[1m]")).is_ok());
    for bad in ["-x", "a b", "a\n", &"a".repeat(129)] {
        assert!(validate_model(bad).is_err(), "{bad}");
    }
    assert!(validate_mode("plan").is_ok() && validate_mode("bypassPermissions").is_err());
    assert!(validate_effort("max").is_ok() && validate_effort("huge").is_err());
    assert!(validate_resume_session_id("0123abcd-0123-0123-0123-0123456789ab").is_ok());
    assert!(validate_resume_session_id("--add-dir=/").is_err());
    for bad in ["", "  ", "a\u{7}", "--add-dir", "--mcp-config=x"] {
        assert!(validate_control_id(bad).is_err() && validate_mcp_name(bad).is_err(), "{bad}");
    }
    assert!(validate_callback_url("http://localhost/cb?code=1").is_ok() && validate_callback_url("a\nb").is_err());
    assert!(!is_denylisted_flag("--add-directory"));
}

#[test]
fn login_counts_only_a_document_that_says_so() {
    let classify = |stdout: &str, exit_code| classify_login(&CommandResult { stdout: stdout.into(), exit_code, ran: true });
    assert_eq!(classify(&read("fixtures/claude-2.1.325-auth-status-logged-in.json"), 0), LoginState::LoggedIn);
    assert_eq!(classify(&read("fixtures/claude-2.1.325-auth-status-logged-out.json"), 1), LoginState::LoggedOut);
    assert_eq!(classify(r#"{"loggedIn":true}"#, 1), LoginState::Unknown);
    assert_eq!(classify("Logged in", 0), LoginState::Unknown);
}

/// An extra account counts as signed in only with its own claude.ai sign-in: a key or a helper,
/// which the shared settings can carry, also answers `loggedIn: true`.
#[test]
fn only_a_claude_ai_sign_in_is_the_accounts_own() {
    let own = |stdout: &str, exit_code| own_sign_in(&CommandResult { stdout: stdout.into(), exit_code, ran: true });
    assert!(own(&read("fixtures/claude-2.1.325-auth-status-logged-in.json"), 0));
    assert!(own(r#"{"loggedIn":true,"authMethod":"claude.ai"}"#, 0));
    assert!(!own(&read("fixtures/claude-2.1.325-auth-status-logged-out.json"), 1));
    for borrowed in [
        r#"{"loggedIn":true}"#,
        r#"{"loggedIn":true,"authMethod":""}"#,
        r#"{"loggedIn":true,"authMethod":"api_key"}"#,
        r#"{"loggedIn":true,"authMethod":"api_key_helper"}"#,
        r#"{"loggedIn":true,"authMethod":"oauth_token"}"#,
        r#"{"loggedIn":true,"authMethod":1}"#,
        r#"{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"bedrock"}"#,
        r#"{"loggedIn":true,"authMethod":"claude.ai","apiKeySource":"ANTHROPIC_API_KEY"}"#,
        r#"{"loggedIn":true,"authMethod":"claude.ai","storedClaudeAiLogin":false}"#,
        r#"{"loggedIn":false,"authMethod":"claude.ai"}"#,
        "not json",
    ] {
        assert!(!own(borrowed, 0), "{borrowed}");
    }
}

#[test]
fn control_answers_decode_or_refuse() {
    let usage =
        context_usage(r#"{"model":"m","totalTokens":50,"maxTokens":200,"categories":[{"name":"a","tokens":1},{"name":""}]}"#, &Plain)
            .unwrap();
    assert_eq!((usage.window_tokens, usage.percentage, usage.categories.len()), (200, 25.0, 1));
    assert!(context_usage("{}", &Plain).is_none() && context_usage(r#"{"totalTokens":-1,"maxTokens":2}"#, &Plain).is_none());
    let receipt = interrupt_receipt(r#"{"cancelled":["a"],"still_queued":["b"]}"#);
    assert_eq!((receipt.cancelled, receipt.still_queued), (vec!["a".to_owned()], vec!["b".to_owned()]));
    assert!(message_cancelled(r#"{"cancelled":true}"#) && !task_backgrounded("nonsense"));
    let servers = mcp_status(r#"{"mcpServers":[{"name":"a","status":"connected"},{"status":"x"}]}"#, &Plain).unwrap();
    assert_eq!(servers.len(), 1);
    assert_eq!(mcp_auth(r#"{"authUrl":"https://a","callbackExpected":true}"#).auth_url.reveal(), "https://a");
    assert_eq!(title_answer(r#"{"title":null}"#, &Plain).unwrap(), None);
    assert!(title_answer("{}", &Plain).unwrap().is_none() && title_answer(r#"{"title":1}"#, &Plain).is_err());
    assert_eq!(applied_effort(r#"{"applied":{"effort":"low"}}"#, &Plain).as_deref(), Some("low"));
    assert_eq!(applied_effort("{}", &Plain), None);
}

#[test]
fn the_recorded_listing_reads_as_models() {
    let line = r#"{"type":"control_response","response":{"request_id":"l-initialize","subtype":"success","response":{"models":[
        {"value":"default","displayName":"Default","supportedEffortLevels":["low","high"]},{"value":"h","supportsEffort":false},{"value":""},{"value":"o"}]}}}"#
        .replace('\n', " ");
    let models = model_listing(line.as_bytes(), "l-initialize", &Plain).unwrap().unwrap();
    let got: Vec<_> = models.iter().map(|m| (m.id.as_str(), m.label.as_str(), m.is_default, m.efforts.len(), m.efforts_known)).collect();
    assert_eq!(got, [("default", "Default", true, 2, true), ("h", "h", false, 0, true), ("o", "o", false, 0, false)]);
    assert!(model_listing(line.as_bytes(), "other", &Plain).is_none());
    let refused = line.replace("\"success\"", "\"error\"");
    assert!(model_listing(refused.as_bytes(), "l-initialize", &Plain).unwrap().is_err());
}

#[test]
fn a_title_is_asked_once_and_again_after_no_answer() {
    let mut titles = Titler::new(false);
    assert!(titles.prompt_sent("short").is_none());
    let request = titles.observe(&Observation { turn_end: Some(Default::default()), ..Observation::default() });
    assert!(request.is_none(), "five characters and two newlines are below the minimum");
    let request = titles.prompt_sent("please fix the build").unwrap();
    assert_eq!(request.description, "please fix the build");
    assert!(titles.prompt_sent("and the tests as well").is_none());
    assert_eq!(titles.answered(request.epoch, None), None);
    let again = titles.prompt_sent(&"é".repeat(2000)).unwrap();
    assert_eq!(titles.answered(again.epoch + 1, Some("stale")), None);
    assert_eq!(titles.answered(again.epoch, Some("  Fix\nbuild ")).as_deref(), Some("Fix build"));
    assert!(Titler::new(true).prompt_sent("please fix the build").is_none());
}

/// A session on a key says so in `system/init`; `none` is the CLI's word for its own sign-in.
#[test]
fn an_init_that_names_a_key_says_so() {
    let cases = [(None, false), (Some(json!("none")), false), (Some(json!("")), false)];
    let keyed = ["ANTHROPIC_API_KEY", "apiKeyHelper"].map(|source| (Some(json!(source)), true));
    for (source, on_key) in cases.into_iter().chain(keyed).chain([(Some(json!(1)), true)]) {
        let mut frame = json!({"type":"system","subtype":"init","session_id":"s","model":"m"});
        if let Some(source) = source {
            frame["apiKeySource"] = source;
        }
        let init = super::normalizer().normalize(frame.to_string().as_bytes()).unwrap().init.unwrap();
        assert_eq!(init.on_key, on_key, "{frame}");
    }
}
