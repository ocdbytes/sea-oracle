//! A model repo of the catalogue.

use std::str::FromStr;

use crate::catalogue::named::named;
use crate::catalogue::{Build, UnknownValueError};
use crate::popularity::Popularity;

/// The credibility tier of a model repo.
///
/// `models.md` section 11.6 gives the rule. The order is from most to least
/// credible.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Credibility {
    /// At least 1,000 likes and 100,000 downloads.
    High,
    /// At least 100 likes and 10,000 downloads.
    Medium,
    /// Every other repo.
    Low,
}

impl Credibility {
    /// Every tier, from most to least credible.
    const ALL: [Self; 3] = [Self::High, Self::Medium, Self::Low];

    /// Returns the tier of a repo with `likes` likes and `downloads`
    /// all-time downloads.
    #[must_use]
    pub fn of(likes: u64, downloads: u64) -> Self {
        if likes >= 1_000 && downloads >= 100_000 {
            Self::High
        } else if likes >= 100 && downloads >= 10_000 {
            Self::Medium
        } else {
            Self::Low
        }
    }

    /// Returns the name of the tier, as written in the `credibility` column.
    pub fn name(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

impl FromStr for Credibility {
    type Err = UnknownValueError;

    /// Parses a tier name as written in the `credibility` column.
    ///
    /// # Errors
    ///
    /// Returns an error when the name is not `high`, `medium` or `low`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        named(Self::ALL, Self::name, text)
    }
}

/// The kind of a model repo, from the `category` column of `data/models.csv`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    /// Edited or tuned for security work.
    SecurityTuned,
    /// Refusals removed, without security training.
    Uncensored,
    /// The unmodified model of a lab, or a plain quantization of it.
    Stock,
}

impl Category {
    /// Every category.
    const ALL: [Self; 3] = [Self::SecurityTuned, Self::Uncensored, Self::Stock];

    /// Returns the name of the category, as written in the `category` column.
    pub fn name(self) -> &'static str {
        match self {
            Self::SecurityTuned => "security-tuned",
            Self::Uncensored => "uncensored",
            Self::Stock => "stock",
        }
    }
}

impl FromStr for Category {
    type Err = UnknownValueError;

    /// Parses a category name as written in the `category` column.
    ///
    /// # Errors
    ///
    /// Returns an error when the name is not a known category.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        named(Self::ALL, Self::name, text)
    }
}

/// One model repo of the catalogue with its builds.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub(super) id: String,
    pub(super) family: String,
    pub(super) moe: bool,
    pub(super) essential: bool,
    pub(super) credibility: Credibility,
    pub(super) likes: u64,
    pub(super) data_date: String,
    pub(super) category: Category,
    pub(super) gated: bool,
    pub(super) verified: bool,
    pub(super) license: String,
    pub(super) revision: String,
    pub(super) default_build: usize,
    pub(super) builds: Vec<Build>,
}

impl Model {
    /// Returns the repo id, such as `Qwen/Qwen4-35B-A3B`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the base-model family, such as `qwen4-35b-a3b`.
    pub fn family(&self) -> &str {
        &self.family
    }

    /// Returns true when the model is a mixture of experts.
    pub fn is_moe(&self) -> bool {
        self.moe
    }

    /// Returns the publisher: the part of the repo id before the slash.
    pub fn publisher(&self) -> &str {
        self.id.split('/').next().unwrap_or_default()
    }

    /// Returns true when the model is flagged essential in `data/models.csv`.
    pub fn is_essential(&self) -> bool {
        self.essential
    }

    /// Returns the credibility tier of the repo.
    pub fn credibility(&self) -> Credibility {
        self.credibility
    }

    /// Returns the number of likes of the repo.
    pub fn likes(&self) -> u64 {
        self.likes
    }

    /// Returns the likes and resulting credibility when Hugging Face
    /// reported numbers for this repo.
    pub fn live_popularity(&self, live: &Popularity) -> Option<(u64, Credibility)> {
        let (likes, downloads) = live.numbers(&self.id)?;
        Some((likes, Credibility::of(likes, downloads)))
    }

    /// Returns the day on which the numbers of `data/models.csv` were
    /// fetched, such as `2026-12-11`. The text is empty when the file does
    /// not record the day.
    pub fn data_date(&self) -> &str {
        &self.data_date
    }

    /// Returns the kind of the repo.
    pub fn category(&self) -> Category {
        self.category
    }

    /// Returns true when the repo asks for a login before it serves files.
    pub fn is_gated(&self) -> bool {
        self.gated
    }

    /// Returns the licence tag of the repo, as in the `license` column, or
    /// an empty text when the catalogue has none.
    pub fn license(&self) -> &str {
        &self.license
    }

    /// Returns true when the files of the repo may be fetched and shared by
    /// BitTorrent: the licence is `apache-2.0` or `mit`, and the repo is not
    /// gated.
    ///
    /// Both licences allow redistribution. A torrent of a gated repo would
    /// go around the access request of its publisher.
    pub fn allows_torrent(&self) -> bool {
        !self.gated && matches!(self.license.as_str(), "apache-2.0" | "mit")
    }

    /// Returns true when the publisher is a well-known lab, as recorded in
    /// the `verified` column.
    ///
    /// This says who published the files. It does not say they are safe.
    pub fn is_verified(&self) -> bool {
        self.verified
    }

    /// Returns the commit of the repo that the file list was read from.
    pub fn revision(&self) -> &str {
        &self.revision
    }

    /// Returns the build named in the `one_build_file` column: the
    /// 4-bit-class build, or the whole repo.
    pub fn default_build(&self) -> &Build {
        &self.builds[self.default_build]
    }

    /// Returns the build with this file name, when the model has one.
    #[must_use]
    pub fn build(&self, file: &str) -> Option<&Build> {
        self.builds.iter().find(|build| build.file() == file)
    }

    /// Returns the builds of the model. The slice is never empty.
    pub fn builds(&self) -> &[Build] {
        &self.builds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::{MODELS_CSV, MODELS_FILE};
    use crate::csv;

    #[test]
    fn the_credibility_column_follows_the_rule() {
        assert_eq!(Credibility::of(1_000, 100_000), Credibility::High);
        assert_eq!(Credibility::of(999, 9_000_000), Credibility::Medium);
        assert_eq!(Credibility::of(100, 10_000), Credibility::Medium);
        assert_eq!(Credibility::of(5_000, 9_999), Credibility::Low);
        // The program computes the tier from live numbers with the same rule.
        for row in &csv::read(MODELS_FILE, MODELS_CSV).unwrap() {
            let tier = Credibility::of(
                row.parse("likes").unwrap(),
                row.parse("downloads_all_time").unwrap(),
            );
            let model = row.text("model").unwrap();
            assert_eq!(tier, row.parse("credibility").unwrap(), "tier of {model}");
            assert_eq!(row.text("data_date").unwrap().len(), 10, "date of {model}");
        }
    }
}
