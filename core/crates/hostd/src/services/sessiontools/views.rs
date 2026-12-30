//! `fugue_view_image`: a region of an image the user attached to the calling session, at the
//! resolution of the original. It only reads what the model was already given a smaller picture
//! of, so it asks no one.

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{CallContext, RpcResult};
use serde_json::Value;

use super::memory::{answer, arguments_of};
use super::rpc::{denied, ended, SessionTools};
use super::tokens::SessionBinding;
use crate::services::images::{self, Viewed};

pub(crate) const VIEW_IMAGE: &str = "fugue_view_image";

const DESCRIPTION: &str = "Shows a region of an image attached to this session, at the resolution of the original. \
    Use it to read text and details that the smaller overview blurs. The id and the size of the original are in the \
    note beside the overview. x, y, width and height are pixels of the original. Regions up to about 1200x1200 are \
    the sharpest; a larger region than a model keeps is scaled down.";

const SCHEMA: &str = r#"{"type":"object","properties":{"id":{"type":"string","description":"The id of the image"},
"x":{"type":"integer","description":"Left edge"},"y":{"type":"integer","description":"Top edge"},
"width":{"type":"integer"},"height":{"type":"integer"}},"required":["id","x","y","width","height"],"additionalProperties":false}"#;

const TOO_MANY: &str = "too many image views in this turn; answer from what you have seen";
const NOT_VALID: &str = "the tool arguments are not valid: id is a string; x, y, width and height are integers";

pub(super) fn tool() -> pb::Tool {
    let (name, description) = (VIEW_IMAGE.to_owned(), DESCRIPTION.to_owned());
    pb::Tool { name, description, input_schema: SCHEMA.as_bytes().to_vec(), ..Default::default() }
}

fn area(fields: &serde_json::Map<String, Value>) -> Option<(&str, [i64; 4])> {
    let number = |name: &str| fields.get(name).and_then(Value::as_i64);
    let id = fields.get("id").and_then(Value::as_str)?;
    Some((id, [number("x")?, number("y")?, number("width")?, number("height")?]))
}

fn words(id: &str, viewed: &Viewed) -> String {
    let Viewed { name, picture, rect, width, height } = viewed;
    // The first line is what the row of the call names (`fugue-transcript`).
    let mut text = format!(
        "File: {name}\nImage {id}, {width}x{height} pixels. The region x={} y={} width={} height={}, shown at {}x{}.",
        rect.x, rect.y, rect.width, rect.height, picture.width, picture.height
    );
    if (picture.width, picture.height) != (rect.width, rect.height) {
        text.push_str(" It is scaled down to fit: ask for a smaller region for full resolution.");
    }
    text
}

impl SessionTools {
    pub(super) async fn view_image(&self, ctx: CallContext, binding: SessionBinding, sent: Vec<u8>) -> RpcResult<pb::CallToolResponse> {
        let limits = self.vendors.image_limits().ok_or_else(|| denied(Code::NotFound, "the tool is not available to this session"))?;
        let arguments = arguments_of(sent)?;
        let Some((id, area)) = area(&arguments.fields) else { return Ok(answer(NOT_VALID.to_owned(), true)) };
        let run = self.vendors.tokens().limits(&binding).ok_or_else(ended)?;
        let turn = self.vendors.current_turn(&binding.session_id);
        if !run.view(&turn) {
            return Ok(answer(TOO_MANY.to_owned(), true));
        }
        // Before any wait, so that a Stop or a lock from here on ends the answer.
        let given_up = self.vendors.view_given_up(&binding.session_id, turn);
        let _slot = run.slot().await?;
        // It may have waited for its turn.
        self.tool_caller(ctx)?;
        // A decode under way ends by itself and its picture is dropped.
        let viewed = tokio::select! {
            biased;
            why = given_up => return Ok(answer(why.to_owned(), true)),
            viewed = images::view(&self.transcripts, &binding.session_id, id, area, limits) => viewed,
        };
        // A call the session no longer waits for gets nothing.
        self.tool_caller(ctx)?;
        Ok(match viewed {
            Ok(viewed) => {
                let text = words(id, &viewed);
                let mime_type = viewed.picture.media.as_str().to_owned();
                let image = pb::ToolImage { data: viewed.picture.data, mime_type, ..Default::default() };
                pb::CallToolResponse { text, images: vec![image], ..Default::default() }
            }
            Err(why) => answer(why, true),
        })
    }
}
