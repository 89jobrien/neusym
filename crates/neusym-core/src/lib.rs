//! Shared domain types, errors, and service ports for issue synchronization.

pub mod error;
pub mod ports;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod types;

pub use error::{NeusymError, Result};
pub use types::*;
