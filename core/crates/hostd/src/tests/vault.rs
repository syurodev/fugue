use super::*;

#[test]
fn an_unlock_failure_carries_the_go_code_and_never_its_cause() {
    let vault = test_vault();
    let not_configured = unlock_refusal(&vault, Error::new(Code::FailedPrecondition, "vault is not configured"));
    assert_eq!(not_configured.message(), "the vault is not configured yet");
    let wrong = unlock_refusal(&vault, Error::new(Code::PermissionDenied, "unlock failed"));
    assert_eq!(wrong.message(), "the vault passphrase or recovery key is invalid");
    let broken = unlock_refusal(&vault, Error::new(Code::Internal, "the keyring at /private is broken"));
    assert_eq!(broken.message(), "internal error");
}

#[tokio::test]
async fn a_refused_setup_says_why_in_the_go_hosts_words() {
    let vault = vault_over(Kept::default());
    let refused = async |passphrase: &str| {
        let err = setup(&vault, Secret::new(passphrase.as_bytes().to_vec())).await.err().unwrap();
        (crate::errors::reason(&err), err.message().to_owned())
    };
    let short = ("invalid_argument".to_owned(), "passphrase must be at least 8 bytes".to_owned());
    assert_eq!(refused("short").await, short);
    setup(&vault, Secret::new(b"long enough".to_vec())).await.unwrap();
    let again = ("vault.already_configured".to_owned(), "the vault is already configured".to_owned());
    assert_eq!(refused("long enough").await, again);
}

#[test]
fn the_payload_names_the_backoff_only_while_there_is_one() {
    let snapshot = test_vault().snapshot();
    let quiet: serde_json::Value = serde_json::from_slice(&payload(&snapshot, 0)).unwrap();
    assert_eq!(quiet["state"], "not_configured");
    assert!(quiet.get("retry_after_seconds").is_none());
    let blocked: serde_json::Value = serde_json::from_slice(&payload(&snapshot, 7)).unwrap();
    assert_eq!(blocked["retry_after_seconds"], 7);
}

struct Empty;

impl fugue_vault::KeyringStore for Empty {
    fn load(&self) -> Result<Option<Vec<u8>>, Error> {
        Ok(None)
    }

    fn create(&self, _keyring: &[u8], _caller: &std::sync::Weak<()>) -> Result<(), Error> {
        Ok(())
    }
}

/// A store that keeps what was created, so that a second setup finds it.
#[derive(Default)]
struct Kept(std::sync::Mutex<Option<Vec<u8>>>);

impl fugue_vault::KeyringStore for Kept {
    fn load(&self) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn create(&self, keyring: &[u8], _caller: &std::sync::Weak<()>) -> Result<(), Error> {
        *self.0.lock().unwrap() = Some(keyring.to_vec());
        Ok(())
    }
}

fn test_vault() -> Vault {
    vault_over(Empty)
}

fn vault_over(store: impl fugue_vault::KeyringStore + 'static) -> Vault {
    use fugue_platform::clock::SystemClock;
    use fugue_platform::ids::{OsRandom, Sequence};

    Vault::new(store, &Sequence::new("vault-"), Arc::new(OsRandom), Arc::new(SystemClock)).unwrap()
}
