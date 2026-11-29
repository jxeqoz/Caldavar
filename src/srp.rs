use std::sync::LazyLock;

use num_bigint::BigUint;
use num_traits::Zero;
use sha2::{Digest, Sha256};

use crate::crypto::random_bytes;

// SrpAuth `0x1807BA6A0`
const N_HEX: &str = "DA950C6C97918CAE89E4F5ECB32461032A217D740064BC12FC0723CD204BD02A7AE29B53F3310C13BA998B7910F8B6A14112CBC67BDD2427EDF494CB8BCA68510C0AAEE5346BD320845981546873069B337C073B9A9369D500873D647D261CCED571826E54C6089E7D5085DC2AF01FD861AE44C8E64BCA3EA4DCE942C5F5B89E5496C2741A9E7E9F509C261D104D11DD4494577038B33016E28D118AE4FD2E85D9C3557A2346FAECED3EDBE0F4D694411686BA6E65FEE43A772DC84D394ADAE5A14AF33817351D29DE074740AA263187AB18E3A25665EACAA8267C16CDE064B1D5AF0588893C89C1556D6AEF644A3BA6BA3F7DEC2F3D6FDC30AE43FBD6D144BB";
const N_LEN: usize = 256;

struct Group {
    n: BigUint,
    g: BigUint,
    k: BigUint,
}

static GROUP: LazyLock<Group> = LazyLock::new(|| {
    let n = BigUint::parse_bytes(N_HEX.as_bytes(), 16).expect("valid SRP prime");
    let g = BigUint::from(2u32);
    let k = BigUint::from_bytes_be(&hash(&[&pad(&n), &pad(&g)]));
    Group { n, g, k }
});

fn pad(value: &BigUint) -> Vec<u8> {
    let bytes = value.to_bytes_be();
    let mut out = vec![0u8; N_LEN.saturating_sub(bytes.len())];
    out.extend_from_slice(&bytes);
    out
}

fn hash(parts: &[&[u8]]) -> Vec<u8> {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().to_vec()
}

fn decode_hex_lenient(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if text.len() % 2 == 1 {
        hex::decode(format!("0{text}")).ok()
    } else {
        hex::decode(text).ok()
    }
}

#[derive(Clone)]
pub struct Challenge {
    salt: Vec<u8>,
    verifier: BigUint,
    b: BigUint,
    big_b: BigUint,
}

impl Challenge {
    // SendPreAuth `0x1807B82F0`
    pub fn new(login: &str, password_hash: &str) -> Self {
        let salt = loop {
            let salt = random_bytes(N_LEN);
            if salt[0] != 0 {
                break salt;
            }
        };
        loop {
            let b = BigUint::from_bytes_be(&random_bytes(32));
            let challenge = Self::with_values(login, password_hash, salt.clone(), b);
            if pad(&challenge.big_b)[0] != 0 {
                return challenge;
            }
        }
    }

    fn with_values(login: &str, password_hash: &str, salt: Vec<u8>, b: BigUint) -> Self {
        let group = &*GROUP;
        let inner = hash(&[format!("{login}:{password_hash}").as_bytes()]);
        let x = BigUint::from_bytes_be(&hash(&[&salt, &inner]));
        let verifier = group.g.modpow(&x, &group.n);
        let big_b = (&group.k * &verifier + group.g.modpow(&b, &group.n)) % &group.n;
        Self { salt, verifier, b, big_b }
    }

    pub fn salt_hex(&self) -> String {
        hex::encode(&self.salt)
    }

    pub fn b_hex(&self) -> String {
        hex::encode(pad(&self.big_b))
    }

    // SrpAuth `0x1807BA6A0`
    // CheckServerProof `0x18082C6E0`
    // srp_debugInfo `0x180F30AA8`
    pub fn verify(&self, login: &str, a_hex: &str, proof_hex: &str) -> Option<String> {
        let group = &*GROUP;
        let a_bytes = decode_hex_lenient(a_hex)?;
        let a = BigUint::from_bytes_be(&a_bytes);
        if (&a % &group.n).is_zero() {
            return None;
        }
        let padded_b = pad(&self.big_b);
        let u = BigUint::from_bytes_be(&hash(&[&pad(&a), &padded_b]));
        let s = (&a * self.verifier.modpow(&u, &group.n)).modpow(&self.b, &group.n);
        let key = hash(&[&pad(&s)]);

        let hn = hash(&[&pad(&group.n)]);
        let hg = hash(&[&pad(&group.g)]);
        let hn_xor_hg: Vec<u8> = hn.iter().zip(&hg).map(|(left, right)| left ^ right).collect();
        let m1 = hash(&[
            &hn_xor_hg,
            &hash(&[login.as_bytes()]),
            &self.salt,
            &a_bytes,
            &padded_b,
            &key,
        ]);

        let client_proof = BigUint::from_bytes_be(&decode_hex_lenient(proof_hex)?);
        if client_proof != BigUint::from_bytes_be(&m1) {
            return None;
        }
        Some(hex::encode(hash(&[&a_bytes, &m1, &key])))
    }
}
