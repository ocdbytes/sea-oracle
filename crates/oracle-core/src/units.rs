//! Sizes of memory and disk space.

use std::cmp::Ordering;
use std::error::Error;
use std::fmt;
use std::ops::Add;
use std::str::FromStr;

const BYTES_PER_GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// An amount of memory or disk space in GiB (2^30 bytes).
///
/// The value is finite and never negative.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct Gib(f64);

impl Gib {
    /// No memory.
    pub const ZERO: Self = Self(0.0);

    /// Creates a size from a number of GiB.
    ///
    /// A negative, infinite or NaN value becomes zero.
    #[must_use]
    pub const fn new(gib: f64) -> Self {
        if gib.is_finite() && gib > 0.0 {
            Self(gib)
        } else {
            Self::ZERO
        }
    }

    /// Creates a size from a number of bytes.
    #[must_use]
    pub fn from_bytes(bytes: f64) -> Self {
        Self::new(bytes / BYTES_PER_GIB)
    }

    /// Creates a size from a number of KiB (2^10 bytes).
    #[must_use]
    pub fn from_kib(kib: f64) -> Self {
        Self::new(kib / (1024.0 * 1024.0))
    }

    /// Creates a size from a number of MiB (2^20 bytes).
    #[must_use]
    pub fn from_mib(mib: f64) -> Self {
        Self::new(mib / 1024.0)
    }

    /// Returns the size as a number of GiB.
    pub const fn get(self) -> f64 {
        self.0
    }

    /// Returns `self - other`, or zero when `other` is larger.
    #[must_use]
    pub fn saturating_sub(self, other: Self) -> Self {
        Self::new(self.0 - other.0)
    }

    /// Compares two sizes with a total order.
    #[must_use]
    pub fn total_cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl Add for Gib {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self::new(self.0 + other.0)
    }
}

impl fmt::Display for Gib {
    /// Formats the number of GiB and honours width and precision.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl FromStr for Gib {
    type Err = ParseGibError;

    /// Parses a number of GiB such as `24` or `23.5`.
    ///
    /// # Errors
    ///
    /// Returns an error when the text is not a finite number or is negative.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim().parse::<f64>() {
            Ok(gib) if gib.is_finite() && gib >= 0.0 => Ok(Self::new(gib)),
            _ => Err(ParseGibError {
                text: text.to_owned(),
            }),
        }
    }
}

/// The error returned when text is not a valid [`Gib`] value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseGibError {
    text: String,
}

impl fmt::Display for ParseGibError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}` is not a size in GiB", self.text)
    }
}

impl Error for ParseGibError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_rejects_values_that_are_not_sizes() {
        assert_eq!(Gib::new(-1.0), Gib::ZERO);
        assert_eq!(Gib::new(f64::NAN), Gib::ZERO);
        assert_eq!(Gib::new(8.0).saturating_sub(Gib::new(24.0)), Gib::ZERO);
    }

    #[test]
    fn parses_and_converts() {
        assert_eq!("23.5".parse::<Gib>(), Ok(Gib::new(23.5)));
        assert!("-1".parse::<Gib>().is_err());
        assert!("abc".parse::<Gib>().is_err());
        assert_eq!(Gib::from_mib(2048.0), Gib::new(2.0));
        assert_eq!(format!("{:>6.1}", Gib::new(12.34)), "  12.3");
    }
}
