//! Signs release artifacts for the DBM updaters.
//!
//!   DBM_UPDATE_SIGNING_KEY=… DBM_UPDATE_SIGNING_KEY_PASSWORD=… dbm-sign FILE...
//!   dbm-sign --mldsa-public-key SEED_FILE
//!   dbm-sign --sign-mldsa SEED_FILE FILE...
//!
//! Writes `FILE.sig` next to each file: base64 of a minisign signature, the
//! format `crates/dbm-update` verifies and the one `tauri signer sign`
//! produced, so installed Tauri builds accept these files as updates too. The
//! key is the release updater key: base64 of an encrypted minisign secret key.
//!
//! When `ANYBASE_UPDATE_MLDSA_SEED_FILE` is set (or `--sign-mldsa` is used),
//! also writes `FILE.mldsa65.sig` next to each file: a base64-encoded FIPS 204
//! ML-DSA-65 signature over `anybase-update-mldsa65-v1\n<filename>\n<sha256>\n`.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use aws_lc_rs::signature::{KeyPair as _, ML_DSA_65_SIGNING, PqdsaKeyPair};
use base64::Engine as _;
use sha2::{Digest, Sha256};

const MLDSA_DOMAIN: &str = "anybase-update-mldsa65-v1";
const MLDSA65_SEED_LEN: usize = 32;

fn main() {
    if let Err(error) = run() {
        eprintln!("dbm-sign: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return Err(
            "usage: dbm-sign FILE... | dbm-sign --mldsa-public-key SEED_FILE | dbm-sign --sign-mldsa SEED_FILE FILE..."
                .into(),
        );
    }

    if args[0] == "--mldsa-public-key" {
        if args.len() != 2 {
            return Err("usage: dbm-sign --mldsa-public-key SEED_FILE".into());
        }
        let pair = load_mldsa_key_pair(Path::new(&args[1]))?;
        println!("{}", mldsa_public_key_b64(&pair)?);
        return Ok(());
    }

    if args[0] == "--sign-mldsa" {
        if args.len() < 3 {
            return Err("usage: dbm-sign --sign-mldsa SEED_FILE FILE...".into());
        }
        let pair = load_mldsa_key_pair(Path::new(&args[1]))?;
        verify_expected_mldsa_public_key(&pair)?;
        for file in &args[2..] {
            write_mldsa_sidecar(&pair, Path::new(file))?;
            println!("ML-DSA-65 signed {file}");
        }
        return Ok(());
    }

    let key = std::env::var("DBM_UPDATE_SIGNING_KEY")
        .map_err(|_| "DBM_UPDATE_SIGNING_KEY is not set".to_owned())?;
    let password = std::env::var("DBM_UPDATE_SIGNING_KEY_PASSWORD").unwrap_or_default();
    let secret_key = secret_key(&key, &password)?;

    let mldsa_pair = match std::env::var("ANYBASE_UPDATE_MLDSA_SEED_FILE") {
        Ok(path) if !path.trim().is_empty() => {
            let pair = load_mldsa_key_pair(Path::new(path.trim()))?;
            verify_expected_mldsa_public_key(&pair)?;
            Some(pair)
        }
        _ => None,
    };

    for file in args {
        let path = Path::new(&file);
        let signature = sign(&secret_key, path)?;
        std::fs::write(format!("{file}.sig"), &signature)
            .map_err(|error| format!("couldn't write {file}.sig: {error}"))?;
        if let Some(pair) = &mldsa_pair {
            write_mldsa_sidecar(pair, path)?;
        }
        println!("Signed {file}");
    }
    Ok(())
}

fn secret_key(encoded: &str, password: &str) -> Result<minisign::SecretKey, String> {
    let text = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or("the signing key is not base64 text")?;
    minisign::SecretKeyBox::from_string(&text)
        .and_then(|secret| secret.into_secret_key(Some(password.to_owned())))
        .map_err(|error| format!("couldn't open the signing key: {error}"))
}

/// Base64 of the minisign signature file for `path`.
fn sign(secret_key: &minisign::SecretKey, path: &Path) -> Result<String, String> {
    let name = file_name(path)?;
    let reader = File::open(path)
        .map(BufReader::new)
        .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let trusted = format!("timestamp:{timestamp}\tfile:{name}");
    let signature = minisign::sign(
        None,
        secret_key,
        reader,
        Some(&trusted),
        Some("signature from dbm secret key"),
    )
    .map_err(|error| format!("couldn't sign {}: {error}", path.display()))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(signature.to_string()))
}

fn file_name(path: &Path) -> Result<&str, String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{} has no file name", path.display()))
}

fn load_mldsa_key_pair(seed_path: &Path) -> Result<PqdsaKeyPair, String> {
    let encoded = std::fs::read_to_string(seed_path).map_err(|error| {
        format!(
            "couldn't read ML-DSA-65 seed {}: {error}",
            seed_path.display()
        )
    })?;
    let seed = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|_| "ML-DSA-65 seed is not valid base64".to_owned())?;
    if seed.len() != MLDSA65_SEED_LEN {
        return Err(format!(
            "ML-DSA-65 seed must decode to {MLDSA65_SEED_LEN} bytes (got {})",
            seed.len()
        ));
    }
    PqdsaKeyPair::from_seed(&ML_DSA_65_SIGNING, &seed)
        .map_err(|_| "couldn't construct ML-DSA-65 key pair from seed".to_owned())
}

fn mldsa_public_key_b64(pair: &PqdsaKeyPair) -> Result<String, String> {
    Ok(base64::engine::general_purpose::STANDARD.encode(pair.public_key().as_ref()))
}

fn verify_expected_mldsa_public_key(pair: &PqdsaKeyPair) -> Result<(), String> {
    if let Ok(expected) = std::env::var("ANYBASE_UPDATE_MLDSA_PUBLIC_KEY") {
        let expected = expected.trim();
        if !expected.is_empty() {
            let derived = mldsa_public_key_b64(pair)?;
            if derived != expected {
                return Err(
                    "ANYBASE_UPDATE_MLDSA_SEED_FILE does not match ANYBASE_UPDATE_MLDSA_PUBLIC_KEY"
                        .into(),
                );
            }
        }
    }
    Ok(())
}

fn sha256_hex_file(path: &Path) -> Result<String, String> {
    let mut reader = File::open(path)
        .map(BufReader::new)
        .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let count = reader
            .read(&mut buf)
            .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
        if count == 0 {
            break;
        }
        hasher.update(&buf[..count]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}

fn sign_mldsa(pair: &PqdsaKeyPair, path: &Path) -> Result<String, String> {
    let name = file_name(path)?;
    let digest = sha256_hex_file(path)?;
    let message = format!("{MLDSA_DOMAIN}\n{name}\n{digest}\n");
    let mut sig = vec![0u8; ML_DSA_65_SIGNING.signature_len()];
    let len = pair
        .sign(message.as_bytes(), &mut sig)
        .map_err(|_| format!("couldn't ML-DSA-65 sign {}", path.display()))?;
    sig.truncate(len);
    Ok(base64::engine::general_purpose::STANDARD.encode(sig))
}

fn write_mldsa_sidecar(pair: &PqdsaKeyPair, path: &Path) -> Result<(), String> {
    let signature = sign_mldsa(pair, path)?;
    let sidecar = format!("{}.mldsa65.sig", path.display());
    std::fs::write(&sidecar, signature)
        .map_err(|error| format!("couldn't write {sidecar}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_verify_with_the_updater_check() {
        let minisign::KeyPair { pk, sk } =
            minisign::KeyPair::generate_encrypted_keypair(Some("pw".into())).unwrap();
        let secret_text = sk.to_box(None).unwrap().to_string();
        let encoded = base64::engine::general_purpose::STANDARD.encode(secret_text);
        let secret_key = secret_key(&encoded, "pw").unwrap();

        let dir = std::env::temp_dir().join(format!("dbm-sign-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("artifact.bin");
        std::fs::write(&file, b"release bytes").unwrap();
        let encoded_signature = sign(&secret_key, &file).unwrap();

        let signature_text = String::from_utf8(
            base64::engine::general_purpose::STANDARD
                .decode(encoded_signature)
                .unwrap(),
        )
        .unwrap();
        let public_key =
            minisign_verify::PublicKey::decode(&pk.to_box().unwrap().to_string()).unwrap();
        let signature = minisign_verify::Signature::decode(&signature_text).unwrap();
        public_key
            .verify(b"release bytes", &signature, false)
            .unwrap();
        assert!(
            public_key
                .verify(b"other bytes", &signature, false)
                .is_err()
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn mldsa_signatures_derive_public_key_and_verify() {
        let dir = std::env::temp_dir().join(format!("dbm-sign-mldsa-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let seed = [0x42u8; MLDSA65_SEED_LEN];
        let seed_file = dir.join("mldsa65.seed");
        std::fs::write(
            &seed_file,
            base64::engine::general_purpose::STANDARD.encode(seed),
        )
        .unwrap();

        let pair = load_mldsa_key_pair(&seed_file).unwrap();
        let pub_b64 = mldsa_public_key_b64(&pair).unwrap();
        let pub_bytes = base64::engine::general_purpose::STANDARD
            .decode(&pub_b64)
            .unwrap();
        assert_eq!(pub_bytes.len(), 1952);

        let artifact = dir.join("DBM-Linux-x64");
        std::fs::write(&artifact, b"anybase binary bytes").unwrap();
        write_mldsa_sidecar(&pair, &artifact).unwrap();

        let sig_b64 = std::fs::read_to_string(dir.join("DBM-Linux-x64.mldsa65.sig")).unwrap();
        let sig_bytes = base64::engine::general_purpose::STANDARD
            .decode(sig_b64.trim())
            .unwrap();
        assert_eq!(sig_bytes.len(), 3309);

        let digest = sha256_hex_file(&artifact).unwrap();
        let message = format!("{MLDSA_DOMAIN}\nDBM-Linux-x64\n{digest}\n");
        let verifier = aws_lc_rs::signature::UnparsedPublicKey::new(
            &aws_lc_rs::signature::ML_DSA_65,
            &pub_bytes,
        );
        verifier.verify(message.as_bytes(), &sig_bytes).unwrap();
        assert!(verifier.verify(b"wrong message", &sig_bytes).is_err());

        std::fs::remove_dir_all(dir).ok();
    }
}
