//! One line of the vendor turned into what the server reads. Only the envelope is read here: the
//! arguments of a tool call are passed on as the text the vendor wrote, never decoded and encoded again.

use std::collections::BTreeMap;
use std::sync::Arc;

use rmcp::model::{ClientJsonRpcMessage, ClientRequest, ErrorData, JsonRpcMessage, RequestId};
use serde_json::value::{to_raw_value, RawValue};

/// The arguments of a `tools/call` request as the vendor wrote them, carried in the request extensions.
#[derive(Clone)]
pub struct RawArguments(pub Arc<str>);

pub enum Parsed {
    /// Not JSON, a response (the bridge asks nothing of the vendor) or a notification nobody can read.
    Ignore,
    /// Answered here with `error`; `id` is the vendor's, when it could be read.
    Reject {
        id: Option<RequestId>,
        error: ErrorData,
    },
    /// A request, renumbered with the bridge's own id; `vendor` is the id to answer with.
    Request {
        vendor: RequestId,
        message: ClientJsonRpcMessage,
    },
    Notification(ClientJsonRpcMessage),
}

type Object<'a> = BTreeMap<String, &'a RawValue>;

fn invalid_request() -> ErrorData {
    ErrorData::invalid_request("Invalid request", None)
}

fn reject(id: Option<RequestId>, error: ErrorData) -> Parsed {
    Parsed::Reject { id, error }
}

/// Takes the arguments out of a call's parameters, leaving an empty object for the typed parse. Anything
/// but an object stays, for `rmcp` to refuse.
fn take_arguments(params: &RawValue) -> Option<(Box<RawValue>, Arc<str>)> {
    let mut fields: Object<'_> = serde_json::from_str(params.get()).ok()?;
    let arguments = *fields.get("arguments")?;
    if !arguments.get().starts_with('{') {
        return None;
    }
    fields.insert("arguments".to_owned(), serde_json::from_str("{}").ok()?);
    Some((to_raw_value(&fields).ok()?, Arc::from(arguments.get())))
}

pub fn parse(line: &str, own_id: i64) -> Parsed {
    let line = line.trim();
    // Depth is not limited here: a value that is only skipped over is not recursed into.
    if serde_json::from_str::<&RawValue>(line).is_err() {
        return Parsed::Ignore;
    }
    let Ok(mut fields) = serde_json::from_str::<Object<'_>>(line) else {
        return reject(None, invalid_request());
    };
    let Some(method) = fields.get("method").and_then(|raw| serde_json::from_str::<String>(raw.get()).ok()) else {
        let response = fields.contains_key("result") || fields.contains_key("error");
        return if response { Parsed::Ignore } else { reject(None, invalid_request()) };
    };
    let vendor = match fields.get("id").map(|raw| serde_json::from_str::<RequestId>(raw.get())) {
        None => None,
        Some(Ok(id)) => Some(id),
        Some(Err(_)) => return reject(None, invalid_request()),
    };
    let call = method == "tools/call";
    let taken = fields.get("params").filter(|_| call).and_then(|params| take_arguments(params));
    let number = to_raw_value(&own_id).ok();
    if let Some((params, _)) = &taken {
        fields.insert("params".to_owned(), params);
    }
    if let (Some(_), Some(number)) = (&vendor, &number) {
        fields.insert("id".to_owned(), number);
    }
    let typed = serde_json::to_string(&fields).and_then(|text| serde_json::from_str::<ClientJsonRpcMessage>(&text));
    match (vendor, typed) {
        (Some(vendor), Ok(mut message)) => {
            if let (Some((_, arguments)), JsonRpcMessage::Request(request)) = (taken, &mut message) {
                if let ClientRequest::CallToolRequest(call) = &mut request.request {
                    call.extensions.insert(RawArguments(arguments));
                }
            }
            Parsed::Request { vendor, message }
        }
        (Some(vendor), Err(_)) if call => reject(Some(vendor), ErrorData::invalid_params("invalid parameters for tools/call", None)),
        (Some(vendor), Err(_)) => reject(Some(vendor), invalid_request()),
        (None, Ok(message)) => Parsed::Notification(message),
        (None, Err(_)) => Parsed::Ignore,
    }
}
