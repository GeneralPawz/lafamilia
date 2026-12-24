//! What a command can end in, and the exit code each ends the process with.

use lafamilia_core::CoreError;

/// Exit code of a command that worked.
pub const OK: u8 = 0;

#[derive(Debug)]
pub enum Fail {
    /// Exit 1: it could not be done.
    Failed(String),
    /// Exit 2: the command line is wrong, or a name matches nothing or
    /// several things.
    Usage(String),
    /// Exit 3: nobody is signed in on this profile.
    SignedOut(String),
}

impl Fail {
    pub fn code(&self) -> u8 {
        match self {
            Self::Failed(_) => 1,
            Self::Usage(_) => 2,
            Self::SignedOut(_) => 3,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Failed(m) | Self::Usage(m) | Self::SignedOut(m) => m,
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self::Usage(message.into())
    }

    pub fn signed_out() -> Self {
        Self::SignedOut("not signed in: run `lafamilia login <server>`".to_owned())
    }
}

impl From<CoreError> for Fail {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::SignInRequired | CoreError::NoServer => Self::signed_out(),
            CoreError::BadAddress | CoreError::Insecure | CoreError::Invalid { .. } => {
                Self::Usage(error.to_string())
            }
            other => Self::Failed(other.to_string()),
        }
    }
}
