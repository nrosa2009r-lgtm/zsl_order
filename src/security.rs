// SPDX-License-Identifier: MIT
use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use rand::Rng;
use rand_core::OsRng;
use sha3::{Digest, Sha3_256};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;

/// Plik z ziarnem (seed) klucza ML-DSA-65 używanym do podpisywania tokenów API.
/// Format: 64 znaki hex (32 bajty seeda). Plik ma uprawnienia 0600.
pub const PQ_KEY_FILE: &str = "pq.key";

/// Alfabet bez znaków mylonych (0/O, 1/l/I).
pub const SAFE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
const DIGITS: &[u8] = b"23456789";
const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";

/// Hashowanie hasła Argon2id z losową solą.
pub fn hash_password(password: &str) -> Result<String, argon2::password_hash::Error> {
    let salt = SaltString::generate(&mut OsRng);
    Ok(Argon2::default()
        .hash_password(password.as_bytes(), &salt)?
        .to_string())
}

/// Weryfikacja hasła. Argon2 porównuje skróty w czasie stałym.
pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash)
        .map(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

/// Kryptograficznie bezpieczny ciąg znaków z bezpiecznego alfabetu.
pub fn random_string(len: usize) -> String {
    let mut rng = rand::rng();
    (0..len)
        .map(|_| {
            let idx = rng.random_range(0..SAFE_ALPHABET.len());
            SAFE_ALPHABET[idx] as char
        })
        .collect()
}

/// Hasło z gwarancją liter i cyfr, losowo przetasowane.
pub fn random_password(len: usize) -> String {
    let len = len.max(8);
    let mut chars: Vec<char> = random_string(len).chars().collect();
    let mut rng = rand::rng();
    chars[0] = UPPER[rng.random_range(0..UPPER.len())] as char;
    chars[1] = DIGITS[rng.random_range(0..DIGITS.len())] as char;

    // Fisher-Yates, aby pozycje znaków nie były przewidywalne.
    for i in (1..chars.len()).rev() {
        let j = rng.random_range(0..=i);
        chars.swap(i, j);
    }
    chars.into_iter().collect()
}

/// Login w formacie `s-abcdefgh12` itp.
pub fn generate_login(prefix: &str) -> String {
    format!("{}-{}", prefix, random_string(10).to_lowercase())
}

/// Krótki, publiczny identyfikator (bez danych osobowych).
pub fn generate_display_code(prefix: &str) -> String {
    format!("{}-{}", prefix, random_string(5).to_uppercase())
}

/// Kod odbioru zamówienia, np. `K7M2QP`.
pub fn generate_pickup_code(len: usize) -> String {
    let mut rng = rand::rng();
    (0..len)
        .map(|_| {
            let idx = rng.random_range(0..UPPER.len());
            UPPER[idx] as char
        })
        .collect()
}

/// Losowe bajty w postaci hex (używane do tokenów sesji i QR).
pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rng().fill(buf.as_mut_slice());
    hex::encode(buf)
}

/// Sesje (cookie i tokeny API) przechowujemy jako skrót SHA3-256.
/// Wyciek bazy nie ujawnia aktywnych tokenów.
pub fn hash_token(token: &str) -> String {
    let mut hasher = Sha3_256::new();
    hasher.update(token.as_bytes());
    hex::encode(hasher.finalize())
}

/// Wczytuje lub tworzy ziarno (32 bajty / 64 znaki hex) klucza ML-DSA-65.
/// Plik ma uprawnienia `0600` i nie jest wersjonowany.
/// Usunięcie pliku unieważnia wszystkie wydane tokeny API (nowa para kluczy
/// zostanie wygenerowana przy następnym starcie).
pub fn load_or_create_pq_seed(path: &Path) -> Result<[u8; 32], Box<dyn std::error::Error>> {
    match fs::read_to_string(path) {
        Ok(text) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
            }
            let seed_hex = text.trim();
            if seed_hex.len() != 64 || !seed_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!(
                    "Plik {} nie zawiera poprawnego ziarna klucza ML-DSA (wymagane 64 znaki hex).",
                    path.display()
                )
                .into());
            }
            let bytes = hex::decode(seed_hex)
                .map_err(|_| format!("Plik {} zawiera nieprawidłowy hex.", path.display()))?;
            let mut seed = [0u8; 32];
            seed.copy_from_slice(&bytes);
            Ok(seed)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let mut seed = [0u8; 32];
            rand::rng().fill(seed.as_mut_slice());
            let seed_hex = hex::encode(seed);

            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(path) {
                Ok(mut file) => {
                    file.write_all(seed_hex.as_bytes())?;
                    file.write_all(b"\n")?;
                    file.sync_all()?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
                    }
                    Ok(seed)
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    let text = fs::read_to_string(path)?;
                    let seed_hex = text.trim();
                    if seed_hex.len() != 64 || !seed_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err(format!(
                            "Plik {} nie zawiera poprawnego ziarna klucza ML-DSA.",
                            path.display()
                        )
                        .into());
                    }
                    let bytes = hex::decode(seed_hex)?;
                    let mut seed = [0u8; 32];
                    seed.copy_from_slice(&bytes);
                    Ok(seed)
                }
                Err(error) => Err(error.into()),
            }
        }
        Err(error) => Err(error.into()),
    }
}

/// Porównanie w czasie stałym dla tokenów CSRF.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hash_roundtrip() {
        let hash = hash_password("PrzykladoweHaslo123").unwrap();
        assert!(verify_password("PrzykladoweHaslo123", &hash));
        assert!(!verify_password("ZleHaslo123", &hash));
    }

    #[test]
    fn generated_password_has_letter_and_digit() {
        for _ in 0..50 {
            let pass = random_password(14);
            assert_eq!(pass.chars().count(), 14);
            assert!(pass.chars().any(|c| c.is_ascii_alphabetic()));
            assert!(pass.chars().any(|c| c.is_ascii_digit()));
        }
    }

    #[test]
    fn tokens_are_random_and_hashable() {
        let a = random_hex(32);
        let b = random_hex(32);
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert_eq!(hash_token(&a), hash_token(&a));
        assert_ne!(hash_token(&a), hash_token(&b));
    }

    #[test]
    fn constant_time_compare() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }

    #[test]
    fn pq_seed_is_created_and_reused() {
        let path = std::env::temp_dir().join(format!("zsl-order-pq-test-{}.key", random_hex(8)));
        let first = load_or_create_pq_seed(&path).expect("tworzenie seeda");
        let second = load_or_create_pq_seed(&path).expect("odczyt seeda");
        assert_eq!(first, second);
        assert_eq!(first.len(), 32);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            let third = load_or_create_pq_seed(&path).expect("odczyt seeda 0644");
            assert_eq!(first, third);
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(
                mode, 0o600,
                "istniejący plik musi zostać utwardzony do 0600"
            );
        }

        let _ = fs::remove_file(path);
    }
}
