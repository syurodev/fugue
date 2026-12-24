//! The port against what `internal/crypto` does (`testdata/parity.json`, written and checked by its
//! `TestParityVectorsForTheRustPortAreCurrent`), and against its original vectors.

#[cfg(test)]
mod refusals;
#[cfg(test)]
mod strictness;
#[cfg(test)]
mod support;
#[cfg(test)]
mod vectors;
