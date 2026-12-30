//! RFC 5929 §4.1 `tls-server-end-point` certificate hash for SCRAM-SHA-256-PLUS channel binding.

use sha2::{Digest, Sha256, Sha384, Sha512};

// DER-encoded OIDs for SHA-384 and SHA-512 signature algorithms:
// sha384WithRSAEncryption: 1.2.840.113549.1.1.12
const OID_RSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c];
// sha512WithRSAEncryption: 1.2.840.113549.1.1.13
const OID_RSA_SHA512: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0d];
// ecdsa-with-SHA384: 1.2.840.10045.4.3.3
const OID_ECDSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03];
// ecdsa-with-SHA512: 1.2.840.10045.4.3.4
const OID_ECDSA_SHA512: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x04];

/// Reads one DER TLV element, returning `(tag, content, remaining)`.
fn read_tlv(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = input.split_first()?;
    let (&first_len, rest) = rest.split_first()?;
    let (len, body) = if first_len & 0x80 == 0 {
        (usize::from(first_len), rest)
    } else {
        let count = usize::from(first_len & 0x7f);
        if count == 0 || count > std::mem::size_of::<usize>() || rest.len() < count {
            return None;
        }
        let mut len = 0usize;
        for &b in &rest[..count] {
            len = len.checked_shl(8)?.checked_add(usize::from(b))?;
        }
        (len, &rest[count..])
    };
    if body.len() < len {
        return None;
    }
    Some((tag, &body[..len], &body[len..]))
}

/// Extracts the `signatureAlgorithm` OID from a DER-encoded X.509 certificate.
fn signature_oid(cert_der: &[u8]) -> Option<&[u8]> {
    let (tag, cert, _) = read_tlv(cert_der)?;
    if tag != 0x30 {
        return None;
    }
    // Skip tbsCertificate (SEQUENCE).
    let (tbs_tag, _, after_tbs) = read_tlv(cert)?;
    if tbs_tag != 0x30 {
        return None;
    }
    // Read signatureAlgorithm (SEQUENCE) -> algorithm (OID).
    let (alg_tag, alg_seq, _) = read_tlv(after_tbs)?;
    if alg_tag != 0x30 {
        return None;
    }
    let (oid_tag, oid, _) = read_tlv(alg_seq)?;
    (oid_tag == 0x06).then_some(oid)
}

/// Computes the RFC 5929 `tls-server-end-point` digest of a leaf DER certificate.
/// Uses SHA-384 / SHA-512 when the certificate's signature algorithm uses them, otherwise SHA-256.
pub(crate) fn tls_server_end_point(cert_der: &[u8]) -> Vec<u8> {
    match signature_oid(cert_der) {
        Some(OID_RSA_SHA384 | OID_ECDSA_SHA384) => Sha384::digest(cert_der).to_vec(),
        Some(OID_RSA_SHA512 | OID_ECDSA_SHA512) => Sha512::digest(cert_der).to_vec(),
        _ => Sha256::digest(cert_der).to_vec(),
    }
}
