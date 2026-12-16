//! Android hardware key attestation.
//!
//! The phone's secure hardware signs a statement about a freshly generated key:
//! which app asked for it (package and signing certificate), whether the
//! bootloader is locked, and whether the OS is the one the vendor signed. A
//! patched APK, an emulator or a rooted phone cannot produce that statement.

use ring::digest::{SHA256, digest};
use std::collections::HashSet;
use x509_parser::{oid_registry::Oid, pem::Pem, prelude::*};

const ROOTS_PEM: &[u8] = include_bytes!("../assets/attestation_roots.pem");
pub const PACKAGE: &str = "id.mototrack.app";

/// Android Key Attestation extension, 1.3.6.1.4.1.11129.2.1.17.
fn ext_oid() -> Oid<'static> {
    Oid::from(&[1, 3, 6, 1, 4, 1, 11129, 2, 1, 17]).expect("valid oid")
}

pub struct Policy {
    /// Public keys (SPKI DER) the chain may end in.
    pub roots: Vec<Vec<u8>>,
    /// SHA-256 of the certificates we sign release APKs with.
    pub app_certs: Vec<Vec<u8>>,
}

impl Policy {
    pub fn google(app_certs: Vec<Vec<u8>>) -> Self {
        let roots = Pem::iter_from_buffer(ROOTS_PEM)
            .map(|p| {
                let p = p.expect("bundled root");
                p.parse_x509()
                    .expect("bundled root")
                    .public_key()
                    .raw
                    .to_vec()
            })
            .collect();
        Self { roots, app_certs }
    }
}

#[derive(Debug)]
pub struct Attested {
    /// Uncompressed P-256 point.
    pub public_key: Vec<u8>,
    /// Lowercase hex serials of every certificate, for the revocation list.
    pub serials: Vec<String>,
    /// `None` means fully trusted.
    pub problem: Option<&'static str>,
}

/// Checks the chain. `Err` means it is malformed or not about our challenge;
/// a valid chain from a phone that does not qualify comes back with `problem`.
pub fn verify(
    chain: &[Vec<u8>],
    challenge: &[u8],
    policy: &Policy,
) -> Result<Attested, &'static str> {
    if chain.is_empty() || chain.len() > 10 {
        return Err("Rantai sertifikat tidak valid");
    }
    let certs = chain
        .iter()
        .map(|d| X509Certificate::from_der(d).map(|(_, c)| c))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Sertifikat tidak bisa dibaca")?;
    let leaf = &certs[0];

    let public_key = leaf.public_key().subject_public_key.data.to_vec();
    if public_key.len() != 65 || public_key[0] != 4 {
        return Err("Jenis kunci tidak didukung");
    }
    let serials = certs
        .iter()
        .map(|c| format!("{:x}", c.tbs_certificate.serial))
        .collect();
    let done = |problem| {
        Ok(Attested {
            public_key: public_key.clone(),
            serials,
            problem,
        })
    };

    for (i, c) in certs.iter().enumerate() {
        let issuer = certs.get(i + 1).unwrap_or(c);
        if c.verify_signature(Some(issuer.public_key())).is_err() {
            return Err("Tanda tangan sertifikat tidak cocok");
        }
        // An attested app key must not be able to vouch for further keys.
        if i > 0 && c.get_extension_unique(&ext_oid()).ok().flatten().is_some() {
            return Err("Rantai sertifikat disisipi");
        }
    }
    let root = certs.last().unwrap().public_key().raw;
    if !policy.roots.iter().any(|r| r == root) {
        return done(Some(
            "HP ini tidak punya sertifikat keamanan resmi dari Google",
        ));
    }

    let ext = leaf
        .get_extension_unique(&ext_oid())
        .ok()
        .flatten()
        .ok_or("Sertifikat tidak memuat attestation")?;
    let d = parse_description(ext.value).ok_or("Attestation tidak bisa dibaca")?;
    if d.challenge != challenge {
        return Err("Attestation sudah kedaluwarsa, coba lagi");
    }

    done(if d.security_level < 1 {
        Some("Kunci tidak disimpan di chip keamanan HP")
    } else if d.package.as_deref() != Some(PACKAGE.as_bytes())
        || !d.signers.iter().any(|s| policy.app_certs.contains(s))
    {
        Some("Aplikasi bukan versi resmi")
    } else if !d.locked || d.boot_state != Some(0) {
        Some("Bootloader HP terbuka atau memakai ROM tidak resmi")
    } else if !d.generated {
        Some("Kunci tidak dibuat di HP ini")
    } else {
        None
    })
}

pub fn revoked(serials: &[String], list: &HashSet<String>) -> bool {
    serials.iter().any(|s| list.contains(s))
}

/// ECDSA P-256 / SHA-256 with a DER signature, as produced by Android Keystore.
pub fn verify_signature(public_key: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_ASN1, public_key)
        .verify(msg, sig)
        .is_ok()
}

pub fn sha256_hex(b: &[u8]) -> String {
    hex::encode(digest(&SHA256, b))
}

// ---- KeyDescription ----

#[derive(Debug, Default)]
struct Description {
    security_level: u8,
    challenge: Vec<u8>,
    package: Option<Vec<u8>>,
    signers: Vec<Vec<u8>>,
    locked: bool,
    boot_state: Option<u8>,
    generated: bool,
}

/// Minimal DER reader: the structure uses tag numbers above 30 everywhere,
/// and only a handful of fields matter.
struct Der<'a>(&'a [u8]);

impl<'a> Der<'a> {
    /// Returns the tag number (class bits dropped) and contents.
    fn next(&mut self) -> Option<(u32, &'a [u8])> {
        let (&first, mut b) = self.0.split_first()?;
        let mut tag = (first & 0x1f) as u32;
        if tag == 0x1f {
            tag = 0;
            loop {
                let (&x, rest) = b.split_first()?;
                b = rest;
                tag = tag.checked_mul(128)? | (x & 0x7f) as u32;
                if x & 0x80 == 0 {
                    break;
                }
            }
        }
        let (&l, mut b) = b.split_first()?;
        let mut len = l as usize;
        if l & 0x80 != 0 {
            let n = (l & 0x7f) as usize;
            if n == 0 || n > 3 || b.len() < n {
                return None;
            }
            len = b[..n].iter().fold(0, |a, x| a << 8 | *x as usize);
            b = &b[n..];
        }
        if b.len() < len {
            return None;
        }
        self.0 = &b[len..];
        Some((tag, &b[..len]))
    }
    fn value(&mut self) -> Option<&'a [u8]> {
        self.next().map(|x| x.1)
    }
}

fn parse_description(ext: &[u8]) -> Option<Description> {
    let mut seq = Der(Der(ext).value()?);
    let mut d = Description::default();
    seq.value()?; // attestationVersion
    let att_level = *seq.value()?.last()?;
    seq.value()?; // keyMintVersion
    let key_level = *seq.value()?.last()?;
    d.security_level = att_level.min(key_level);
    d.challenge = seq.value()?.to_vec();
    seq.value()?; // uniqueId
    let (software, hardware) = (seq.value()?, seq.value()?);

    for (list, hw) in [(software, false), (hardware, true)] {
        let mut l = Der(list);
        while !l.0.is_empty() {
            let (tag, v) = l.next()?;
            match tag {
                // Only believe the boot state and key origin when hardware says so.
                704 if hw => {
                    let mut r = Der(Der(v).value()?);
                    r.value()?; // verifiedBootKey
                    d.locked = r.value()?.first().is_some_and(|b| *b != 0);
                    d.boot_state = r.value()?.last().copied();
                }
                702 if hw => d.generated = Der(v).value()? == [0],
                709 => parse_app_id(Der(v).value()?, &mut d)?,
                _ => {}
            }
        }
    }
    Some(d)
}

fn parse_app_id(b: &[u8], d: &mut Description) -> Option<()> {
    let mut seq = Der(Der(b).value()?);
    let (mut packages, mut digests) = (Der(seq.value()?), Der(seq.value()?));
    let first = Der(packages.value()?).value()?;
    // Shared user ids list several packages; ours never does.
    if packages.0.is_empty() {
        d.package = Some(first.to_vec());
    }
    while !digests.0.is_empty() {
        d.signers.push(digests.value()?.to_vec());
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garbage_does_not_panic() {
        assert!(parse_description(&[0x30, 0x84, 1]).is_none());
        assert!(parse_description(&[]).is_none());
    }

    #[test]
    fn bundled_roots_are_readable() {
        assert_eq!(Policy::google(vec![]).roots.len(), 2);
    }
}
