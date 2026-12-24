//! Black-box tests of the bridge binary against a stub host on a private Unix socket.
#![cfg(test)]

mod envelope;
mod failures;
mod harness;
mod protocol;
