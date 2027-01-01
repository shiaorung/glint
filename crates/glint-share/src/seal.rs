//! The seal on a release: its maker's signature, so an update is taken only from who
//! made this Glint, whatever the place it came from hands out. ECDSA over P-256 and
//! SHA-256, by Windows' own cryptography.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use windows::Win32::Foundation::NTSTATUS;
use windows::Win32::Security::Cryptography::{
    BCRYPT_ECCKEY_BLOB, BCRYPT_ECCPRIVATE_BLOB, BCRYPT_ECCPUBLIC_BLOB,
    BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_ECDSA_PRIVATE_P256_MAGIC, BCRYPT_ECDSA_PUBLIC_P256_MAGIC,
    BCRYPT_FLAGS, BCRYPT_KEY_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptDestroyKey, BCryptExportKey,
    BCryptFinalizeKeyPair, BCryptGenerateKeyPair, BCryptHash, BCryptImportKeyPair, BCryptSignHash,
    BCryptVerifySignature,
};
use windows::core::PCWSTR;

use crate::ShareError;

/// What a seal is checked with: the point's two halves. It is no secret.
pub type PublicKey = [u8; 64];
/// What a seal is made with: the public key, then the secret itself.
pub type SecretKey = [u8; 96];

/// Before the key's own bytes: which curve, and how long its halves are.
const HEAD: usize = size_of::<BCRYPT_ECCKEY_BLOB>();
const HALF: u32 = 32;

fn done(what: &str, status: NTSTATUS) -> Result<(), ShareError> {
    status
        .ok()
        .map_err(|e| ShareError::Windows(format!("{what}: {e}")))
}

/// The SHA-256 of `bytes`.
pub fn sha256(bytes: &[u8]) -> Result<[u8; 32], ShareError> {
    let mut digest = [0u8; 32];
    // SAFETY: the SHA-256 pseudo-handle needs no opening; the input and the
    // 32-byte output are valid slices for the call.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest) };
    done("SHA-256", status).map(|()| digest)
}

/// A key pair, destroyed when dropped.
struct Key(BCRYPT_KEY_HANDLE);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: a key Windows gave, destroyed once.
        let _ = unsafe { BCryptDestroyKey(self.0) };
    }
}

impl Key {
    /// The key whose own bytes are `bytes`, of the sort `kind`.
    fn read(kind: PCWSTR, magic: u32, bytes: &[u8]) -> Result<Self, ShareError> {
        let mut blob = Vec::with_capacity(HEAD + bytes.len());
        blob.extend_from_slice(&magic.to_le_bytes());
        blob.extend_from_slice(&HALF.to_le_bytes());
        blob.extend_from_slice(bytes);
        let mut key = BCRYPT_KEY_HANDLE::default();
        // SAFETY: the P-256 pseudo-handle needs no opening; the blob is a whole one,
        // its head and its halves, and is only read.
        let status = unsafe {
            BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, None, kind, &mut key, &blob, 0)
        };
        done("read the key", status).map(|()| Self(key))
    }
}

/// A new key, from Windows' random numbers.
pub fn new_key() -> Result<SecretKey, ShareError> {
    let mut key = BCRYPT_KEY_HANDLE::default();
    let mut blob = [0u8; HEAD + size_of::<SecretKey>()];
    let mut written = 0u32;
    // SAFETY: the pair is made and finished before it is used, and destroyed by `Key`;
    // the blob has room for the head and the three halves, which is what is written.
    unsafe {
        let made = BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &mut key, 256, 0);
        done("make a key", made)?;
        let key = Key(key);
        done("make a key", BCryptFinalizeKeyPair(key.0, 0))?;
        let exported = BCryptExportKey(
            key.0,
            None,
            BCRYPT_ECCPRIVATE_BLOB,
            Some(&mut blob),
            &mut written,
            0,
        );
        done("read the new key", exported)?;
    }
    let mut out = [0u8; size_of::<SecretKey>()];
    out.copy_from_slice(&blob[HEAD..]);
    Ok(out)
}

/// The seal of `said` by `key`.
pub fn sign(key: &SecretKey, said: &[u8]) -> Result<[u8; 64], ShareError> {
    let digest = sha256(said)?;
    let key = Key::read(BCRYPT_ECCPRIVATE_BLOB, BCRYPT_ECDSA_PRIVATE_P256_MAGIC, key)?;
    let mut seal = [0u8; 64];
    let mut written = 0u32;
    // SAFETY: a live key, a digest of the curve's own length and room for its two halves.
    let status = unsafe {
        BCryptSignHash(
            key.0,
            None,
            &digest,
            Some(&mut seal),
            &mut written,
            BCRYPT_FLAGS(0),
        )
    };
    done("sign", status).map(|()| seal)
}

/// Whether `seal` is that of `said` by the holder of `key`.
pub fn holds(key: &PublicKey, said: &[u8], seal: &[u8]) -> bool {
    let (Ok(digest), Ok(key)) = (
        sha256(said),
        Key::read(BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_PUBLIC_P256_MAGIC, key),
    ) else {
        return false;
    };
    // SAFETY: a live key; the digest and the seal are only read.
    unsafe { BCryptVerifySignature(key.0, None, &digest, seal, BCRYPT_FLAGS(0)) }.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex<const N: usize>(text: &str) -> [u8; N] {
        let text: String = text.split_whitespace().collect();
        std::array::from_fn(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
    }

    #[test]
    fn sha256_matches_the_standard_s_examples() {
        // FIPS 180-2's examples.
        for (said, digest) in [
            (
                &b""[..],
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                b"abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
        ] {
            assert_eq!(sha256(said).expect("hashed"), hex::<32>(digest));
        }
    }

    /// RFC 6979, A.2.5: P-256 with SHA-256, the message "sample".
    #[test]
    fn a_seal_reads_as_the_standard_s_example() {
        let key = hex(
            "60FED4BA255A9D31C961EB74C6356D68C049B8923B61FA6CE669622E60F29FB6
             7903FE1008B8BC99A41AE9E95628BC64F2F1B20C2D7E9F5177A3C294D4462299",
        );
        let seal: [u8; 64] = hex(
            "EFD48B2AACB6A8FD1140DD9CD45E81D69D2C877B56AAF991C34D0EA84EAF3716
             F7CB1C942D657C41D436C7A1B6E29F65F3E900DBB9AFF4064DC4AB2F843ACDA8",
        );
        assert!(holds(&key, b"sample", &seal));
        assert!(!holds(&key, b"simple", &seal));
    }

    #[test]
    fn only_what_was_sealed_by_the_key_holds() {
        let [ours, theirs] = [(); 2].map(|()| new_key().expect("a key"));
        let public = |key: &SecretKey| -> PublicKey { std::array::from_fn(|i| key[i]) };
        let seal = sign(&ours, b"Glint 1.2.3").expect("signed");
        assert!(holds(&public(&ours), b"Glint 1.2.3", &seal));
        assert!(!holds(&public(&theirs), b"Glint 1.2.3", &seal));
        assert!(!holds(&public(&ours), b"Glint 1.2.4", &seal));
        for at in [0, 31, 32, 63] {
            let mut bent = seal;
            bent[at] ^= 1;
            assert!(!holds(&public(&ours), b"Glint 1.2.3", &bent), "byte {at}");
        }
        for short in [&seal[..63], &[]] {
            assert!(!holds(&public(&ours), b"Glint 1.2.3", short));
        }
        assert!(!holds(&[0; 64], b"Glint 1.2.3", &seal), "no point at all");
    }
}
