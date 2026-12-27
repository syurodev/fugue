//! The bounds on what one vendor stream can make the host hold.

/// The longest vendor id that becomes part of an item id or a routing key.
pub(crate) const MAX_ID_BYTES: usize = 256;
/// The longest event label shown in an unsupported-event notice.
pub(crate) const MAX_LABEL_BYTES: usize = 128;
/// Items a later frame may still name.
pub(crate) const MAX_TRACKED_ITEMS: usize = 4096;
/// Their content together.
pub(crate) const MAX_TRACKED_BYTES: usize = 64 << 20;
/// Content blocks mapped from one message.
pub(crate) const MAX_BLOCKS: usize = 1024;
/// Hook runs open at once.
pub(crate) const MAX_HOOKS: usize = 256;
/// Sends and steers awaiting their replay.
pub(crate) const MAX_PENDING_INPUTS: usize = 256;
/// Distinct unsupported events that get their own notice.
pub(crate) const MAX_UNSUPPORTED_KINDS: usize = 128;
/// Change notices remembered per turn.
pub(crate) const MAX_PUBLISHED: usize = 512;
/// Content blocks streaming at once.
pub(crate) const MAX_STREAMS: usize = 256;
/// The live text of one streaming block; the recorded item carries the rest.
pub(crate) const MAX_STREAM_BYTES: usize = 1 << 20;
/// The live text of all streaming blocks together.
pub(crate) const MAX_ALL_STREAM_BYTES: usize = 8 << 20;
/// Text block counters.
pub(crate) const MAX_MESSAGE_COUNTERS: usize = 2048;
/// Released item ids remembered so that a late frame is dropped.
pub(crate) const MAX_RELEASED: usize = 512;
/// Ended subagents kept for a resume.
pub(crate) const MAX_RESUMABLE: usize = 128;
/// The result summary a kept subagent holds.
pub(crate) const MAX_RESUMABLE_RESULT: usize = 64 << 10;
/// Unanswered permission requests.
pub(crate) const MAX_INBOUND: usize = 64;
/// Control answers awaiting their route.
pub(crate) const MAX_CONTROL_ANSWERS: usize = 64;
/// Hook output kept per hook.
pub(crate) const MAX_HOOK_OUTPUT: usize = 64 << 10;
/// Notices, finished hooks and quota figures held while no turn is open.
pub(crate) const MAX_HELD: usize = 256;
/// Their text together.
pub(crate) const MAX_HELD_BYTES: usize = 4 << 20;
/// A subagent's description.
pub(crate) const MAX_SUBAGENT_DESCRIPTION: usize = 4 << 10;
/// What a subagent was told to do, as its item keeps it. It is as much as a row shows: the item is
/// sealed and stored again at each progress of the run.
pub(crate) const MAX_SUBAGENT_PROMPT: usize = 4 << 10;
/// The description of the run that asks, as a card shows it.
pub(crate) const MAX_ASKER_DESCRIPTION: usize = 160;
/// Ended subagents kept for a resume, together.
pub(crate) const MAX_RESUMABLE_BYTES: usize = 8 << 20;
/// Nested calls owned by all subagent runs together.
pub(crate) const MAX_CHILDREN: usize = 4096;
/// One control answer payload; a larger one is routed but not kept.
pub(crate) const MAX_CONTROL_ANSWER: usize = 4 << 20;
/// Control answer payloads awaiting their route, together.
pub(crate) const MAX_CONTROL_ANSWER_BYTES: usize = 8 << 20;
/// Slash commands read from one list.
pub(crate) const MAX_COMMANDS: usize = 1024;

/// Whether a vendor id is safe to carry: bounded and without control characters.
pub(crate) fn safe_id(id: &str) -> bool {
    id.len() <= MAX_ID_BYTES && !id.chars().any(char::is_control)
}

/// The longest prefix of `text` within `max` bytes.
pub(crate) fn prefix(text: &str, max: usize) -> &str {
    text.get(..text.floor_char_boundary(max)).unwrap_or(text)
}
