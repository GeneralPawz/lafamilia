//! The key types. The secret ones never print and wipe on drop.

use std::fmt;

use hpke::kem::X25519HkdfSha256;
use hpke::{Deserializable, Serializable};
use zeroize::Zeroizing;

use crate::CryptoError;
use crate::context::{b64, random, unb64};

pub(crate) type Kem = X25519HkdfSha256;

/// An X25519 public key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicKey([u8; 32]);

impl PublicKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Base64url without padding.
    pub fn to_text(&self) -> String {
        b64(&self.0)
    }

    pub fn from_text(text: &str) -> Result<Self, CryptoError> {
        let bytes: [u8; 32] = unb64(text)?.try_into().map_err(|_| CryptoError::Format)?;
        Ok(Self(bytes))
    }

    pub(crate) fn to_hpke(self) -> Result<<Kem as hpke::Kem>::PublicKey, CryptoError> {
        <Kem as hpke::Kem>::PublicKey::from_bytes(&self.0).map_err(|_| CryptoError::Format)
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({})", self.to_text())
    }
}

/// A person's X25519 key pair.
#[derive(Clone)]
pub struct Identity {
    secret: Zeroizing<[u8; 32]>,
    public: PublicKey,
}

impl Identity {
    pub fn generate() -> Result<Self, CryptoError> {
        Self::from_secret(random::<32>()?)
    }

    /// Builds the pair from a secret scalar. The scalar is clamped as RFC
    /// 7748 demands, and [`Identity::secret`] gives the clamped bytes, so
    /// that what is stored and sealed is the one canonical form.
    pub fn from_secret(secret: [u8; 32]) -> Result<Self, CryptoError> {
        let mut secret = Zeroizing::new(secret);
        secret[0] &= 248;
        secret[31] &= 127;
        secret[31] |= 64;
        let sk = <Kem as hpke::Kem>::PrivateKey::from_bytes(secret.as_slice())
            .map_err(|_| CryptoError::Format)?;
        let public = PublicKey(<Kem as hpke::Kem>::sk_to_pk(&sk).to_bytes().into());
        Ok(Self { secret, public })
    }

    pub fn secret(&self) -> &[u8; 32] {
        &self.secret
    }

    pub fn public(&self) -> &PublicKey {
        &self.public
    }

    pub(crate) fn to_hpke(
        &self,
    ) -> Result<
        (
            <Kem as hpke::Kem>::PrivateKey,
            <Kem as hpke::Kem>::PublicKey,
        ),
        CryptoError,
    > {
        let sk = <Kem as hpke::Kem>::PrivateKey::from_bytes(self.secret.as_slice())
            .map_err(|_| CryptoError::Format)?;
        let pk = self.public.to_hpke()?;
        Ok((sk, pk))
    }
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Identity({}, secret hidden)", self.public.to_text())
    }
}

/// The 32-byte key of one vault at one epoch.
#[derive(Clone)]
pub struct VaultKey(Zeroizing<[u8; 32]>);

impl VaultKey {
    pub fn generate() -> Result<Self, CryptoError> {
        Ok(Self(Zeroizing::new(random::<32>()?)))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for VaultKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VaultKey(hidden)")
    }
}

impl PartialEq for VaultKey {
    fn eq(&self, other: &Self) -> bool {
        use subtle::ConstantTimeEq;
        self.0.ct_eq(&*other.0).into()
    }
}

impl Eq for VaultKey {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_do_not_print() {
        let id = Identity::from_secret([0x11; 32]).unwrap();
        let shown = format!("{id:?} {:?}", VaultKey::from_bytes([0x44; 32]));
        assert!(!shown.contains("[17"));
        assert!(!shown.contains("[68"));
        assert!(shown.contains("hidden"));
    }

    #[test]
    fn a_secret_is_clamped_and_clamping_changes_nothing_twice() {
        let id = Identity::from_secret([0xff; 32]).unwrap();
        assert_eq!(id.secret()[0], 0xf8);
        assert_eq!(id.secret()[31], 0x7f);
        let again = Identity::from_secret(*id.secret()).unwrap();
        assert_eq!(again.secret(), id.secret());
        assert_eq!(again.public(), id.public());
    }

    #[test]
    fn a_public_key_survives_its_text() {
        let id = Identity::generate().unwrap();
        let text = id.public().to_text();
        assert_eq!(PublicKey::from_text(&text).unwrap(), *id.public());
        assert!(PublicKey::from_text("abc").is_err());
        assert!(PublicKey::from_text(&format!("{text}=")).is_err());
    }
}
