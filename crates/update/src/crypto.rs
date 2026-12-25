use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use base64::{Engine, engine::general_purpose::STANDARD};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use p256::pkcs8::DecodePublicKey;
use sha2::{Digest, Sha256};

use crate::error::{IoContext, Result, invalid, untrusted};

/// The release owner's public keys (base64 SubjectPublicKeyInfo, ECDSA P-256).
/// Winshot up to 1.0.14 trusts the same key. The signature context keeps the two manifest formats separate.
/// To rotate keys, ship both keys in one release, then sign later releases with the new key.
pub const TRUSTED_PUBLIC_KEYS: &[&str] = &[
    "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEkJ6eDUCyPKVk8gfZCrqxCkzutcsthrOdzm/BNC9yZWL/7ZR33lKSFJtohedywbGVGw9/7E463MixfcJXzgtKkw==",
];

/// Signed in front of the manifest text.
const SIGNATURE_CONTEXT: &[u8] = b"winshot-update-manifest-v2\0";

const FILE_SHARE_READ: u32 = 1;

/// The public keys an update may be signed with.
#[derive(Clone)]
pub struct TrustedKeys(Vec<VerifyingKey>);

impl TrustedKeys {
    /// [`TRUSTED_PUBLIC_KEYS`].
    pub fn embedded() -> Self {
        Self::from_base64(TRUSTED_PUBLIC_KEYS).expect("the embedded keys are valid")
    }

    pub fn from_base64(keys: &[&str]) -> Result<Self> {
        keys.iter()
            .map(|key| {
                let der = STANDARD.decode(key).ok()?;
                VerifyingKey::from_public_key_der(&der).ok()
            })
            .collect::<Option<Vec<_>>>()
            .filter(|keys| !keys.is_empty())
            .map_or_else(
                || invalid("The update signing keys are invalid."),
                |keys| Ok(Self(keys)),
            )
    }

    /// `signature` is base64 r||s (IEEE P1363).
    pub(crate) fn verify(&self, text: &str, signature: &str) -> bool {
        let Some(signature) = STANDARD
            .decode(signature)
            .ok()
            .and_then(|bytes| Signature::from_slice(&bytes).ok())
        else {
            return false;
        };
        let message = signed_message(text);
        self.0
            .iter()
            .any(|key| key.verify(&message, &signature).is_ok())
    }
}

pub(crate) fn signed_message(text: &str) -> Vec<u8> {
    [SIGNATURE_CONTEXT, text.as_bytes()].concat()
}

#[cfg(any(test, feature = "signer"))]
pub(crate) fn sign_text(text: &str, key: &p256::ecdsa::SigningKey) -> String {
    use p256::ecdsa::signature::Signer;
    let signature: Signature = key.sign(&signed_message(text));
    STANDARD.encode(signature.to_bytes())
}

/// The signature that Winshot up to 1.0.14 checks an installer with: over its bytes alone.
#[cfg(any(test, feature = "signer"))]
pub(crate) fn sign_file(path: &Path, key: &p256::ecdsa::SigningKey) -> Result<String> {
    use p256::ecdsa::signature::DigestSigner;
    let mut digest = Sha256::new();
    std::io::copy(&mut File::open(path).at("open", path)?, &mut digest).at("read", path)?;
    let signature: Signature = key.sign_digest(digest);
    Ok(STANDARD.encode(signature.to_bytes()))
}

pub(crate) fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn hash_bytes(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The size and lowercase SHA-256 of a file.
pub fn hash_file(path: &Path) -> Result<(u64, String)> {
    hash_reader(&mut File::open(path).at("open", path)?).at("read", path)
}

fn hash_reader(source: &mut impl Read) -> std::io::Result<(u64, String)> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    let mut size = 0;
    loop {
        let read = source.read(&mut buffer)?;
        if read == 0 {
            return Ok((size, hex(&hash.finalize())));
        }
        hash.update(&buffer[..read]);
        size += read as u64;
    }
}

/// A verified file that nothing can change, replace or delete while this is alive.
pub(crate) struct LockedFile {
    pub path: PathBuf,
    _file: File,
}

impl LockedFile {
    /// Locks the file, then checks it, so what was checked is what gets used.
    pub fn verify(path: &Path, size: u64, sha256: &str) -> Result<Self> {
        let mut file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .at("open", path)?;
        if hash_reader(&mut file).at("read", path)? != (size, sha256.to_owned()) {
            return untrusted(format!("{} failed verification.", path.display()));
        }
        Ok(Self {
            path: path.to_owned(),
            _file: file,
        })
    }
}
