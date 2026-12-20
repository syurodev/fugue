//! A `Debug` that prints only the fields it is told to, for a type that carries a secret or a user's
//! configuration. A `{:?}` in a log line or a test failure then shows an id or a count and never a value.

macro_rules! redacted_debug {
    ($ty:ty, $name:literal, $($field:ident),*) => {
        impl std::fmt::Debug for $ty {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct($name)$(.field(stringify!($field), &self.$field))*.finish_non_exhaustive()
            }
        }
    };
}

pub(crate) use redacted_debug;
