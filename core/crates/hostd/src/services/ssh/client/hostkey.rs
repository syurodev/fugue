//! Whether a server's key is acceptable for one hop (SSH-04, ssh.mdx §5). It writes nothing:
//! trusting a key is the owner's act, stored in the configuration.

use std::io::Read;
use std::path::Path;

use fugue_platform::errcode::Code;
use russh::keys::ssh_key::{Algorithm, EcdsaCurve, HashAlg, PublicKey};

use super::file;
use super::knownhosts::{KnownHosts, Verdict};
use super::report::{Failure, Hop, Step, WARNING_KNOWN_HOSTS_DIFFERS};

/// The largest `known_hosts` that is read.
const MAX_KNOWN_HOSTS_BYTES: u64 = 4 * 1024 * 1024;

/// The host key algorithms, in the order the Go host offers them. The order decides which key a
/// server with several presents, so a fingerprint trusted by one host holds on the other.
/// Certificates are not offered: they must not be a way around a revoked or changed key.
const ALGORITHMS: [Algorithm; 6] = [
    Algorithm::Rsa { hash: Some(HashAlg::Sha256) },
    Algorithm::Rsa { hash: Some(HashAlg::Sha512) },
    Algorithm::Ecdsa { curve: EcdsaCurve::NistP256 },
    Algorithm::Ecdsa { curve: EcdsaCurve::NistP384 },
    Algorithm::Ecdsa { curve: EcdsaCurve::NistP521 },
    Algorithm::Ed25519,
];

/// `SHA256:` and the key's digest, as OpenSSH writes it.
pub(crate) fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

pub(super) struct HostCheck {
    known: Option<KnownHosts>,
    trusted: Vec<String>,
    hop: Hop,
}

/// Reads `known_hosts` now. A missing file means no known hosts; one that cannot be read or parsed
/// fails the attempt, because to ignore it would lower the check.
fn known_hosts(home: &Path, hop: Hop) -> Result<Option<KnownHosts>, Failure> {
    let refused = |message: &str| Failure::new(Step::HostKey, hop, Code::SSHConnectFailed, message);
    let file = match file::open_confined(&home.join(".ssh").join("known_hosts"), MAX_KNOWN_HOSTS_BYTES) {
        Ok(file) => file,
        Err(error) if error.code() == Code::SSHKeyFileNotFound => return Ok(None),
        Err(_) => return Err(refused("known_hosts cannot be read")),
    };
    let mut data = Vec::new();
    let read = file.file.take(MAX_KNOWN_HOSTS_BYTES + 1).read_to_end(&mut data);
    if read.is_err() || data.len() as u64 > MAX_KNOWN_HOSTS_BYTES {
        return Err(refused("known_hosts cannot be read"));
    }
    KnownHosts::parse(&data).map(Some).map_err(|_| refused("known_hosts cannot be parsed"))
}

impl HostCheck {
    /// `home` empty is unknown, and no file is read. It reads a file, so it runs off the runtime.
    pub(super) fn load(home: &Path, trusted: Vec<String>, hop: Hop) -> Result<Self, Failure> {
        let known = match home.as_os_str().is_empty() {
            true => None,
            false => known_hosts(home, hop)?,
        };
        Ok(Self { known, trusted, hop })
    }

    /// The host key algorithms to offer (SSH-15). When nothing was trusted here the types on file
    /// for the host come first, as OpenSSH does to avoid a false mismatch with a server of several
    /// keys. The others follow, so that a server with none of those types shows its key and is
    /// reported as changed. `ssh-rsa` (SHA-1) is offered only with `allow_sha1`.
    pub(super) fn algorithms(&self, host: &str, port: u16, allow_sha1: bool) -> Vec<Algorithm> {
        let mut offered = Vec::new();
        if let (Some(known), true) = (&self.known, self.trusted.is_empty()) {
            for key in known.on_file(host, port) {
                let of_key: &[Algorithm] = match key.algorithm() {
                    Algorithm::Rsa { .. } => &[ALGORITHMS[1].clone(), ALGORITHMS[0].clone()],
                    other => &[other],
                };
                for algorithm in of_key.iter().filter(|a| ALGORITHMS.contains(a)) {
                    if !offered.contains(algorithm) {
                        offered.push(algorithm.clone());
                    }
                }
            }
        }
        for algorithm in ALGORITHMS {
            if !offered.contains(&algorithm) {
                offered.push(algorithm);
            }
        }
        if allow_sha1 {
            offered.push(Algorithm::Rsa { hash: None });
        }
        offered
    }

    /// Whether the key is acceptable. `Ok` carries the warning of a trusted key that
    /// `known_hosts` has another key in place of.
    pub(super) fn verify(&self, host: &str, port: u16, key: &PublicKey) -> Result<Option<&'static str>, Failure> {
        let presented = fingerprint(key);
        let verdict = self.known.as_ref().map(|known| known.check(host, port, key));
        let mut on_file: Vec<String> = match verdict {
            Some(Verdict::Match) => return Ok(None),
            // Never trustable, not even after a Trust.
            Some(Verdict::Revoked) => {
                let message = "the server's host key is revoked in known_hosts";
                let mut failure = Failure::new(Step::HostKey, self.hop, Code::SSHHostKeyRevoked, message);
                failure.fingerprint = presented;
                return Err(failure);
            }
            Some(Verdict::Other(keys)) => keys.into_iter().map(fingerprint).collect(),
            None => Vec::new(),
        };
        if self.trusted.contains(&presented) {
            return Ok((!on_file.is_empty()).then_some(WARNING_KNOWN_HOSTS_DIFFERS));
        }
        // A host with a key on file, there or here, that now shows another one has changed.
        on_file.extend(self.trusted.iter().cloned());
        on_file.sort();
        on_file.dedup();
        let mut failure = if on_file.is_empty() {
            let message = format!("the server's host key is unknown: {presented}");
            Failure::new(Step::HostKey, self.hop, Code::SSHHostKeyUnknown, message)
        } else {
            let message = format!("the server's host key changed: was {}, now {presented}", on_file.join(", "));
            Failure::new(Step::HostKey, self.hop, Code::SSHHostKeyChanged, message)
        };
        (failure.fingerprint, failure.known) = (presented, on_file);
        Err(failure)
    }
}
