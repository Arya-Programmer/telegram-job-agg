use std::fmt;

use crate::features::job_processor::app::ports::PortError;

/// A publisher returns this when the post may or may not be live. It must not
/// be tried again without a person looking first.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct UnconfirmedPost(pub String);

/// How it went on one platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetResult {
    pub target: String,
    /// A link or short note, or the reason it failed.
    pub result: Result<String, String>,
}

impl TargetResult {
    pub fn new(target: impl Into<String>, result: &Result<String, PortError>) -> Self {
        Self {
            target: target.into(),
            result: match result {
                Ok(note) => Ok(note.clone()),
                Err(e) => Err(e.to_string()),
            },
        }
    }
}

/// `to_string()` gives the message for the admins, one line per platform.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PostReport {
    pub results: Vec<TargetResult>,
}

impl fmt::Display for PostReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, target) in self.results.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            match &target.result {
                Ok(note) => write!(f, "✅ {}: {note}", target.target)?,
                Err(reason) => write!(f, "❌ {}: {reason}", target.target)?,
            }
        }
        Ok(())
    }
}
