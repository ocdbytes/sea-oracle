//! A reader for the CSV files of the catalogue.
//!
//! The files are written by tools that quote a field when it holds a comma or
//! a double quote. No field holds a line break, so one line is one record.
//!
//! The reader also reads the saved list, the record of a location and the
//! likes. Their texts are printed, so a field with a control character is
//! an error.

use std::collections::HashMap;
use std::error::Error;
use std::str::FromStr;

use crate::catalogue::CatalogueError;

/// One record of a CSV file, with access to its fields by column name.
pub(crate) struct Record {
    file: &'static str,
    line: usize,
    fields: HashMap<String, String>,
}

impl Record {
    /// Returns the text of `column`.
    ///
    /// # Errors
    ///
    /// Returns [`CatalogueError::MissingColumn`] when the file has no such
    /// column.
    pub(crate) fn text(&self, column: &str) -> Result<&str, CatalogueError> {
        self.fields
            .get(column)
            .map(String::as_str)
            .ok_or_else(|| CatalogueError::MissingColumn {
                file: self.file,
                column: column.to_owned(),
            })
    }

    /// Returns the text of `column`, or `None` when the file has no such
    /// column.
    pub(crate) fn optional(&self, column: &str) -> Option<&str> {
        self.fields.get(column).map(String::as_str)
    }

    /// Returns the value of `column` parsed as `T`.
    ///
    /// # Errors
    ///
    /// Returns [`CatalogueError::MissingColumn`] when the file has no such
    /// column, and [`CatalogueError::InvalidValue`] when the text does not
    /// parse.
    pub(crate) fn parse<T>(&self, column: &str) -> Result<T, CatalogueError>
    where
        T: FromStr,
        T::Err: Error + Send + Sync + 'static,
    {
        let text = self.text(column)?;
        text.parse().map_err(|source| self.invalid(column, source))
    }

    /// Builds the error for a value of `column` that cannot be used.
    pub(crate) fn invalid(
        &self,
        column: &str,
        source: impl Into<Box<dyn Error + Send + Sync>>,
    ) -> CatalogueError {
        CatalogueError::InvalidValue {
            file: self.file,
            line: self.line,
            column: column.to_owned(),
            source: source.into(),
        }
    }
}

/// Splits one CSV record into its fields.
///
/// Handles fields in double quotes and doubled quotes inside them.
fn split_record(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    fields.push(field);
    fields
}

/// Formats `fields` as one CSV record, without a line break.
///
/// A field is put in double quotes when it holds a comma, a double quote or
/// a line break. [`read`] refuses a record with a line break, so the
/// callers write no such field.
pub(crate) fn write_record(fields: &[&str]) -> String {
    fields
        .iter()
        .map(|field| {
            if field.contains([',', '"', '\n', '\r']) {
                format!("\"{}\"", field.replace('"', "\"\""))
            } else {
                (*field).to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Reads the records of the CSV `text`. `file` names the text in errors.
///
/// # Errors
///
/// Returns [`CatalogueError::MissingHeader`] when the text is empty,
/// [`CatalogueError::FieldCount`] when a record has a different number of
/// fields than the header, and [`CatalogueError::InvalidValue`] when a field
/// holds a control character.
pub(crate) fn read(file: &'static str, text: &str) -> Result<Vec<Record>, CatalogueError> {
    let mut lines = text.lines().enumerate().filter(|(_, l)| !l.is_empty());
    let (_, header) = lines.next().ok_or(CatalogueError::MissingHeader { file })?;
    let header = split_record(header);
    lines
        .map(|(index, line)| {
            let fields = split_record(line);
            if fields.len() != header.len() {
                return Err(CatalogueError::FieldCount {
                    file,
                    line: index + 1,
                    found: fields.len(),
                    expected: header.len(),
                });
            }
            let record = Record {
                file,
                line: index + 1,
                fields: header.iter().cloned().zip(fields).collect(),
            };
            let bad = record
                .fields
                .iter()
                .find(|(_, value)| value.chars().any(char::is_control));
            match bad {
                Some((column, _)) => Err(record.invalid(column, "it holds a control character")),
                None => Ok(record),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_record_handles_quotes() {
        assert_eq!(
            split_record("a,\"b,c\",\"d \"\"e\"\"\","),
            ["a", "b,c", "d \"e\"", ""]
        );
    }

    #[test]
    fn write_record_is_read_back_unchanged() {
        let fields = ["plain", "with,comma", "with \"quote\"", ""];
        assert_eq!(
            write_record(&fields),
            "plain,\"with,comma\",\"with \"\"quote\"\"\","
        );
        assert_eq!(split_record(&write_record(&fields)), fields);
    }

    #[test]
    fn read_reports_a_short_record() {
        let error = read("t.csv", "a,b\n1,2\n3\n").err().unwrap();
        assert!(matches!(
            error,
            CatalogueError::FieldCount {
                line: 3,
                found: 1,
                expected: 2,
                ..
            }
        ));
    }

    #[test]
    fn record_parses_a_column() {
        let records = read("t.csv", "name,likes\nx,42\n").unwrap();
        assert_eq!(records[0].text("name").unwrap(), "x");
        assert_eq!(records[0].parse::<u64>("likes").unwrap(), 42);
        assert!(records[0].parse::<u64>("name").is_err());
        assert!(records[0].text("missing").is_err());
    }
}
