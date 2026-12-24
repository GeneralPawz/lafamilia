//! What this phone does about health, as its person chose. Nothing secret:
//! it lives in the phone's database and goes with a voluntary sign-out.

use serde::{Deserialize, Serialize};

use super::KEY_PREFS;
use crate::{Core, CoreError};

/// Per phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HealthPrefs {
    /// A reminder for a medicine says nothing of it: its title is empty and
    /// the app shows a neutral text. On unless turned off.
    #[serde(default = "yes")]
    pub discreet: bool,
    /// The app asks for a fingerprint or the screen lock before it opens
    /// the health screens. The platform does that; this only remembers.
    #[serde(default)]
    pub ask_to_unlock: bool,
}

fn yes() -> bool {
    true
}

impl Default for HealthPrefs {
    fn default() -> Self {
        Self {
            discreet: true,
            ask_to_unlock: false,
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    pub fn health_prefs(&self) -> Result<HealthPrefs, CoreError> {
        Ok(self.local.get(KEY_PREFS)?.unwrap_or_default())
    }

    pub fn set_health_prefs(&self, prefs: HealthPrefs) -> Result<(), CoreError> {
        self.local.set(KEY_PREFS, &prefs)
    }
}
