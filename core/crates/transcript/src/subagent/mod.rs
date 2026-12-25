//! The subagent view: runs, their current steps, the header summary, the transcript of one run and
//! the wording around them.

mod transcript;
mod view;
mod wording;

pub use transcript::SubagentPage;
pub use view::{extract_subagents, known_model, NowBar, SubagentAvatar, SubagentRun, SubagentsView};
pub use wording::{SubagentWording, SUBAGENT_WORDING};
