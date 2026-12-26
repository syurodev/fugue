//! The native side of the Fugue GPUI client (FUG-398), ported from `desktop/src/main/`: finding and validating the
//! host executable, the login-shell PATH the host runs with, starting `fugue serve --app-idle-grace` and waiting
//! for it, mapping its refusal exit codes, and the background lease. It has no GPUI and spawns no shell; the only
//! processes it starts are the host and, once, the user's login shell to read PATH.
//!
//! Purpose: own the host process: where the binary is, whether it may be run, what environment it gets, how it
//! is started and watched, and the background marker, lock and lease.
//! Owner: the native layer (FUG-398).
//! Callers: `fugue-app`.

mod background;
mod background_lock;
mod error;
mod executable;
mod host;
mod host_env;
mod host_log;
mod lifecycle;
mod login_path;
mod private;
mod private_store;

pub use background::{background_marker_enabled, set_background_enabled, Background};
pub use background_lock::{is_background_enabled, try_acquire_lock, BackgroundLock, LockError};
pub use error::{Refusal, StartError};
pub use executable::{resolve_host_binary, validate_executable, HostLocation};
pub use host::{default_data_dir, rust_host_chosen, start_in_background, Outcome};
pub use host_env::host_environment;
pub use lifecycle::{ensure_host, Deps, Started, STARTUP_DEADLINE};
pub use login_path::resolve_host_path;
pub use private_store::PrivateStore;
