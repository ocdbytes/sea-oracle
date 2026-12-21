//! Comparing downloaded builds with the files that Hugging Face holds now.
//!
//! `download` fetches a file at the commit that the catalogue records. A
//! publisher can change a repo after that. This module finds the files of a
//! downloaded build that are different now:
//!
//! - [`listings`] asks Hugging Face for the current files of each repo, with
//!   one request per repo and without a token.
//! - [`compare()`] compares the files of one build in the record with such a
//!   listing, by hash and not by commit. A commit that changes no file of
//!   the build is therefore no change.
//!
//! A change carries the [`Transfer`] that fetches the new file.
//! [`crate::download::replace`] runs it. `models.md` section 13.7 gives the
//! rules.
//!
//! [`Transfer`]: crate::download::Transfer

mod compare;
mod listing;

#[cfg(test)]
mod fixtures;

pub use compare::{Change, Kind, Status, compare, space_needed};
pub use listing::{Listing, Unreachable, listings};
