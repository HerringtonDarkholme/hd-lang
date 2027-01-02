//! Errors: a message, or any error, with what it is wrapped in.

use std::any::Any;
use std::fmt;

pub type Result<T, E = Error> = std::result::Result<T, E>;

trait Inner: std::error::Error + Any + Send + Sync {}

impl<E: std::error::Error + Any + Send + Sync> Inner for E {}

/// Why an operation of the engine failed. It may carry the backtrace of the
/// code that it stopped.
pub struct Error(Box<Parts>);

struct Parts {
    error: Box<dyn Inner>,
    backtrace: Option<crate::WasmBacktrace>,
    context: Vec<String>,
}

#[derive(Debug)]
struct Message(String);

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Message {}

/// An image that another engine made: of another version, or with other options
/// (`Engine::compatibility`). A caller may try the next engine.
#[derive(Clone, Copy, Debug)]
pub struct OtherEngine;

impl fmt::Display for OtherEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the image is of another version or other options")
    }
}

impl std::error::Error for OtherEngine {}

/// An allocation of the engine's own that failed.
#[derive(Clone, Copy, Debug)]
pub struct OutOfMemory {
    bytes: usize,
}

impl OutOfMemory {
    #[must_use]
    pub fn new(bytes: usize) -> OutOfMemory {
        OutOfMemory { bytes }
    }
}

impl fmt::Display for OutOfMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "out of memory (failed to allocate {} bytes)", self.bytes)
    }
}

impl std::error::Error for OutOfMemory {}

impl Error {
    pub fn new(error: impl std::error::Error + Send + Sync + 'static) -> Error {
        Error(Box::new(Parts {
            error: Box::new(error),
            backtrace: None,
            context: Vec::new(),
        }))
    }

    pub fn msg(message: impl fmt::Display) -> Error {
        Error::new(Message(message.to_string()))
    }

    /// The error with `context` before its message.
    #[must_use]
    pub fn context(mut self, context: impl fmt::Display) -> Error {
        self.0.context.push(context.to_string());
        self
    }

    pub(crate) fn with_backtrace(mut self, backtrace: crate::WasmBacktrace) -> Error {
        self.0.backtrace.get_or_insert(backtrace);
        self
    }

    #[must_use]
    pub fn downcast_ref<E: std::error::Error + Send + Sync + 'static>(&self) -> Option<&E> {
        let error: &dyn Any = &*self.0.error;
        let backtrace = self.0.backtrace.as_ref().map(|b| b as &dyn Any);
        error.downcast_ref().or_else(|| backtrace?.downcast_ref())
    }

    #[must_use]
    pub fn is<E: std::error::Error + Send + Sync + 'static>(&self) -> bool {
        self.downcast_ref::<E>().is_some()
    }

    pub fn downcast<E: std::error::Error + Send + Sync + 'static>(self) -> Result<E, Error> {
        if !(&*self.0.error as &dyn Any).is::<E>() {
            return Err(self);
        }
        let error: Box<dyn Any> = self.0.error;
        match error.downcast::<E>() {
            Ok(error) => Ok(*error),
            Err(_) => Err(Error::msg("an error of another type")),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for context in self.0.context.iter().rev() {
            write!(f, "{context}: ")?;
        }
        self.0.error.fmt(f)
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl<E: std::error::Error + Send + Sync + 'static> From<E> for Error {
    fn from(error: E) -> Error {
        Error::new(error)
    }
}

/// The error as one that the standard library's traits know, which itself
/// cannot be: `?` makes it of every one of those.
struct Boxed(Error);

impl fmt::Display for Boxed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Debug for Boxed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for Boxed {}

impl From<Error> for Box<dyn std::error::Error + Send + Sync> {
    fn from(error: Error) -> Self {
        Box::new(Boxed(error))
    }
}

impl From<Error> for Box<dyn std::error::Error> {
    fn from(error: Error) -> Self {
        Box::new(Boxed(error))
    }
}
