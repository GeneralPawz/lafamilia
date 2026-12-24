//! Telling the server where to wake this phone while the app is closed
//! (ADR 0010).
//!
//! The platform registers with a UnifiedPush distributor, which gives it an
//! endpoint and two keys; the core hands them to the server for this sign-in
//! and remembers what the server has, so that the platform may say it on
//! every start and nothing is sent twice. Signing out forgets it, as the
//! server forgets the target with the sign-in.

use lafamilia_api::{PushKey, PushTarget, push_paths};

use crate::{Core, CoreError, refusal};

pub(crate) const KEY_PUSH: &str = "push";

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// The server's key (VAPID, base64url) that the distributor ties the
    /// endpoint to. Ask for it before registering.
    pub async fn push_key(&self) -> Result<String, CoreError> {
        let key: PushKey = self.call("GET", push_paths::KEY, None::<&()>).await?;
        Ok(key.public_key)
    }

    /// Gives the server the endpoint and keys of the distributor, as the
    /// connector hands them out. Nothing is sent when the server has them
    /// already.
    pub async fn set_push(
        &self,
        endpoint: String,
        public_key: String,
        auth: String,
    ) -> Result<(), CoreError> {
        let target = PushTarget {
            endpoint,
            public_key,
            auth,
        };
        if self.local.get::<PushTarget>(KEY_PUSH)?.as_ref() == Some(&target) {
            return Ok(());
        }
        let url = format!("{}{}", self.server()?.url, push_paths::PUSH);
        let json = serde_json::to_vec(&target).map_err(|e| CoreError::Invalid {
            reason: e.to_string(),
        })?;
        let response = self.authorized("PUT", &url, Some(&json)).await?;
        if !(200..300).contains(&response.status) {
            return Err(refusal(&response));
        }
        self.local.set(KEY_PUSH, &target)
    }

    /// Tells the server to stop waking this phone. Nothing is sent when it
    /// was not told to begin with.
    pub async fn clear_push(&self) -> Result<(), CoreError> {
        if self.local.get::<PushTarget>(KEY_PUSH)?.is_none() {
            return Ok(());
        }
        self.call_empty("DELETE", push_paths::PUSH).await?;
        self.local.remove(KEY_PUSH)
    }
}
