//! The vault against the behaviour of `internal/vault` and `internal/sealing`: the lifecycle, the
//! races between lock and unlock, and the bytes Go writes (`testdata/`, checked by their
//! `*VectorsForTheRustPortAreCurrent` tests).

#[cfg(test)]
mod lifecycle;
#[cfg(test)]
mod parity;
#[cfg(test)]
mod races;
#[cfg(test)]
mod sealing;
#[cfg(test)]
mod sql;
#[cfg(test)]
mod support;
#[cfg(test)]
mod throttle;
