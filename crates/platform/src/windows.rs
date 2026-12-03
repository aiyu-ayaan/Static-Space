//! Windows support arrives in M6.

use crate::{Desktop, PlatformError};

pub fn desktop() -> Result<Box<dyn Desktop>, PlatformError> {
    Err(PlatformError::Unsupported("this operating system"))
}
