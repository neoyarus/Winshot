//! The update signing key: PKCS#8 encrypted with Windows DPAPI for the current user, in the file the first releases'
//! UpdateSigner uses, so both tools share one key.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use p256::ecdsa::SigningKey;
use p256::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use zeroize::Zeroizing;

const ENTROPY: &[u8] = b"Winshot update signing key v1";

pub struct KeyStore {
    pub file: PathBuf,
}

impl KeyStore {
    pub fn default_file() -> Result<PathBuf> {
        let folder = std::env::var_os("APPDATA").context("APPDATA isn't set")?;
        Ok(PathBuf::from(folder).join(r"WinshotRelease\update-signing-key.dpapi"))
    }

    pub fn load(&self) -> Result<SigningKey> {
        let encrypted = std::fs::read(&self.file).with_context(|| {
            format!(
                "No signing key at {}. Run `init` or `import-backup`.",
                self.file.display()
            )
        })?;
        let der = dpapi(&encrypted, false)
            .context("The signing key can't be decrypted by this Windows account")?;
        SigningKey::from_pkcs8_der(&der)
            .ok()
            .context("The signing key file is damaged")
    }

    /// Creates the key file; an existing one is never replaced.
    pub fn save(&self, key: &SigningKey) -> Result<()> {
        if self.file.exists() {
            bail!(
                "A signing key already exists at {}; move it away first.",
                self.file.display()
            );
        }
        let encrypted = dpapi(
            key.to_pkcs8_der()
                .ok()
                .context("The key can't be encoded")?
                .as_bytes(),
            true,
        )?;
        std::fs::create_dir_all(self.file.parent().context("Invalid key file")?)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.file)?;
        file.write_all(&encrypted)?;
        file.sync_all()?;
        Ok(())
    }
}

pub fn from_backup(text: &str) -> Result<SigningKey> {
    let der = Zeroizing::new(
        STANDARD
            .decode(text.trim())
            .ok()
            .context("The backup isn't base64")?,
    );
    SigningKey::from_pkcs8_der(&der)
        .ok()
        .context("The backup isn't a P-256 PKCS#8 key")
}

pub fn to_backup(key: &SigningKey) -> Result<Zeroizing<String>> {
    let der = key
        .to_pkcs8_der()
        .ok()
        .context("The key can't be encoded")?;
    Ok(Zeroizing::new(STANDARD.encode(der.as_bytes())))
}

/// Base64 SubjectPublicKeyInfo, the form in `TRUSTED_PUBLIC_KEYS`.
pub fn public_key(key: &SigningKey) -> Result<String> {
    let der = key
        .verifying_key()
        .to_public_key_der()
        .ok()
        .context("The key can't be encoded")?;
    Ok(STANDARD.encode(der.as_bytes()))
}

fn dpapi(data: &[u8], protect: bool) -> Result<Zeroizing<Vec<u8>>> {
    let blob = |bytes: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let (input, entropy) = (blob(data), blob(ENTROPY));
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let none = std::ptr::null();
    // SAFETY: the input blobs point at live slices, which these functions only read, and `output` is a live local.
    let done = unsafe {
        if protect {
            CryptProtectData(
                &input,
                none,
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if done == 0 {
        return Err(std::io::Error::last_os_error()).context("Windows data protection failed");
    }
    // SAFETY: on success `output` is a buffer of that size which is ours to wipe and free with LocalFree.
    unsafe {
        let bytes = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = Zeroizing::new(bytes.to_vec());
        zeroize::Zeroize::zeroize(bytes);
        LocalFree(output.pbData.cast());
        Ok(copy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway key exported by .NET, as `UpdateSigner export-backup` prints it.
    const DOTNET_BACKUP: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgGKdQW4ugk0omFhpWzwUe5NiysRSZgwgn5GrD9FcJ20qhRANCAASZ7Ejq4eKLbyszP5XzhZi/D/cQXSY1eIZVnyuK1aYkwH3XoX6FRU4PqDExcSuoRcev4Y1TRmP/VFykNHfSotBk";
    const DOTNET_PUBLIC: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEmexI6uHii28rMz+V84WYvw/3EF0mNXiGVZ8ritWmJMB916F+hUVOD6gxMXErqEXHr+GNU0Zj/1RcpDR30qLQZA==";

    #[test]
    fn a_dotnet_backup_can_be_imported_stored_and_exported() {
        let key = from_backup(&format!("{DOTNET_BACKUP}\r\n")).unwrap();
        assert_eq!(public_key(&key).unwrap(), DOTNET_PUBLIC);

        let temp = tempfile::tempdir().unwrap();
        let store = KeyStore {
            file: temp.path().join(r"keys\test.dpapi"),
        };
        assert!(store.load().is_err());
        store.save(&key).unwrap();
        assert_eq!(store.load().unwrap(), key);
        assert_eq!(from_backup(&to_backup(&key).unwrap()).unwrap(), key);

        let stored = std::fs::read(&store.file).unwrap();
        assert!(store.save(&key).is_err());
        assert_eq!(std::fs::read(&store.file).unwrap(), stored);

        std::fs::write(&store.file, &stored[..stored.len() - 1]).unwrap();
        assert!(store.load().is_err());
        assert!(from_backup("not a key").is_err());
    }
}
