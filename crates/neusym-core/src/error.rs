//! Error and diagnostic types shared across neusym crates.

use miette::Diagnostic;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, NeusymError>;

#[derive(Debug, Error, Diagnostic)]
pub enum NeusymError {
    #[error("sync operation failed")]
    #[diagnostic(code(neusym::sync_failed))]
    Sync {
        #[source]
        source: crux_types::error::CruxErr,
    },

    #[error("provider error: {message}")]
    #[diagnostic(code(neusym::provider))]
    Provider { message: String },

    #[error("mapping not found: {mapping_id}")]
    #[diagnostic(code(neusym::mapping_not_found))]
    MappingNotFound { mapping_id: String },

    #[error("conflict on field `{field}`: source=`{source_val}`, target=`{target_val}`")]
    #[diagnostic(
        code(neusym::conflict),
        help("resolve manually or set a sync direction preference")
    )]
    Conflict {
        field: String,
        source_val: String,
        target_val: String,
    },

    #[error("serialization error: {0}")]
    #[diagnostic(code(neusym::serde))]
    Serde(#[from] serde_json::Error),

    #[error("io error: {0}")]
    #[diagnostic(code(neusym::io))]
    Io(#[from] std::io::Error),

    #[error("http error: {message}")]
    #[diagnostic(code(neusym::http))]
    Http { message: String },

    #[error("missing credential: {field}")]
    #[diagnostic(
        code(neusym::missing_credential),
        help("set {field} via environment variable or pass per-call")
    )]
    MissingCredential { field: String },
}

/// Convert into crux's CruxErr for pipeline integration.
impl NeusymError {
    /// Wraps this error as a failed `neusym` pipeline step.
    pub fn into_crux_err(self) -> crux_types::error::CruxErr {
        crux_types::error::CruxErr::step_failed("neusym", self.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_credential_displays_field() {
        let err = NeusymError::MissingCredential {
            field: "LINEAR_API_KEY".to_string(),
        };
        let msg = err.to_string();
        assert!(msg.contains("LINEAR_API_KEY"));
    }

    #[test]
    fn sync_error_wraps_crux_err() {
        let err = NeusymError::Sync {
            source: crux_types::error::CruxErr::step_failed("preview", "boom"),
        };
        assert!(err.to_string().contains("sync operation failed"));
    }
}
