//! What a Web Push message is made of: its encryption (RFC 8291, with the
//! `aes128gcm` content coding of RFC 8188) and the proof that the server sent
//! it (VAPID, RFC 8292).
//!
//! Nothing here touches the network or the database. The phone gives a
//! P-256 key and a 16-byte secret with its endpoint; the push service in
//! between sees only the encrypted body.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hkdf::Hkdf;
use p256::ecdh::diffie_hellman;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use sha2::Sha256;

use crate::secrets::random;

/// The size of one encrypted record. A message here is a few bytes, so there
/// is one record; push services accept 4096 bytes at least.
const RECORD_SIZE: u32 = 4096;
/// An uncompressed P-256 point.
pub const PUBLIC_KEY_BYTES: usize = 65;
pub const AUTH_BYTES: usize = 16;

/// Who a message is for, as the phone's distributor described it.
#[derive(Clone)]
pub struct Receiver {
    public: PublicKey,
    auth: [u8; AUTH_BYTES],
}

impl Receiver {
    /// The receiver of base64url texts, or `None` when the key is not a
    /// point of the curve (RFC 8291 section 7 asks for exactly this check)
    /// or the secret has not 16 bytes.
    pub fn parse(public_key: &str, auth: &str) -> Option<Self> {
        let key = URL_SAFE_NO_PAD.decode(public_key).ok()?;
        if key.len() != PUBLIC_KEY_BYTES || key[0] != 4 {
            return None;
        }
        let auth = URL_SAFE_NO_PAD.decode(auth).ok()?.try_into().ok()?;
        Some(Self {
            public: PublicKey::from_sec1_bytes(&key).ok()?,
            auth,
        })
    }
}

/// A random P-256 secret. Not every 32 bytes are one; the few that are not
/// are drawn again.
fn new_secret() -> SecretKey {
    loop {
        if let Ok(secret) = SecretKey::from_slice(&random::<32>()) {
            return secret;
        }
    }
}

fn point(key: &PublicKey) -> Vec<u8> {
    key.to_sec1_point(false).as_bytes().to_vec()
}

/// The body of a push message that only the receiver reads.
pub fn encrypt(receiver: &Receiver, plaintext: &[u8]) -> Vec<u8> {
    encrypt_with(receiver, plaintext, &new_secret(), random::<16>())
}

/// [`encrypt`] with the sender's one-time key and the salt given, so that
/// the example of the RFC can be checked.
fn encrypt_with(
    receiver: &Receiver,
    plaintext: &[u8],
    sender: &SecretKey,
    salt: [u8; 16],
) -> Vec<u8> {
    let sender_public = point(&sender.public_key());
    let shared = diffie_hellman(sender.to_nonzero_scalar(), receiver.public.as_affine());

    // RFC 8291 section 3.4: the key that the sender and the receiver share,
    // bound to both of their public keys and to the authentication secret.
    let mut key_info = b"WebPush: info\0".to_vec();
    key_info.extend_from_slice(&point(&receiver.public));
    key_info.extend_from_slice(&sender_public);
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(&receiver.auth), shared.raw_secret_bytes().as_slice())
        .expand(&key_info, &mut ikm)
        .expect("32 bytes are a valid length");

    // RFC 8188 section 2.2 and 2.3: the content encryption key and nonce.
    let prk = Hkdf::<Sha256>::new(Some(&salt), &ikm);
    let mut key = [0u8; 16];
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut key)
        .expect("16 bytes are a valid length");
    let mut nonce = [0u8; 12];
    prk.expand(b"Content-Encoding: nonce\0", &mut nonce)
        .expect("12 bytes are a valid length");

    // The only record is the last one: its text ends in 0x02.
    let mut record = plaintext.to_vec();
    record.push(2);
    let sealed = Aes128Gcm::new_from_slice(&key)
        .expect("the key has 16 bytes")
        .encrypt(
            &Nonce::try_from(nonce.as_slice()).expect("the nonce has 12 bytes"),
            record.as_slice(),
        )
        .expect("a short record can be sealed");

    // RFC 8188 section 2.1: salt, record size, key id (here the sender's key).
    let mut body = Vec::with_capacity(21 + sender_public.len() + sealed.len());
    body.extend_from_slice(&salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(sender_public.len() as u8);
    body.extend_from_slice(&sender_public);
    body.extend_from_slice(&sealed);
    body
}

/// The server's VAPID key pair: how it proves to a push service that it is
/// the one the phone's endpoint was made for.
pub struct Vapid {
    signing: SigningKey,
    public: String,
}

impl Vapid {
    pub fn generate() -> Self {
        Self::from_secret(&new_secret())
    }

    /// The key from the 32 bytes of its secret.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        Some(Self::from_secret(&SecretKey::from_slice(bytes).ok()?))
    }

    fn from_secret(secret: &SecretKey) -> Self {
        Self {
            public: URL_SAFE_NO_PAD.encode(point(&secret.public_key())),
            signing: SigningKey::from(secret),
        }
    }

    pub fn secret_bytes(&self) -> Vec<u8> {
        self.signing.to_bytes().to_vec()
    }

    /// The public key as the phones and the push services know it: the
    /// uncompressed point, base64url.
    pub fn public_key(&self) -> &str {
        &self.public
    }

    /// The `Authorization` header for a push service at `audience` (its
    /// origin), good until `expires` (seconds since 1970, at most a day away).
    /// `subject` is where the service can reach whoever runs this server.
    pub fn authorization(&self, audience: &str, expires: i64, subject: &str) -> String {
        let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = URL_SAFE_NO_PAD.encode(
            serde_json::json!({"aud": audience, "exp": expires, "sub": subject}).to_string(),
        );
        let signed = format!("{header}.{claims}");
        let signature: Signature = self.signing.sign(signed.as_bytes());
        format!(
            "vapid t={signed}.{}, k={}",
            URL_SAFE_NO_PAD.encode(signature.to_bytes()),
            self.public
        )
    }
}

/// The phone's side, for tests: keys that a distributor would hand out, and
/// the reading of what the server sends.
#[cfg(any(test, feature = "test-support"))]
pub mod phone {
    use super::*;
    use lafamilia_api::PushTarget;

    pub struct Phone {
        secret: SecretKey,
        auth: [u8; AUTH_BYTES],
    }

    impl Default for Phone {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Phone {
        pub fn new() -> Self {
            Self {
                secret: new_secret(),
                auth: random::<AUTH_BYTES>(),
            }
        }

        /// A phone with keys that are given, base64url.
        pub fn from_texts(private: &str, auth: &str) -> Self {
            Self {
                secret: SecretKey::from_slice(&URL_SAFE_NO_PAD.decode(private).unwrap()).unwrap(),
                auth: URL_SAFE_NO_PAD.decode(auth).unwrap().try_into().unwrap(),
            }
        }

        /// What the app sends the server for an endpoint.
        pub fn target(&self, endpoint: &str) -> PushTarget {
            PushTarget {
                endpoint: endpoint.to_owned(),
                public_key: URL_SAFE_NO_PAD.encode(point(&self.secret.public_key())),
                auth: URL_SAFE_NO_PAD.encode(self.auth),
            }
        }

        /// The text of a message, or `None` if it is not for this phone.
        pub fn open(&self, body: &[u8]) -> Option<Vec<u8>> {
            let (salt, rest) = body.split_at_checked(16)?;
            let id_len = *rest.get(4)? as usize;
            let sender = PublicKey::from_sec1_bytes(rest.get(5..5 + id_len)?).ok()?;
            let sealed = rest.get(5 + id_len..)?;
            let shared = diffie_hellman(self.secret.to_nonzero_scalar(), sender.as_affine());
            let mut info = b"WebPush: info\0".to_vec();
            info.extend_from_slice(&point(&self.secret.public_key()));
            info.extend_from_slice(&point(&sender));
            let mut ikm = [0u8; 32];
            Hkdf::<Sha256>::new(Some(&self.auth), shared.raw_secret_bytes().as_slice())
                .expand(&info, &mut ikm)
                .ok()?;
            let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
            let (mut key, mut nonce) = ([0u8; 16], [0u8; 12]);
            prk.expand(b"Content-Encoding: aes128gcm\0", &mut key)
                .ok()?;
            prk.expand(b"Content-Encoding: nonce\0", &mut nonce).ok()?;
            let mut plain = Aes128Gcm::new_from_slice(&key)
                .ok()?
                .decrypt(&Nonce::try_from(nonce.as_slice()).ok()?, sealed)
                .ok()?;
            (plain.pop() == Some(2)).then_some(plain)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::phone::Phone;
    use super::*;
    use p256::ecdsa::VerifyingKey;
    use p256::ecdsa::signature::Verifier;

    fn b64(text: &str) -> Vec<u8> {
        URL_SAFE_NO_PAD.decode(text).unwrap()
    }

    // The example of RFC 8291 section 5.
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";
    const RECEIVER_PRIVATE: &str = "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94";
    const RECEIVER_PUBLIC: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const SENDER_PRIVATE: &str = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
    const SALT: &str = "DGv6ra1nlYgDCS1FRnbzlw";
    const MESSAGE: &[u8] = b"When I grow up, I want to be a watermelon";
    const EXPECTED: &str = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml\
        mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT\
        pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";

    fn phone() -> Phone {
        Phone::from_texts(RECEIVER_PRIVATE, AUTH)
    }

    #[test]
    fn the_example_of_rfc_8291_is_reproduced_byte_for_byte() {
        let receiver = Receiver::parse(RECEIVER_PUBLIC, AUTH).unwrap();
        let sender = SecretKey::from_slice(&b64(SENDER_PRIVATE)).unwrap();
        let body = encrypt_with(&receiver, MESSAGE, &sender, b64(SALT).try_into().unwrap());
        assert_eq!(URL_SAFE_NO_PAD.encode(&body), EXPECTED);
    }

    #[test]
    fn a_message_with_fresh_keys_opens_with_the_receivers_key() {
        let receiver = Receiver::parse(RECEIVER_PUBLIC, AUTH).unwrap();
        let (one, two) = (encrypt(&receiver, MESSAGE), encrypt(&receiver, MESSAGE));
        assert_eq!(phone().open(&one).unwrap(), MESSAGE);
        assert_eq!(phone().open(&two).unwrap(), MESSAGE);
        // Every message has its own salt and key.
        assert_ne!(one, two);
    }

    #[test]
    fn a_receiver_needs_a_point_of_the_curve_and_a_16_byte_secret() {
        assert!(Receiver::parse(RECEIVER_PUBLIC, AUTH).is_some());
        assert!(Receiver::parse(RECEIVER_PUBLIC, "BTBZMqHH6r4Tts7J").is_none());
        assert!(Receiver::parse(RECEIVER_PUBLIC, "not base64 !").is_none());
        // Right size and prefix, but no point of the curve.
        let mut off = vec![4u8];
        off.extend_from_slice(&[1u8; 64]);
        assert!(Receiver::parse(&URL_SAFE_NO_PAD.encode(&off), AUTH).is_none());
        // Compressed and too short.
        let mut short = b64(RECEIVER_PUBLIC);
        short.truncate(33);
        assert!(Receiver::parse(&URL_SAFE_NO_PAD.encode(&short), AUTH).is_none());
        assert!(Receiver::parse("", AUTH).is_none());
    }

    #[test]
    fn the_vapid_token_is_a_jwt_that_its_key_verifies() {
        let vapid = Vapid::generate();
        let header = vapid.authorization(
            "https://push.example.org",
            1_900_000_000,
            "https://family.example",
        );
        let rest = header.strip_prefix("vapid t=").unwrap();
        let (token, key) = rest.split_once(", k=").unwrap();
        assert_eq!(key, vapid.public_key());
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: serde_json::Value = serde_json::from_slice(&b64(parts[1])).unwrap();
        assert_eq!(claims["aud"], "https://push.example.org");
        assert_eq!(claims["exp"], 1_900_000_000);
        assert_eq!(claims["sub"], "https://family.example");
        let header: serde_json::Value = serde_json::from_slice(&b64(parts[0])).unwrap();
        assert_eq!(header["alg"], "ES256");
        // The published key checks the signature over the first two parts.
        let verifying = VerifyingKey::from_sec1_bytes(&b64(key)).unwrap();
        let signature = Signature::from_slice(&b64(parts[2])).unwrap();
        assert!(
            verifying
                .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
                .is_ok()
        );
        // Another key's signature does not pass.
        let other = Vapid::generate().authorization("https://push.example.org", 1_900_000_000, "x");
        let forged = other
            .rsplit(", k=")
            .nth(1)
            .unwrap()
            .rsplit('.')
            .next()
            .unwrap();
        let forged = Signature::from_slice(&b64(forged)).unwrap();
        assert!(
            verifying
                .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &forged)
                .is_err()
        );
    }

    #[test]
    fn a_key_survives_being_kept_as_bytes() {
        let vapid = Vapid::generate();
        let again = Vapid::from_bytes(&vapid.secret_bytes()).unwrap();
        assert_eq!(again.public_key(), vapid.public_key());
        assert!(Vapid::from_bytes(&[0u8; 32]).is_none());
        assert!(Vapid::from_bytes(&[1u8; 5]).is_none());
    }
}
