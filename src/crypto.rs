use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256};

pub const CHAT_SALT: &str = "8roespiemlasToUmiuglEhOaMiaSWlesplUcOAniupr2esPOeBRiudOEphiutOuJ";

const PASSWORD_MAGIC_1: &str = "[!~esTo0}";
const PASSWORD_MAGIC_2: &str = "taquzaph_?98phab&junaj=z=kuChusu";

pub fn md5_hex(data: impl AsRef<[u8]>) -> String {
    hex::encode(Md5::digest(data.as_ref()))
}

pub fn sha1_hex(data: impl AsRef<[u8]>) -> String {
    hex::encode(Sha1::digest(data.as_ref()))
}

pub fn sha256_hex(data: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(data.as_ref()))
}

pub fn random_bytes(count: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; count];
    rand::fill(&mut bytes[..]);
    bytes
}

pub fn random_hex(byte_count: usize) -> String {
    hex::encode(random_bytes(byte_count))
}

pub fn new_cookie() -> String {
    uuid::Uuid::now_v7().hyphenated().to_string()
}

// SrpAuth `0x1807BA6A0`
pub fn srp_password_hash(password_md5_hex: &str, salt2: &str) -> String {
    let inner = md5_hex(format!("{password_md5_hex}{salt2}{PASSWORD_MAGIC_1}"));
    sha256_hex(format!("{inner}{PASSWORD_MAGIC_2}"))
}

// CopyLoginToChatManager `0x1806E01C0`
pub fn chat_auth_hash(account_id: i32, ip: &str, cookie: &str) -> String {
    sha1_hex(format!("{account_id}{ip}{cookie}{CHAT_SALT}"))
}

pub fn name_id(name: &str) -> i32 {
    let digest = Md5::digest(name.as_bytes());
    let folded = digest
        .chunks_exact(4)
        .map(|word| i32::from_le_bytes([word[0], word[1], word[2], word[3]]))
        .fold(0i32, |acc, word| acc ^ word);
    folded.checked_abs().unwrap_or(i32::MAX)
}
