//! Stand-in for a phone's secure hardware, with its own vendor root.

use moto_server::attest::{PACKAGE, Policy};
use moto_shared::trust::Sample;
use rcgen::*;
use ring::{rand::SystemRandom, signature as sig};
use x509_parser::prelude::{FromDer, X509Certificate};

pub struct Phone {
    root_key: KeyPair,
    root_der: Vec<u8>,
}

/// What the secure hardware reports. The default is an untouched phone.
pub struct State {
    pub locked: bool,
    /// 0 verified, 1 self signed (custom ROM), 2 unverified.
    pub boot: u8,
    /// 0 software, 1 TEE, 2 StrongBox.
    pub level: u8,
    pub package: &'static str,
    pub signer: [u8; 32],
}

impl Default for State {
    fn default() -> Self {
        Self {
            locked: true,
            boot: 0,
            level: 1,
            package: PACKAGE,
            signer: [7; 32],
        }
    }
}

pub struct Key(sig::EcdsaKeyPair);

impl Key {
    pub fn sign(&self, msg: &[u8]) -> Vec<u8> {
        self.0
            .sign(&SystemRandom::new(), msg)
            .unwrap()
            .as_ref()
            .to_vec()
    }
}

fn tlv(tag: &[u8], body: &[u8]) -> Vec<u8> {
    let n = body.len();
    let len = if n < 128 {
        vec![n as u8]
    } else {
        vec![0x82, (n >> 8) as u8, n as u8]
    };
    [tag, &len, body].concat()
}
fn ctx(n: u32, body: &[u8]) -> Vec<u8> {
    tlv(&[0xbf, 0x80 | (n >> 7) as u8, (n & 0x7f) as u8], body)
}

fn description(challenge: &[u8], s: &State) -> Vec<u8> {
    let pkg = tlv(
        &[0x30],
        &[tlv(&[4], s.package.as_bytes()), tlv(&[2], &[1])].concat(),
    );
    let app = tlv(
        &[0x30],
        &[tlv(&[0x31], &pkg), tlv(&[0x31], &tlv(&[4], &s.signer))].concat(),
    );
    let lock = if s.locked { 0xff } else { 0 };
    let root = [
        tlv(&[4], &[1; 32]),
        tlv(&[1], &[lock]),
        tlv(&[10], &[s.boot]),
        tlv(&[4], &[2; 32]),
    ]
    .concat();
    let hw = [ctx(702, &tlv(&[2], &[0])), ctx(704, &tlv(&[0x30], &root))].concat();
    let head = [
        tlv(&[2], &[100]),
        tlv(&[10], &[s.level]),
        tlv(&[2], &[100]),
        tlv(&[10], &[s.level]),
    ]
    .concat();
    let tail = [
        tlv(&[4], challenge),
        tlv(&[4], &[]),
        tlv(&[0x30], &ctx(709, &tlv(&[4], &app))),
        tlv(&[0x30], &hw),
    ]
    .concat();
    tlv(&[0x30], &[head, tail].concat())
}

fn ca() -> CertificateParams {
    let mut p = CertificateParams::new(vec![]).unwrap();
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.distinguished_name.push(DnType::CommonName, "test root");
    p
}

impl Phone {
    pub fn new() -> (Self, Policy) {
        let root_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
        let root_der = ca().self_signed(&root_key).unwrap().der().to_vec();
        let spki = X509Certificate::from_der(&root_der)
            .unwrap()
            .1
            .public_key()
            .raw
            .to_vec();
        (
            Self { root_key, root_der },
            Policy {
                roots: vec![spki],
                app_certs: vec![vec![7; 32]],
            },
        )
    }

    pub fn enroll(&self, challenge: &[u8], state: &State) -> (Vec<Vec<u8>>, Key) {
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
        let mut p = CertificateParams::new(vec![]).unwrap();
        p.custom_extensions.push(CustomExtension::from_oid_content(
            &[1, 3, 6, 1, 4, 1, 11129, 2, 1, 17],
            description(challenge, state),
        ));
        let leaf = p
            .signed_by(&key, &Issuer::new(ca(), &self.root_key))
            .unwrap();
        let signer = sig::EcdsaKeyPair::from_pkcs8(
            &sig::ECDSA_P256_SHA256_ASN1_SIGNING,
            &key.serialize_der(),
            &SystemRandom::new(),
        )
        .unwrap();
        (
            vec![leaf.der().to_vec(), self.root_der.clone()],
            Key(signer),
        )
    }
}

/// Ten minutes at about 50 km/h, different for every seed.
#[allow(dead_code)]
pub fn recording(seed: u64) -> Vec<Sample> {
    let mut x = seed | 1;
    let mut noise = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % 20_001) as f64 / 10_000.0 - 1.0
    };
    let start = moto_server::now_ms() - 602_000;
    let (mut lat, mut lng, mut brg) = (-6.2 + seed as f64 / 1e3, 106.8, 40.0_f64);
    (0..600)
        .map(|i| {
            let spd = 14.0 + noise();
            let turn = if i % 60 > 50 { 12.0 } else { noise() };
            brg = (brg + turn).rem_euclid(360.0);
            lat += spd * brg.to_radians().cos() / 111_195.0;
            lng += spd * brg.to_radians().sin() / (111_195.0 * 0.994);
            Sample {
                t: start + i * 1000,
                e: 9_000 + i * 1000,
                lat: lat + noise() * 4e-6,
                lng: lng + noise() * 4e-6,
                alt: Some(30.0 + noise() as f32),
                spd: spd as f32,
                brg: Some(brg as f32),
                acc: 5.0,
                sats: 15,
                cn0: 30.0 + noise() as f32,
                cn0_sd: 5.0,
                mock: false,
                vib: Some(1.3),
                yaw: Some(turn as f32),
            }
        })
        .collect()
}
