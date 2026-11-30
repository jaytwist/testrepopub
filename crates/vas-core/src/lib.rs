//! Visual Asset Studio — the portable folder inventory.
//!
//! A classified folder carries its metadata in `<folder>/.vas/`:
//! - `profile.json`      the profiles (field definitions and vocabularies) the inventory uses
//! - `inventory.json`    one record per asset, keyed by the full BLAKE3 of its bytes
//! - `analysis_log.json` what was run, applied, rejected and reviewed
//!
//! This crate holds the format and its rules: validation against the profiles, the merge of
//! AI results, protection of values a person has reviewed, and atomic writes. It does no
//! hashing of its own (the caller passes a hash function, so the tool and Media Organizer
//! hash identically), no network access and no AI calls. It never writes outside `.vas/`
//! and never opens an image for writing.

pub mod apply;
pub mod inventory;
pub mod plan;
pub mod profile;
pub mod review;
pub mod reviewfile;
pub mod scan;
pub mod status;
pub mod store;

pub use serde::Serialize;
use std::fmt;

/// The folder inside a classified folder that holds the inventory.
pub const VAS_DIR: &str = ".vas";

/// Extensions Claude Code can view directly. Other images are registered (hashed, tracked)
/// but reported as not viewable and never sent for analysis.
pub const VISION_EXT: &[&str] = &["jpg", "jpeg", "png", "gif", "webp"];

/// One problem found while validating. Every check reports all problems at once, so a
/// result file can be fixed in one pass.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Issue {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

impl Issue {
    pub fn new(code: &str, message: impl Into<String>) -> Issue {
        Issue { code: code.into(), message: message.into(), asset_id: None, field: None }
    }
    pub fn asset(mut self, id: &str) -> Issue {
        self.asset_id = Some(id.into());
        self
    }
    pub fn field(mut self, key: &str) -> Issue {
        self.field = Some(key.into());
        self
    }
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)?;
        if let Some(a) = &self.asset_id {
            write!(f, " (asset {a})")?;
        }
        if let Some(k) = &self.field {
            write!(f, " (field {k})")?;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub enum Error {
    /// Reading or writing failed.
    Io(String),
    /// The input broke one or more rules; nothing was changed.
    Invalid(Vec<Issue>),
    /// Another process holds the inventory lock.
    Busy(String),
    /// The inventory on disk changed under us; nothing was written.
    Conflict(String),
    /// The command was used wrongly.
    Usage(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(m) | Error::Busy(m) | Error::Conflict(m) | Error::Usage(m) => f.write_str(m),
            Error::Invalid(issues) => {
                writeln!(f, "{} problem(s); nothing was changed:", issues.len())?;
                for i in issues {
                    writeln!(f, "  {i}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn io_err(what: &str, path: &std::path::Path, e: std::io::Error) -> Error {
    Error::Io(format!("{what} {}: {e}", path.display()))
}

/// Current time, UTC, to the second.
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Lower-case extension of a file name ("" when it has none).
pub fn ext_of(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, e)) if !stem.is_empty() => e.to_ascii_lowercase(),
        _ => String::new(),
    }
}

pub fn is_viewable(path: &str) -> bool {
    VISION_EXT.contains(&ext_of(path).as_str())
}
