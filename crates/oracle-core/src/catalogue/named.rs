//! Reading a value of a column by its name.

use std::error::Error;
use std::fmt;

/// The error returned when text names no known value of a catalogue column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownValueError {
    text: String,
}

impl UnknownValueError {
    /// Creates the error for the text `text`.
    pub(crate) fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
        }
    }
}

impl fmt::Display for UnknownValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown value `{}`", self.text)
    }
}

impl Error for UnknownValueError {}

/// Returns the value of `all` whose name is `text`.
///
/// The names of a column are written once, in the `name` function of its
/// type, and its `FromStr` reads them through this function.
///
/// # Errors
///
/// Returns an error when no value has that name.
pub(crate) fn named<T: Copy, const N: usize>(
    all: [T; N],
    name: fn(T) -> &'static str,
    text: &str,
) -> Result<T, UnknownValueError> {
    all.into_iter()
        .find(|value| name(*value) == text)
        .ok_or_else(|| UnknownValueError::new(text))
}
