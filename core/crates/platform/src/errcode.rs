//! Typed errors: an [`Error`] carries a stable [`Code`], codes are public or hidden, and
//! [`expose`] turns any error into what a client may see.

mod codes;

use std::error::Error as StdError;
use std::fmt;
use std::io;

pub use codes::Code;

/// The boxed cause of an [`Error`].
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// All a client learns of a hidden or uncoded failure.
const GENERIC_MESSAGE: &str = "internal error";

impl Code {
    /// Whether clients may see the code. `internal` is the one hidden code.
    pub fn is_public(self) -> bool {
        self != Self::Internal
    }

    /// The code with this wire value.
    pub fn parse(wire: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|code| code.as_str() == wire)
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An error with a stable [`Code`]. The message is for people and must never contain a secret or
/// protected payload.
#[derive(thiserror::Error)]
#[error("{code}: {message}{}", CauseSuffix(.source.as_deref()))]
pub struct Error {
    code: Code,
    message: String,
    source: Option<Cause>,
    /// The message is a fixed sentence written for the user ([`Error::user`]).
    for_user: bool,
}

struct CauseSuffix<'a>(Option<&'a (dyn StdError + Send + Sync + 'static)>);

impl fmt::Display for CauseSuffix<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(cause) => write!(f, ": {cause}"),
            None => Ok(()),
        }
    }
}

/// The same text as `Display`: a derived one would print the fields of the cause, which may show
/// more than its message does.
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl Error {
    /// An error with no underlying cause.
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), source: None, for_user: false }
    }

    /// An error that wraps `cause`. A cause that holds the `JoinError` of a panicked task is
    /// replaced by a fixed one: that error prints the panic value, which may hold a secret. A type
    /// that forwards `source` past the `JoinError` (`#[error(transparent)]`) is not detected.
    pub fn wrap(code: Code, message: impl Into<String>, cause: impl Into<Cause>) -> Self {
        let mut cause = cause.into();
        if holds_panic(cause.as_ref()) {
            cause = Cause::from("task panicked");
        }
        Self { source: Some(cause), ..Self::new(code, message) }
    }

    /// An error whose message is a fixed sentence written for the user. The host sends it to the
    /// client as it is, which is why it can only be a literal: it can never hold vendor,
    /// filesystem or request text.
    pub fn user(code: Code, message: &'static str) -> Self {
        Self { for_user: true, ..Self::new(code, message) }
    }

    /// The error's code.
    pub fn code(&self) -> Code {
        self.code
    }

    /// The message without the cause.
    pub fn message(&self) -> &str {
        &self.message
    }
}

/// The next link of an error chain. An `io::Error` built around another error hides it from
/// `source`, so it is opened here.
fn next<'a>(err: &'a (dyn StdError + 'static)) -> Option<&'a (dyn StdError + 'static)> {
    match err.downcast_ref::<io::Error>().and_then(io::Error::get_ref) {
        Some(inner) => Some(inner),
        None => err.source(),
    }
}

fn chain<'a>(err: &'a (dyn StdError + 'static)) -> impl Iterator<Item = &'a (dyn StdError + 'static)> {
    std::iter::successors(Some(err), |err| next(*err))
}

#[allow(clippy::disallowed_types)]
fn holds_panic(err: &(dyn StdError + 'static)) -> bool {
    chain(err).any(|link| link.downcast_ref::<tokio::task::JoinError>().is_some_and(tokio::task::JoinError::is_panic))
}

fn first_coded<'a>(err: &'a (dyn StdError + 'static)) -> Option<&'a Error> {
    chain(err).find_map(|link| link.downcast_ref::<Error>())
}

/// The code of the first [`Error`] in `err`'s chain. A cancelled task and an elapsed timeout map
/// to their codes; anything else is `internal`.
#[allow(clippy::disallowed_types)]
pub fn code_of(err: &(dyn StdError + 'static)) -> Code {
    if let Some(coded) = first_coded(err) {
        return coded.code;
    }
    if chain(err).any(|link| link.downcast_ref::<tokio::task::JoinError>().is_some_and(tokio::task::JoinError::is_cancelled)) {
        return Code::Canceled;
    }
    if chain(err).any(|link| link.is::<tokio::time::error::Elapsed>()) {
        return Code::DeadlineExceeded;
    }
    Code::Internal
}

/// The code and message a client may see for `err`. A public code keeps its message; everything
/// else, including uncoded errors, becomes `internal` with a generic message.
pub fn expose(err: &(dyn StdError + 'static)) -> (Code, String) {
    let code = code_of(err);
    if !code.is_public() {
        return (Code::Internal, GENERIC_MESSAGE.to_owned());
    }
    match first_coded(err) {
        Some(coded) => (code, coded.message.clone()),
        None => (code, code.as_str().to_owned()),
    }
}

/// The message of the first [`Error`] in `err`'s chain that was written for the user.
pub fn user_message_of<'a>(err: &'a (dyn StdError + 'static)) -> Option<&'a str> {
    chain(err).filter_map(|link| link.downcast_ref::<Error>()).find(|coded| coded.for_user).map(|coded| coded.message.as_str())
}
