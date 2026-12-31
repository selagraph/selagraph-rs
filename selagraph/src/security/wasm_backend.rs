//! The pure-Rust cryptographic backend for the WebAssembly build.
//!
//! The native build delegates Extension 7's primitives to `enprot` (Botan,
//! OpenPGP and the RustCrypto AES-GCM-SIV crate). The WebAssembly build has no
//! native stack, so this module implements the same primitives with pure-Rust
//! crates:
//!
//! - content encryption: AES-256-GCM (`aes-gcm`), AES-256-SIV (`aes-siv`) and
//!   AES-256-GCM-SIV (`aes-gcm-siv`), with the deterministic modes derived the
//!   way `enprot` derives them (HKDF-SHA-256 key and IV keys, HMAC-SHA-256
//!   nonce over the plaintext, SHA3-256 salt of the key name), and the
//!   `compress: zlib` extfield decompressed after decryption (`flate2`);
//! - key derivation: Argon2id (`argon2`), scrypt (`scrypt`) and PBKDF2 with
//!   SHA-256 or SHA-512 (`pbkdf2`), encoded in the same PHC extfield string
//!   as `enprot` (`$argon2$m=65536,p=4,t=3$<base64 salt>`);
//! - content addressing: SHA3-256 (`sha3`);
//! - signatures: ML-DSA-65 (`ml-dsa`), Ed25519 (`ed25519-dalek`) and the
//!   composite Ed25519 + ML-DSA-65 construction.
//!
//! # Key material format (WebAssembly)
//!
//! The native build uses Botan PEM keys. The WebAssembly build reads and
//! writes its own single-line key envelopes, so that keys pass through any
//! text option (`SecurityOptions::keys`, the C ABI's JSON options, the CLI's
//! `--key name=material`) without filesystem or PEM machinery:
//!
//! ```text
//! selagraph-secret-v1:<algorithm>:<base64 payload>
//! selagraph-public-v1:<algorithm>:<base64 payload>
//! ```
//!
//! `<algorithm>` is `ml-dsa` (ML-DSA-65, FIPS 204 level 3) or
//! `composite-ed25519-ml-dsa` (Ed25519 + ML-DSA-65), the signature algorithms
//! Extension 7 admits. The payload bytes are:
//!
//! | algorithm                   | secret payload                       | public payload                         |
//! |-----------------------------|--------------------------------------|----------------------------------------|
//! | `ml-dsa`                    | 32-byte ML-DSA seed                  | 1952-byte encoded verifying key         |
//! | `composite-ed25519-ml-dsa`  | 32-byte Ed25519 seed + 32-byte ML-DSA seed | 32-byte Ed25519 public + 1952-byte ML-DSA public |
//!
//! The public envelope of a secret key is derived deterministically from the
//! secret payload; its SHA3-256 hex digest is the key fingerprint (the signer
//! fingerprint of a chain anchor) and the `security.cert` `sha3-256` hash. A
//! composite signature is the Ed25519 signature and the ML-DSA signature
//! concatenated with 4-byte big-endian length prefixes, in that order — the
//! `enprot` composite encoding.
//!
//! Key material on WebAssembly therefore differs from native PEM material:
//! a key generated for the native build does not parse on WebAssembly and vice
//! versa. Content ciphertexts and the PHC extfields are compatible across
//! targets: deterministic protection with the same passphrase, key name and
//! plaintext yields the same ciphertext on both.

use std::collections::BTreeMap;

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine as _;

use super::crypto_backend::{cipher_name, pbkdf_name, ResolvedKey, SigAlg};
use super::sha3_digest;

const SECRET_PREFIX: &str = "selagraph-secret-v1:";
const PUBLIC_PREFIX: &str = "selagraph-public-v1:";

// ---------------------------------------------------------------------------
// Encodings and hashing
// ---------------------------------------------------------------------------

/// Standard base64 with `=` padding.
pub fn base64_encode(data: &[u8]) -> Result<String, String> {
    Ok(STANDARD.encode(data))
}

/// Standard base64, tolerating absent `=` padding.
pub fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let trimmed = text.trim();
    STANDARD
        .decode(trimmed)
        .or_else(|_| STANDARD_NO_PAD.decode(trimmed.trim_end_matches('=')))
        .map_err(|error| error.to_string())
}

fn sha3_256_bytes(data: &[u8]) -> [u8; 32] {
    let digest = sha3_digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn sha3_512_bytes(data: &[u8]) -> Vec<u8> {
    use sha3::{Digest, Sha3_512};
    let mut hasher = Sha3_512::new();
    hasher.update(data);
    hasher.finalize().to_vec()
}

fn random_bytes(len: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![0u8; len];
    getrandom::fill(&mut out).map_err(|error| format!("randomness is unavailable: {error}"))?;
    Ok(out)
}

// ---------------------------------------------------------------------------
// Key derivation (PHC-encoded, enprot-compatible)
// ---------------------------------------------------------------------------

fn default_params(alg: &str) -> Result<BTreeMap<String, usize>, String> {
    let mut params = BTreeMap::new();
    match alg {
        "argon2" => {
            params.insert("m".to_string(), 65536);
            params.insert("t".to_string(), 3);
            params.insert("p".to_string(), 4);
        }
        "scrypt" => {
            params.insert("ln".to_string(), 15);
            params.insert("r".to_string(), 8);
            params.insert("p".to_string(), 1);
        }
        "pbkdf2-sha256" | "pbkdf2-sha512" => {
            params.insert("i".to_string(), 100_000);
        }
        other => {
            return Err(format!(
                "the key derivation function `{other}` is not admitted"
            ))
        }
    }
    Ok(params)
}

fn format_phc(alg: &str, params: &BTreeMap<String, usize>, salt: &[u8]) -> Result<String, String> {
    let body = params
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join(",");
    Ok(format!("${alg}${body}${}", base64_encode(salt)?))
}

/// The parsed PHC key derivation extfield: the algorithm name, its numeric
/// parameters and the salt.
type PhcParams = (String, BTreeMap<String, usize>, Vec<u8>);

fn parse_phc(text: &str) -> Result<PhcParams, String> {
    let body = text
        .strip_prefix('$')
        .ok_or_else(|| "the pbkdf extfield is not a PHC string".to_string())?;
    let mut parts = body.splitn(3, '$');
    let alg = parts.next().unwrap_or_default();
    if alg.is_empty() {
        return Err("the PHC string names no algorithm".to_string());
    }
    let raw_params = parts.next().unwrap_or_default();
    let raw_salt = parts
        .next()
        .ok_or_else(|| "the PHC string is missing its salt".to_string())?;
    let mut params = BTreeMap::new();
    for entry in raw_params.split(',').filter(|part| !part.is_empty()) {
        let (key, value) = entry
            .split_once('=')
            .ok_or_else(|| format!("the PHC parameter `{entry}` is not key=value"))?;
        let number: usize = value
            .parse()
            .map_err(|_| format!("the PHC parameter `{entry}` is not a number"))?;
        params.insert(key.to_string(), number);
    }
    let salt = base64_decode(raw_salt)?;
    Ok((alg.to_string(), params, salt))
}

fn param(params: &BTreeMap<String, usize>, name: &str) -> Result<usize, String> {
    params
        .get(name)
        .copied()
        .ok_or_else(|| format!("the PHC string is missing the `{name}` parameter"))
}

fn derive_key_with_params(
    alg: &str,
    password: &str,
    salt: &[u8],
    params: &BTreeMap<String, usize>,
    key_len: usize,
) -> Result<Vec<u8>, String> {
    match alg {
        "argon2" => {
            use argon2::{Algorithm, Argon2, Params, Version};
            let memory = u32::try_from(param(params, "m")?)
                .map_err(|_| "the argon2 `m` parameter is out of range".to_string())?;
            let iterations = u32::try_from(param(params, "t")?)
                .map_err(|_| "the argon2 `t` parameter is out of range".to_string())?;
            let parallelism = u32::try_from(param(params, "p")?)
                .map_err(|_| "the argon2 `p` parameter is out of range".to_string())?;
            let derived = Params::new(memory, iterations, parallelism, Some(key_len))
                .map_err(|error| format!("the argon2 parameters are invalid: {error}"))?;
            let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, derived);
            let mut out = vec![0u8; key_len];
            argon
                .hash_password_into(password.as_bytes(), salt, &mut out)
                .map_err(|error| format!("argon2id key derivation failed: {error}"))?;
            Ok(out)
        }
        "scrypt" => {
            let log_n = u8::try_from(param(params, "ln")?)
                .map_err(|_| "the scrypt `ln` parameter is out of range".to_string())?;
            let r = u32::try_from(param(params, "r")?)
                .map_err(|_| "the scrypt `r` parameter is out of range".to_string())?;
            let p = u32::try_from(param(params, "p")?)
                .map_err(|_| "the scrypt `p` parameter is out of range".to_string())?;
            let derived = scrypt::Params::new(log_n, r, p, key_len)
                .map_err(|error| format!("the scrypt parameters are invalid: {error}"))?;
            let mut out = vec![0u8; key_len];
            scrypt::scrypt(password.as_bytes(), salt, &derived, &mut out)
                .map_err(|error| format!("scrypt key derivation failed: {error}"))?;
            Ok(out)
        }
        "pbkdf2-sha256" => {
            let rounds = u32::try_from(param(params, "i")?)
                .map_err(|_| "the pbkdf2 `i` parameter is out of range".to_string())?;
            let mut out = vec![0u8; key_len];
            pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, rounds, &mut out);
            Ok(out)
        }
        "pbkdf2-sha512" => {
            let rounds = u32::try_from(param(params, "i")?)
                .map_err(|_| "the pbkdf2 `i` parameter is out of range".to_string())?;
            let mut out = vec![0u8; key_len];
            pbkdf2::pbkdf2_hmac::<sha2::Sha512>(password.as_bytes(), salt, rounds, &mut out);
            Ok(out)
        }
        other => Err(format!(
            "the key derivation function `{other}` is not admitted"
        )),
    }
}

// ---------------------------------------------------------------------------
// Symmetric helpers
// ---------------------------------------------------------------------------

fn hkdf_sha256(ikm: &[u8], info: &[u8], len: usize) -> Result<Vec<u8>, String> {
    use hkdf::Hkdf;
    use sha2::Sha256;
    let hkdf = Hkdf::<Sha256>::new(None, ikm);
    let mut out = vec![0u8; len];
    hkdf.expand(info, &mut out)
        .map_err(|_| "HKDF expansion failed".to_string())?;
    Ok(out)
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key).map_err(|_| "the HMAC key is invalid".to_string())?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().to_vec())
}

fn cipher_key_len(algorithm: &str) -> Result<usize, String> {
    match algorithm {
        "aes-256-siv" => Ok(64),
        "aes-256-gcm" | "aes-256-gcm-siv" => Ok(32),
        other => Err(format!(
            "the protection algorithm `{other}` is not admitted"
        )),
    }
}

fn aes_gcm_encrypt(key: &[u8], iv: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    use aes_gcm::aead::{Aead, KeyInit};
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(key)
        .map_err(|_| "the AES-256-GCM key is invalid".to_string())?;
    let nonce_bytes: [u8; 12] = iv
        .try_into()
        .map_err(|_| "the AES-256-GCM nonce must be 12 bytes".to_string())?;
    let nonce = aes_gcm::Nonce::from(nonce_bytes);
    cipher
        .encrypt(&nonce, plaintext)
        .map_err(|_| "AES-256-GCM encryption failed".to_string())
}

fn aes_gcm_decrypt(key: &[u8], iv: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    use aes_gcm::aead::{Aead, KeyInit};
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(key)
        .map_err(|_| "the AES-256-GCM key is invalid".to_string())?;
    let nonce_bytes: [u8; 12] = iv
        .try_into()
        .map_err(|_| "the AES-256-GCM nonce must be 12 bytes".to_string())?;
    let nonce = aes_gcm::Nonce::from(nonce_bytes);
    cipher
        .decrypt(&nonce, ciphertext)
        .map_err(|_| "AES-256-GCM decryption failed".to_string())
}

fn aes_gcm_siv_encrypt(key: &[u8], iv: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    use aes_gcm_siv::aead::{Aead, KeyInit, Payload};
    let cipher = aes_gcm_siv::Aes256GcmSiv::new_from_slice(key)
        .map_err(|_| "the AES-256-GCM-SIV key is invalid".to_string())?;
    let nonce: &aes_gcm_siv::Nonce = iv
        .try_into()
        .map_err(|_| "the AES-256-GCM-SIV nonce must be 12 bytes".to_string())?;
    cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext,
                aad: &[],
            },
        )
        .map_err(|_| "AES-256-GCM-SIV encryption failed".to_string())
}

fn aes_gcm_siv_decrypt(key: &[u8], iv: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    use aes_gcm_siv::aead::{Aead, KeyInit, Payload};
    let cipher = aes_gcm_siv::Aes256GcmSiv::new_from_slice(key)
        .map_err(|_| "the AES-256-GCM-SIV key is invalid".to_string())?;
    let nonce: &aes_gcm_siv::Nonce = iv
        .try_into()
        .map_err(|_| "the AES-256-GCM-SIV nonce must be 12 bytes".to_string())?;
    cipher
        .decrypt(
            nonce,
            Payload {
                msg: ciphertext,
                aad: &[],
            },
        )
        .map_err(|_| "AES-256-GCM-SIV decryption failed".to_string())
}

fn aes_siv_encrypt(key: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    use aes_siv::siv::Aes256Siv;
    use aes_siv::KeyInit;
    let mut siv =
        Aes256Siv::new_from_slice(key).map_err(|_| "the AES-256-SIV key is invalid".to_string())?;
    // `enprot` passes its empty associated-data slice to Botan's AES-256/SIV,
    // which treats it as one empty SIV vector (S1 = ""). Omitting the vector
    // (no headers) derives a different synthetic IV, so pass one empty header
    // to stay byte-compatible with the native build.
    let headers: [&[u8]; 1] = [b""];
    siv.encrypt(headers, plaintext)
        .map_err(|_| "AES-256-SIV encryption failed".to_string())
}

fn aes_siv_decrypt(key: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    use aes_siv::siv::Aes256Siv;
    use aes_siv::KeyInit;
    let mut siv =
        Aes256Siv::new_from_slice(key).map_err(|_| "the AES-256-SIV key is invalid".to_string())?;
    let headers: [&[u8]; 1] = [b""];
    siv.decrypt(headers, ciphertext)
        .map_err(|_| "AES-256-SIV decryption failed".to_string())
}

/// Parse the `cipher` extfield written by `enprot`: `<alg>$iv=<base64 iv>`.
fn parse_cipher_extfield(value: &str) -> Result<(String, Vec<u8>), String> {
    let mut parts = value.split('$');
    let alg = parts
        .next()
        .filter(|part| !part.is_empty())
        .ok_or_else(|| "the cipher extfield is empty".to_string())?
        .to_string();
    let mut fields = BTreeMap::new();
    for part in parts {
        let (key, val) = part
            .split_once('=')
            .ok_or_else(|| format!("the cipher extfield segment `{part}` is not key=value"))?;
        fields.insert(key, val);
    }
    let iv = match fields.get("iv") {
        Some(encoded) => base64_decode(encoded)?,
        None => Vec::new(),
    };
    Ok((alg, iv))
}

// ---------------------------------------------------------------------------
// Content encryption
// ---------------------------------------------------------------------------

/// Encrypt bytes with the named algorithm, determinism flag and key material;
/// returns the ciphertext and the extfields (PHC key derivation and cipher
/// nonce) the same way `enprot` records them.
pub fn encrypt_bytes(
    plaintext: &[u8],
    password: &str,
    key_name: &str,
    algorithm: &str,
    deterministic: bool,
    kdf: Option<&str>,
) -> Result<(Vec<u8>, BTreeMap<String, String>), String> {
    let cipher = cipher_name(algorithm, deterministic).ok_or_else(|| {
        format!("the protection algorithm `{algorithm}` is not admitted or cannot be deterministic")
    })?;
    let key_len = cipher_key_len(algorithm)?;
    let pbkdf_alg = pbkdf_name(kdf)?;
    let params = default_params(pbkdf_alg)?;
    let salt = if deterministic {
        sha3_256_bytes(key_name.as_bytes())[..16].to_vec()
    } else {
        random_bytes(16)?
    };
    let master_key = derive_key_with_params(pbkdf_alg, password, &salt, &params, key_len)?;
    let (key, iv) = if cipher.ends_with("-det") {
        let enc_key = hkdf_sha256(&master_key, b"enprot-enc", key_len)?;
        let iv_key = hkdf_sha256(&master_key, b"enprot-iv", 32)?;
        let iv_full = hmac_sha256(&iv_key, plaintext)?;
        (enc_key, iv_full[..12].to_vec())
    } else if algorithm == "aes-256-siv" {
        (master_key, Vec::new())
    } else {
        (master_key, random_bytes(12)?)
    };
    let ciphertext = match algorithm {
        "aes-256-gcm" => aes_gcm_encrypt(&key, &iv, plaintext)?,
        "aes-256-gcm-siv" => aes_gcm_siv_encrypt(&key, &iv, plaintext)?,
        "aes-256-siv" => aes_siv_encrypt(&key, plaintext)?,
        other => {
            return Err(format!(
                "the protection algorithm `{other}` is not admitted"
            ))
        }
    };
    let mut extfields = BTreeMap::new();
    extfields.insert("pbkdf".to_string(), format_phc(pbkdf_alg, &params, &salt)?);
    if !cipher.starts_with("aes-256-siv") {
        extfields.insert(
            "cipher".to_string(),
            format!("{cipher}$iv={}", base64_encode(&iv)?),
        );
    }
    Ok((ciphertext, extfields))
}

/// Decrypt bytes with the key material and the extfields recorded on the
/// protected declaration.
pub fn decrypt_bytes(
    ciphertext: &[u8],
    password: &str,
    extfields: &BTreeMap<String, String>,
) -> Result<Vec<u8>, String> {
    let (cipher_alg, iv) = match extfields.get("cipher") {
        Some(text) => parse_cipher_extfield(text)?,
        None => ("aes-256-siv".to_string(), Vec::new()),
    };
    let base = cipher_alg.trim_end_matches("-det");
    let key_len = cipher_key_len(base)?;
    let master_key = match extfields.get("pbkdf") {
        Some(phc) => {
            let (alg, params, salt) = parse_phc(phc)?;
            derive_key_with_params(&alg, password, &salt, &params, key_len)?
        }
        None => {
            // enprot's legacy fallback: the unsalted SHA3-512 of the password.
            let digest = sha3_512_bytes(password.as_bytes());
            digest[..key_len.min(digest.len())].to_vec()
        }
    };
    let key = if cipher_alg.ends_with("-det") {
        hkdf_sha256(&master_key, b"enprot-enc", key_len)?
    } else {
        master_key
    };
    let plaintext = match base {
        "aes-256-gcm" => aes_gcm_decrypt(&key, &iv, ciphertext)?,
        "aes-256-gcm-siv" => aes_gcm_siv_decrypt(&key, &iv, ciphertext)?,
        "aes-256-siv" => aes_siv_decrypt(&key, ciphertext)?,
        other => return Err(format!("the cipher `{other}` is not admitted")),
    };
    match extfields.get("compress").map(String::as_str) {
        None => Ok(plaintext),
        Some("zlib") => zlib_decompress(&plaintext),
        Some(other) => Err(format!("the compression `{other}` is not admitted")),
    }
}

/// Decompress a payload carrying the `compress: zlib` extfield, the format
/// `enprot` writes when it compresses before encrypting.
fn zlib_decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut decoder = flate2::read::ZlibDecoder::new(data);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|error| format!("the zlib payload could not be decompressed: {error}"))?;
    Ok(out)
}

// ---------------------------------------------------------------------------
// Keys and signatures
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyKind {
    Secret,
    Public,
}

fn parse_envelope(text: &str) -> Result<(KeyKind, SigAlg, Vec<u8>), String> {
    let trimmed = text.trim();
    let (kind, rest) = if let Some(rest) = trimmed.strip_prefix(SECRET_PREFIX) {
        (KeyKind::Secret, rest)
    } else if let Some(rest) = trimmed.strip_prefix(PUBLIC_PREFIX) {
        (KeyKind::Public, rest)
    } else {
        return Err(
            "the key material is not a Selagraph WebAssembly key (expected `selagraph-secret-v1:<algorithm>:<base64>` or `selagraph-public-v1:<algorithm>:<base64>`)"
                .to_string(),
        );
    };
    let (algorithm, payload) = rest
        .split_once(':')
        .ok_or_else(|| "the key envelope names no algorithm".to_string())?;
    let alg = super::crypto_backend::sig_alg(algorithm)
        .ok_or_else(|| format!("the key algorithm `{algorithm}` is not admitted"))?;
    let bytes = base64_decode(payload)?;
    Ok((kind, alg, bytes))
}

fn envelope(kind: KeyKind, alg: SigAlg, payload: &[u8]) -> String {
    let prefix = match kind {
        KeyKind::Secret => SECRET_PREFIX,
        KeyKind::Public => PUBLIC_PREFIX,
    };
    format!(
        "{prefix}{}:{}",
        super::crypto_backend::sig_alg_name(alg),
        STANDARD.encode(payload)
    )
}

fn ml_dsa_seed(bytes: &[u8]) -> Result<ml_dsa::B32, String> {
    if bytes.len() != 32 {
        return Err(format!(
            "the ML-DSA secret key must be a 32-byte seed, got {} bytes",
            bytes.len()
        ));
    }
    ml_dsa::B32::try_from(bytes).map_err(|_| "the ML-DSA seed could not be read".to_string())
}

fn ed25519_seed(bytes: &[u8]) -> Result<[u8; 32], String> {
    bytes.try_into().map_err(|_| {
        format!(
            "the Ed25519 secret key must be 32 bytes, got {} bytes",
            bytes.len()
        )
    })
}

fn ml_dsa_public_key(bytes: &[u8]) -> Result<ml_dsa::VerifyingKey<ml_dsa::MlDsa65>, String> {
    let encoded =
        ml_dsa::EncodedVerifyingKey::<ml_dsa::MlDsa65>::try_from(bytes).map_err(|_| {
            format!(
                "the ML-DSA public key must be 1952 bytes, got {}",
                bytes.len()
            )
        })?;
    Ok(ml_dsa::VerifyingKey::<ml_dsa::MlDsa65>::decode(&encoded))
}

fn ml_dsa_public_bytes(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use ml_dsa::KeyExport;
    let key = ml_dsa_public_key(bytes)?;
    Ok(key.to_bytes().as_slice().to_vec())
}

fn derive_public_bytes(alg: SigAlg, secret: &[u8]) -> Result<Vec<u8>, String> {
    match alg {
        SigAlg::Ed25519 => {
            use ed25519_dalek::SigningKey;
            let seed = ed25519_seed(secret)?;
            Ok(SigningKey::from_bytes(&seed)
                .verifying_key()
                .to_bytes()
                .to_vec())
        }
        SigAlg::MlDsa => {
            use ml_dsa::{KeyExport, Keypair, MlDsa65, SigningKey};
            let seed = ml_dsa_seed(secret)?;
            let signing = SigningKey::<MlDsa65>::from_seed(&seed);
            Ok(signing.verifying_key().to_bytes().as_slice().to_vec())
        }
        SigAlg::CompositeEd25519MlDsa => {
            if secret.len() != 64 {
                return Err(format!(
                    "the composite secret key must be 64 bytes (32-byte Ed25519 seed and 32-byte ML-DSA seed), got {} bytes",
                    secret.len()
                ));
            }
            let mut public = derive_public_bytes(SigAlg::Ed25519, &secret[..32])?;
            public.extend(derive_public_bytes(SigAlg::MlDsa, &secret[32..])?);
            Ok(public)
        }
    }
}

fn sign_ml_dsa(secret: &[u8], message: &[u8]) -> Result<Vec<u8>, String> {
    use ml_dsa::{MlDsa65, Signer, SigningKey};
    let seed = ml_dsa_seed(secret)?;
    let signing = SigningKey::<MlDsa65>::from_seed(&seed);
    let signature: ml_dsa::Signature<MlDsa65> = signing
        .try_sign(message)
        .map_err(|_| "the ML-DSA signature could not be produced".to_string())?;
    Ok(signature.encode().as_slice().to_vec())
}

fn verify_ml_dsa(public: &[u8], message: &[u8], signature: &[u8]) -> Result<bool, String> {
    use ml_dsa::{MlDsa65, Signature, Verifier};
    let key = ml_dsa_public_key(public)?;
    let signature = match Signature::<MlDsa65>::try_from(signature) {
        Ok(signature) => signature,
        Err(_) => return Ok(false),
    };
    Ok(key.verify(message, &signature).is_ok())
}

fn sign_ed25519(secret: &[u8], message: &[u8]) -> Result<Vec<u8>, String> {
    use ed25519_dalek::{Signer, SigningKey};
    let seed = ed25519_seed(secret)?;
    let signing = SigningKey::from_bytes(&seed);
    Ok(signing.sign(message).to_bytes().to_vec())
}

fn verify_ed25519(public: &[u8], message: &[u8], signature: &[u8]) -> Result<bool, String> {
    use ed25519_dalek::{Signature, VerifyingKey};
    let key_bytes: [u8; 32] = public.try_into().map_err(|_| {
        format!(
            "the Ed25519 public key must be 32 bytes, got {} bytes",
            public.len()
        )
    })?;
    let key = VerifyingKey::from_bytes(&key_bytes)
        .map_err(|error| format!("the Ed25519 public key is invalid: {error}"))?;
    let sig_bytes: [u8; 64] = match signature.try_into() {
        Ok(bytes) => bytes,
        Err(_) => return Ok(false),
    };
    let signature = Signature::from_bytes(&sig_bytes);
    Ok(key.verify_strict(message, &signature).is_ok())
}

fn composite_legs(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    if bytes.len() < 4 {
        return None;
    }
    let first_len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let first_start: usize = 4;
    let second_len_start = first_start.checked_add(first_len)?;
    if bytes.len() < second_len_start + 4 {
        return None;
    }
    let first = &bytes[first_start..second_len_start];
    let second_len = u32::from_be_bytes([
        bytes[second_len_start],
        bytes[second_len_start + 1],
        bytes[second_len_start + 2],
        bytes[second_len_start + 3],
    ]) as usize;
    let second_start = second_len_start + 4;
    let second_end = second_start.checked_add(second_len)?;
    if bytes.len() < second_end {
        return None;
    }
    Some((first, &bytes[second_start..second_end]))
}

fn encode_composite_legs(first: &[u8], second: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + first.len() + second.len());
    out.extend_from_slice(&(first.len() as u32).to_be_bytes());
    out.extend_from_slice(first);
    out.extend_from_slice(&(second.len() as u32).to_be_bytes());
    out.extend_from_slice(second);
    out
}

fn composite_public_legs(public: &[u8]) -> Result<(&[u8], &[u8]), String> {
    if public.len() < 32 {
        return Err(format!(
            "the composite public key must be 1984 bytes, got {} bytes",
            public.len()
        ));
    }
    Ok((&public[..32], &public[32..]))
}

/// Resolve key material into its public form and, for a secret key, its
/// private form. Accepts only the documented WebAssembly key envelopes.
pub fn resolve_key_material(alg: SigAlg, material: &str) -> Result<ResolvedKey, String> {
    let (kind, envelope_alg, bytes) = parse_envelope(material)?;
    if envelope_alg != alg {
        return Err(format!(
            "the key material is a `{}` key, not a `{}` key",
            super::crypto_backend::sig_alg_name(envelope_alg),
            super::crypto_backend::sig_alg_name(alg)
        ));
    }
    match kind {
        KeyKind::Secret => {
            let public = derive_public_bytes(alg, &bytes)?;
            Ok(ResolvedKey {
                public: envelope(KeyKind::Public, alg, &public),
                private: Some(material.to_string()),
            })
        }
        KeyKind::Public => {
            let public_bytes = match alg {
                SigAlg::MlDsa => ml_dsa_public_bytes(&bytes)?,
                SigAlg::Ed25519 => {
                    let _: [u8; 32] = bytes.as_slice().try_into().map_err(|_| {
                        format!(
                            "the Ed25519 public key must be 32 bytes, got {} bytes",
                            bytes.len()
                        )
                    })?;
                    bytes.clone()
                }
                SigAlg::CompositeEd25519MlDsa => {
                    let (ed, ml) = composite_public_legs(&bytes)?;
                    let _: [u8; 32] = ed.try_into().map_err(|_| {
                        "the composite Ed25519 public key must be 32 bytes".to_string()
                    })?;
                    let ml = ml_dsa_public_bytes(ml)?;
                    let mut out = ed.to_vec();
                    out.extend(ml);
                    out
                }
            };
            Ok(ResolvedKey {
                public: envelope(KeyKind::Public, alg, &public_bytes),
                private: None,
            })
        }
    }
}

/// The public key envelope of a secret key, used to validate `security.cert`
/// `sha3-256` hashes; `None` when the material is not a WebAssembly secret
/// key (the caller then hashes the material itself, as the native build does
/// for non-PEM material).
pub fn derived_public_key(material: &str) -> Option<String> {
    let (kind, alg, bytes) = parse_envelope(material).ok()?;
    if kind != KeyKind::Secret {
        return None;
    }
    let public = derive_public_bytes(alg, &bytes).ok()?;
    Some(envelope(KeyKind::Public, alg, &public))
}

/// Sign `message` with the secret key envelope.
pub fn sign(alg: SigAlg, private: &str, _public: &str, message: &[u8]) -> Result<Vec<u8>, String> {
    let (kind, envelope_alg, bytes) = parse_envelope(private)?;
    if kind != KeyKind::Secret {
        return Err("signing needs a secret key".to_string());
    }
    if envelope_alg != alg {
        return Err(format!(
            "the signing key is a `{}` key, not a `{}` key",
            super::crypto_backend::sig_alg_name(envelope_alg),
            super::crypto_backend::sig_alg_name(alg)
        ));
    }
    match alg {
        SigAlg::Ed25519 => sign_ed25519(&bytes, message),
        SigAlg::MlDsa => sign_ml_dsa(&bytes, message),
        SigAlg::CompositeEd25519MlDsa => {
            if bytes.len() != 64 {
                return Err(format!(
                    "the composite secret key must be 64 bytes, got {} bytes",
                    bytes.len()
                ));
            }
            let ed = sign_ed25519(&bytes[..32], message)?;
            let ml = sign_ml_dsa(&bytes[32..], message)?;
            Ok(encode_composite_legs(&ed, &ml))
        }
    }
}

/// Verify `signature` over `message` with the public key envelope.
pub fn verify(alg: SigAlg, public: &str, message: &[u8], signature: &[u8]) -> Result<bool, String> {
    let (kind, envelope_alg, bytes) = parse_envelope(public)?;
    if kind != KeyKind::Public {
        return Err("verification needs a public key".to_string());
    }
    if envelope_alg != alg {
        return Err(format!(
            "the verification key is a `{}` key, not a `{}` key",
            super::crypto_backend::sig_alg_name(envelope_alg),
            super::crypto_backend::sig_alg_name(alg)
        ));
    }
    match alg {
        SigAlg::Ed25519 => verify_ed25519(&bytes, message, signature),
        SigAlg::MlDsa => verify_ml_dsa(&bytes, message, signature),
        SigAlg::CompositeEd25519MlDsa => {
            let (ed_public, ml_public) = composite_public_legs(&bytes)?;
            let Some((ed_signature, ml_signature)) = composite_legs(signature) else {
                return Ok(false);
            };
            if !verify_ed25519(ed_public, message, ed_signature)? {
                return Ok(false);
            }
            verify_ml_dsa(ml_public, message, ml_signature)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips_and_tolerates_missing_padding() {
        let encoded = base64_encode(b"selagraph").unwrap();
        assert_eq!(base64_decode(&encoded).unwrap(), b"selagraph");
        let unpadded = encoded.trim_end_matches('=');
        assert_eq!(base64_decode(unpadded).unwrap(), b"selagraph");
    }

    #[test]
    fn deterministic_aes_256_siv_matches_the_native_vector() {
        // Produced by the native enprot backend (`selagraph protect`) for
        // password "pas", key name "alice", algorithm aes-256-siv,
        // deterministic true, on the payload
        // `[{"t":"text","v":"Identical plaintext, identical ciphertext."}]`.
        let payload = br#"[{"t":"text","v":"Identical plaintext, identical ciphertext."}]"#;
        let (ciphertext, extfields) =
            encrypt_bytes(payload, "pas", "alice", "aes-256-siv", true, None).unwrap();
        assert_eq!(
            extfields["pbkdf"],
            "$argon2$m=65536,p=4,t=3$p9zvmu8mIC/OgqfH1mcq+w=="
        );
        assert!(!extfields.contains_key("cipher"));
        assert_eq!(
            base64_encode(&ciphertext).unwrap(),
            "PSFbsKUG0Lr7iRDbzzlZwmfnJeUU8jwOzHlaaJedcdnqU7jD7pBVLWSBjERwhXy+YKAKp7YORjGO8CAIWxK/GkpK7nDmpTIsTN+mSU3trQ=="
        );
        let decrypted = decrypt_bytes(&ciphertext, "pas", &extfields).unwrap();
        assert_eq!(decrypted, payload);
    }

    #[test]
    fn every_content_algorithm_round_trips_and_rejects_tampering() {
        for algorithm in ["aes-256-gcm", "aes-256-siv", "aes-256-gcm-siv"] {
            let (ciphertext, extfields) = encrypt_bytes(
                b"the secret clause",
                "correct horse",
                "alice",
                algorithm,
                false,
                None,
            )
            .unwrap();
            assert_eq!(extfields["pbkdf"].split('$').nth(1), Some("argon2"));
            let decrypted = decrypt_bytes(&ciphertext, "correct horse", &extfields).unwrap();
            assert_eq!(decrypted, b"the secret clause");
            assert!(decrypt_bytes(&ciphertext, "wrong password", &extfields).is_err());
            let mut tampered = ciphertext.clone();
            tampered[0] ^= 1;
            assert!(decrypt_bytes(&tampered, "correct horse", &extfields).is_err());
        }
    }

    #[test]
    fn gcm_siv_deterministic_is_reproducible_and_key_bound() {
        let plaintext = b"deterministic plaintext";
        let (first, first_fields) =
            encrypt_bytes(plaintext, "pw", "alice", "aes-256-gcm-siv", true, None).unwrap();
        let (second, second_fields) =
            encrypt_bytes(plaintext, "pw", "alice", "aes-256-gcm-siv", true, None).unwrap();
        assert_eq!(first, second);
        assert_eq!(first_fields, second_fields);
        assert!(first_fields["cipher"].starts_with("aes-256-gcm-siv-det$iv="));
        let (other, _) =
            encrypt_bytes(plaintext, "pw2", "alice", "aes-256-gcm-siv", true, None).unwrap();
        assert_ne!(first, other);
        assert_eq!(
            decrypt_bytes(&first, "pw", &first_fields).unwrap(),
            plaintext
        );
    }

    #[test]
    fn every_kdf_round_trips_and_scrypt_and_pbkdf_match_their_names() {
        for (alg, id) in [
            ("argon2id", "argon2"),
            ("scrypt", "scrypt"),
            ("pbkdf2", "pbkdf2-sha256"),
            ("pbkdf2-sha512", "pbkdf2-sha512"),
        ] {
            let (ciphertext, extfields) = encrypt_bytes(
                b"kdf payload",
                "secret",
                "alice",
                "aes-256-gcm",
                false,
                Some(alg),
            )
            .unwrap();
            assert_eq!(extfields["pbkdf"].split('$').nth(1), Some(id));
            assert_eq!(
                decrypt_bytes(&ciphertext, "secret", &extfields).unwrap(),
                b"kdf payload"
            );
        }
    }

    #[test]
    fn legacy_unsalted_pbkdf_decrypts_sha3_512_truncation() {
        let ciphertext =
            aes_gcm_encrypt(&sha3_512_bytes(b"pw")[..32], &[7u8; 12], b"legacy").unwrap();
        let mut extfields = BTreeMap::new();
        extfields.insert(
            "cipher".to_string(),
            format!("aes-256-gcm$iv={}", base64_encode(&[7u8; 12]).unwrap()),
        );
        assert_eq!(
            decrypt_bytes(&ciphertext, "pw", &extfields).unwrap(),
            b"legacy"
        );
    }

    #[test]
    fn zlib_compressed_payloads_decompress_after_decryption() {
        use std::io::Write;
        let plaintext = b"a payload that compresses well: a payload that compresses well: a payload that compresses well";
        let mut compressed = Vec::new();
        {
            let mut encoder =
                flate2::write::ZlibEncoder::new(&mut compressed, flate2::Compression::default());
            encoder.write_all(plaintext).unwrap();
            encoder.finish().unwrap();
        }
        assert!(compressed.len() < plaintext.len());
        let (ciphertext, mut extfields) = encrypt_bytes(
            &compressed,
            "pw",
            "alice",
            "aes-256-gcm-siv",
            true,
            Some("pbkdf2"),
        )
        .unwrap();
        extfields.insert("compress".to_string(), "zlib".to_string());
        assert_eq!(
            decrypt_bytes(&ciphertext, "pw", &extfields).unwrap(),
            plaintext
        );
        extfields.insert("compress".to_string(), "brotli".to_string());
        assert!(decrypt_bytes(&ciphertext, "pw", &extfields).is_err());
    }

    fn keypair(alg: SigAlg, secret_payload: &[u8]) -> (String, String) {
        let secret = envelope(KeyKind::Secret, alg, secret_payload);
        let resolved = resolve_key_material(alg, &secret).unwrap();
        assert!(resolved.private.is_some());
        (secret, resolved.public)
    }

    #[test]
    fn ml_dsa_signs_verifies_and_rejects_tampering() {
        let (secret, public) = keypair(SigAlg::MlDsa, &[1u8; 32]);
        let signature = sign(SigAlg::MlDsa, &secret, &public, b"anchor bytes").unwrap();
        assert!(signature.len() > 3000);
        assert!(verify(SigAlg::MlDsa, &public, b"anchor bytes", &signature).unwrap());
        assert!(!verify(SigAlg::MlDsa, &public, b"other bytes", &signature).unwrap());
        let (_, other_public) = keypair(SigAlg::MlDsa, &[2u8; 32]);
        assert!(!verify(SigAlg::MlDsa, &other_public, b"anchor bytes", &signature).unwrap());
    }

    #[test]
    fn ed25519_leg_and_composite_sign_verify_and_reject_tampering() {
        let seed = [3u8; 32];
        let public = derive_public_bytes(SigAlg::Ed25519, &seed).unwrap();
        let signature = sign_ed25519(&seed, b"msg").unwrap();
        assert_eq!(signature.len(), 64);
        assert!(verify_ed25519(&public, b"msg", &signature).unwrap());
        assert!(!verify_ed25519(&public, b"bad", &signature).unwrap());

        let mut composite_secret = [0u8; 64];
        composite_secret[..32].copy_from_slice(&[4u8; 32]);
        composite_secret[32..].copy_from_slice(&[5u8; 32]);
        let (secret, public) = keypair(SigAlg::CompositeEd25519MlDsa, &composite_secret);
        let signature = sign(
            SigAlg::CompositeEd25519MlDsa,
            &secret,
            &public,
            b"composite msg",
        )
        .unwrap();
        assert!(verify(
            SigAlg::CompositeEd25519MlDsa,
            &public,
            b"composite msg",
            &signature
        )
        .unwrap());
        assert!(!verify(
            SigAlg::CompositeEd25519MlDsa,
            &public,
            b"tampered",
            &signature
        )
        .unwrap());
        // Flipping a bit in the Ed25519 leg must fail.
        let mut tampered = signature.clone();
        tampered[4] ^= 1;
        assert!(!verify(
            SigAlg::CompositeEd25519MlDsa,
            &public,
            b"composite msg",
            &tampered
        )
        .unwrap());
    }

    #[test]
    fn secret_key_derivation_matches_the_documented_cert_hash() {
        let secret = envelope(KeyKind::Secret, SigAlg::MlDsa, &[9u8; 32]);
        let public = derived_public_key(&secret).expect("derives the public envelope");
        assert!(public.starts_with(PUBLIC_PREFIX));
        let resolved = resolve_key_material(SigAlg::MlDsa, &secret).unwrap();
        assert_eq!(resolved.public, public);
        assert_eq!(derived_public_key(&public), None);
        let resolved_public = resolve_key_material(SigAlg::MlDsa, &public).unwrap();
        assert_eq!(resolved_public.public, public);
        assert!(resolved_public.private.is_none());
    }

    #[test]
    fn key_envelopes_reject_wrong_algorithm_and_foreign_material() {
        let (_, public) = keypair(SigAlg::MlDsa, &[8u8; 32]);
        assert!(resolve_key_material(SigAlg::CompositeEd25519MlDsa, &public).is_err());
        assert!(resolve_key_material(SigAlg::MlDsa, "a passphrase").is_err());
        let pem = "-----BEGIN PUBLIC KEY-----\nAAAA\n-----END PUBLIC KEY-----\n";
        assert!(resolve_key_material(SigAlg::MlDsa, pem).is_err());
        assert!(derived_public_key(pem).is_none());
    }
}
