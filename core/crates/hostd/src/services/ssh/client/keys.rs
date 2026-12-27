//! A private key, in the formats the Go host reads and no others.

use fugue_platform::errcode::{Code, Error};
use russh::keys::{decode_secret_key, Error as KeyError, PrivateKey};

/// An encrypted PEM key of the old format with a cipher or a type that the library cannot open.
pub(crate) const OLD_PEM: &str = "this old encrypted key format cannot be opened; convert the key with `ssh-keygen -p -f <key file>`";

const OPENSSH: &str = "-----BEGIN OPENSSH PRIVATE KEY-----";
const RSA: &str = "-----BEGIN RSA PRIVATE KEY-----";
const EC: &str = "-----BEGIN EC PRIVATE KEY-----";
/// PKCS#8 without encryption.
const PKCS8: &str = "-----BEGIN PRIVATE KEY-----";

fn invalid(message: &str) -> Error {
    Error::new(Code::SSHKeyFileInvalid, message)
}

fn unusable() -> Error {
    invalid("the key file is not a usable private key")
}

/// Parses the bytes of a key file, opening it with `passphrase` when it is encrypted. PuTTY files,
/// encrypted PKCS#8 and DSA keys are not usable, as on the Go host. Decrypting can take long: call
/// it off the runtime.
pub(super) fn parse(data: &[u8], passphrase: Option<&[u8]>) -> Result<PrivateKey, Error> {
    let text = std::str::from_utf8(data).map_err(|_| unusable())?;
    let first = text.lines().find(|line| line.starts_with("-----BEGIN ")).ok_or_else(unusable)?;
    if ![OPENSSH, RSA, EC, PKCS8].contains(&first) {
        return Err(unusable());
    }
    let old_encryption = text.lines().any(|line| line.starts_with("Proc-Type:") && line.contains("ENCRYPTED"));
    if old_encryption && !(first == RSA && text.lines().any(|line| line.starts_with("DEK-Info: AES-128-CBC,"))) {
        return Err(invalid(OLD_PEM));
    }
    // The causes are dropped: they can quote the file.
    match decode_secret_key(text, None) {
        Ok(key) => Ok(key),
        Err(KeyError::KeyIsEncrypted) => {
            let passphrase = passphrase.filter(|p| !p.is_empty());
            let passphrase = passphrase.ok_or_else(|| Error::new(Code::SSHKeyUnlockRequired, "the key is protected by a passphrase"))?;
            let refused = || Error::new(Code::SSHAuthFailed, "the key passphrase was refused");
            let passphrase = std::str::from_utf8(passphrase).map_err(|_| refused())?;
            decode_secret_key(text, Some(passphrase)).map_err(|_| refused())
        }
        Err(_) => Err(unusable()),
    }
}

#[cfg(test)]
mod tests {
    use fugue_platform::errcode::Code;

    use super::{parse, OLD_PEM};

    #[test]
    fn an_old_encrypted_format_that_cannot_be_opened_says_how_to_convert_it() {
        for (kind, cipher) in [("RSA", "DES-EDE3-CBC"), ("RSA", "AES-256-CBC"), ("EC", "AES-128-CBC")] {
            let pem = format!("-----BEGIN {kind} PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: {cipher},00\n\nAAAA\n");
            for passphrase in [None, Some("phrase".as_bytes())] {
                let error = parse(pem.as_bytes(), passphrase).unwrap_err();
                assert_eq!((error.code(), error.message()), (Code::SSHKeyFileInvalid, OLD_PEM), "{kind} {cipher}");
            }
        }
    }
}
