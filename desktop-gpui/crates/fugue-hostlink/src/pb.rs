//! Message types generated from `proto/fugue/**` by `build.rs`.

#![allow(dead_code, reason = "generated for whole proto files; the client calls only the read RPCs")]
#![allow(clippy::doc_lazy_continuation, reason = "the proto comments of composer.proto are copied into the generated docs as written")]

pub mod appstate {
    include!(concat!(env!("OUT_DIR"), "/fugue.appstate.v1.rs"));
}
pub mod host {
    include!(concat!(env!("OUT_DIR"), "/fugue.host.v1.rs"));
}
pub mod vendors {
    include!(concat!(env!("OUT_DIR"), "/fugue.vendors.v1.rs"));

    /// Generated files that import this one name it `super::super::vendors::v1`, as prost lays packages out.
    pub mod v1 {
        pub use super::{SessionPullState, Vendor};
    }
}
pub mod workspace {
    include!(concat!(env!("OUT_DIR"), "/fugue.workspace.v1.rs"));
}
pub mod transcript {
    include!(concat!(env!("OUT_DIR"), "/fugue.transcript.v1.rs"));
}
pub mod accounts {
    // Nested one level deeper than its siblings, so its `super::super::vendors::v1` import resolves to the shim above.
    mod v1 {
        include!(concat!(env!("OUT_DIR"), "/fugue.accounts.v1.rs"));
    }
    pub use v1::*;
}
pub mod pulls {
    // Nested one level deeper, like `accounts`, so its `super::super::vendors::v1` import resolves to the shim above.
    mod v1 {
        include!(concat!(env!("OUT_DIR"), "/fugue.pulls.v1.rs"));
    }
    pub use v1::*;
}
pub mod vault {
    include!(concat!(env!("OUT_DIR"), "/fugue.vault.v1.rs"));
}
pub mod secrets {
    include!(concat!(env!("OUT_DIR"), "/fugue.secrets.v1.rs"));
}
pub mod interaction {
    include!(concat!(env!("OUT_DIR"), "/fugue.interaction.v1.rs"));
}
pub mod tasks {
    // Nested one level deeper, like `accounts`, so its `super::super::workitems::v1` import resolves to the shim below.
    mod v1 {
        include!(concat!(env!("OUT_DIR"), "/fugue.tasks.v1.rs"));
    }
    pub use v1::*;
}
pub mod workitems {
    include!(concat!(env!("OUT_DIR"), "/fugue.workitems.v1.rs"));

    /// The tasks file names two enums of this one as `super::super::workitems::v1::...`, as prost lays packages out.
    pub mod v1 {
        pub use super::{WorkItemKind, WorkItemStatusCategory};
    }
}
pub mod memory {
    include!(concat!(env!("OUT_DIR"), "/fugue.memory.v1.rs"));
}
pub mod uiactions {
    include!(concat!(env!("OUT_DIR"), "/fugue.uiactions.v1.rs"));
}
pub mod lang {
    include!(concat!(env!("OUT_DIR"), "/fugue.lang.v1.rs"));
}
pub mod ssh {
    include!(concat!(env!("OUT_DIR"), "/fugue.ssh.v1.rs"));
}
pub mod apiclient {
    include!(concat!(env!("OUT_DIR"), "/fugue.apiclient.v1.rs"));
}
pub mod database {
    include!(concat!(env!("OUT_DIR"), "/fugue.database.v1.rs"));
}
pub mod argocd {
    include!(concat!(env!("OUT_DIR"), "/fugue.argocd.v1.rs"));
}

#[cfg(test)]
#[path = "pb_tests.rs"]
mod tests;
