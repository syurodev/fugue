//! The test modules of the grid model besides its own `tests` (the shared `check`, `custom` and `split` live there): one
//! aggregator, so `grid_model.rs` stays short. Each file reaches the model's items through `super::super`.

#[path = "grid_model_open_tests.rs"]
mod open_tests;

#[path = "grid_sessions_tests.rs"]
mod session_tests;

#[path = "grid_restore_tests.rs"]
mod restore_tests;

#[path = "grid_drop_tests.rs"]
mod drop_tests;

#[path = "grid_drop_limit_tests.rs"]
mod drop_limit_tests;
