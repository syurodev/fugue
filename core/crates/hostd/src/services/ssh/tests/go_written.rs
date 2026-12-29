//! The SSH configurations as the Go host stored them (`storage/testdata/go_written`): the sealed
//! rows, the jump, the host key the owner trusted and the secret a configuration keeps.

use super::server::{ed25519, Fake, Options};
use fugue_secretstore::Owner;

use super::*;

const DATABASE: &[u8] = include_bytes!("../../../../../storage/testdata/go_written/database.fixture");
const WORKSPACE: &str = "contract-ws-1";

#[tokio::test]
async fn what_the_go_host_saved_is_read_trusted_and_edited() {
    let fx = Fixture::over(PathBuf::new(), Some(DATABASE)).await;
    let Listing::Full(listed) = fx.ssh.list(WORKSPACE.to_owned()).await.unwrap() else { panic!("the vault is unlocked") };
    let found = |name: &str| listed.iter().find(|config| config.name == name).unwrap_or_else(|| panic!("no {name}"));
    let (bastion, target, private) = (found("bastion"), found("target"), found("private"));
    assert_eq!(listed.len(), 3);
    assert_eq!(
        (bastion.host.as_str(), bastion.user.as_str(), bastion.auth, bastion.has_secret),
        ("127.0.0.1", "deploy", Auth::Password, true)
    );
    assert_eq!((target.host.as_str(), target.port, target.key_path.as_str()), ("::1", 2222, "~/.ssh/id"));
    assert_eq!(target.proxy_jump_id, bastion.id);
    assert_eq!((private.auth, private.scope.workspace_id.as_str()), (Auth::Agent, WORKSPACE));

    // The password and the key passphrase the Go host kept.
    for (config, kept) in [(bastion, "remote-login-7c1a"), (target, "go-key-passphrase")] {
        let (_, body) = fx.ssh.load_any(config.id.clone()).await.unwrap();
        let value = fx.ssh.secrets.open(Owner::Ssh, &body.secret_ref).await.unwrap();
        assert_eq!(value.reveal().as_slice(), kept.as_bytes(), "{}", config.name);
    }

    // The key the owner trusted on the Go host, in the form this host compares.
    let server = Fake::start(Options { keys: vec![ed25519(0)], ..Options::default() }).await;
    assert_eq!(bastion.trusted_host_keys, [server.fingerprint()]);

    // An edit that keeps the address keeps the secret and the trust.
    let edited = fx.save(Draft { name: "bastion edited".to_owned(), ..edit(bastion) }).await.unwrap();
    assert!(edited.has_secret);
    assert_eq!(edited.trusted_host_keys, bastion.trusted_host_keys);
    assert_eq!(edited.created_at, bastion.created_at);
}
