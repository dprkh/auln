use ::core::{
    alloc::AllocError,
    fmt::{self, Display, Formatter},
};

use crate::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Allocation,
    RuntimeClosed,
    TaskCancelled,
    Io(io::Error),
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Allocation => f.write_str("allocation failed"),
            Self::RuntimeClosed => f.write_str("runtime closed"),
            Self::TaskCancelled => f.write_str("task cancelled"),
            Self::Io(error) => Display::fmt(error, f),
        }
    }
}

impl ::core::error::Error for Error {
    fn source(&self) -> Option<&(dyn ::core::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<AllocError> for Error {
    fn from(_: AllocError) -> Self {
        Self::Allocation
    }
}
