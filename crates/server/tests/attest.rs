//! Which phones are believed.

#[path = "support/phone.rs"]
mod phone;

use moto_server::attest::{Policy, verify, verify_signature};
use phone::{Phone, State};

fn problem(s: State) -> Option<&'static str> {
    let (p, policy) = Phone::new();
    let (chain, _) = p.enroll(b"nonce", &s);
    verify(&chain, b"nonce", &policy).unwrap().problem
}

#[test]
fn genuine_locked_phone_is_trusted() {
    assert_eq!(problem(State::default()), None);
}

#[test]
fn unlocked_emulated_or_patched_is_not() {
    for s in [
        State {
            locked: false,
            ..Default::default()
        },
        State {
            boot: 1,
            ..Default::default()
        },
        State {
            level: 0,
            ..Default::default()
        },
        State {
            signer: [8; 32],
            ..Default::default()
        },
        State {
            package: "com.fake",
            ..Default::default()
        },
    ] {
        assert!(problem(s).is_some());
    }
}

#[test]
fn chain_from_another_root_is_not_trusted() {
    let (p, _) = Phone::new();
    let (chain, _) = p.enroll(b"nonce", &State::default());
    let google = Policy::google(vec![vec![7; 32]]);
    assert!(verify(&chain, b"nonce", &google).unwrap().problem.is_some());
}

#[test]
fn replayed_or_spliced_chains_fail() {
    let (p, policy) = Phone::new();
    let (chain, _) = p.enroll(b"nonce", &State::default());
    assert!(verify(&chain, b"nonce", &policy).is_ok());
    assert!(verify(&chain, b"other", &policy).is_err());
    assert!(verify(&[], b"nonce", &policy).is_err());
    // A root that did not sign this leaf.
    let (q, _) = Phone::new();
    let (other, _) = q.enroll(b"nonce", &State::default());
    assert!(verify(&[chain[0].clone(), other[1].clone()], b"nonce", &policy).is_err());
    // The attested leaf used as if it were an issuer.
    let doubled = [&chain[..1], &chain[..]].concat();
    assert!(verify(&doubled, b"nonce", &policy).is_err());
}

#[test]
fn signatures_belong_to_the_enrolled_key() {
    let (p, policy) = Phone::new();
    let (chain, key) = p.enroll(b"nonce", &State::default());
    let public = verify(&chain, b"nonce", &policy).unwrap().public_key;
    let sig = key.sign(b"data");
    assert!(verify_signature(&public, b"data", &sig));
    assert!(!verify_signature(&public, b"dato", &sig));
}
