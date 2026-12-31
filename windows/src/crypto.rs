use serde::Deserialize;
use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;
use windows::Win32::Security::Cryptography::{
    BCRYPT_AES_ALGORITHM, BCRYPT_ALG_HANDLE, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO,
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION, BCRYPT_CHAIN_MODE_GCM, BCRYPT_CHAINING_MODE,
    BCRYPT_FLAGS, BCRYPT_KEY_HANDLE, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS,
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptCloseAlgorithmProvider, BCryptDecrypt,
    BCryptDestroyKey, BCryptGenRandom, BCryptGenerateSymmetricKey, BCryptOpenAlgorithmProvider,
    BCryptSetProperty,
};

const PROTOCOL_VERSION: u8 = 0x01;
const NONCE_SIZE: usize = 12;
const TAG_SIZE: usize = 16;
const MIN_ENVELOPE_LEN: usize = 1 + NONCE_SIZE + TAG_SIZE;

#[derive(Debug, Clone, Deserialize)]
pub struct NotificationPayload {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
}

/// Fills `buf` with cryptographically secure random bytes via Windows CNG.
pub fn fill_random(buf: &mut [u8]) -> bool {
    unsafe { BCryptGenRandom(None, buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG).is_ok() }
}

/// Decrypts `[version(1) || nonce(12) || ciphertext || tag(16)]` using Windows CNG AES-256-GCM.
pub fn decrypt_envelope(envelope: &[u8], key: &[u8; 32]) -> Option<NotificationPayload> {
    if envelope.len() < MIN_ENVELOPE_LEN || envelope[0] != PROTOCOL_VERSION {
        return None;
    }

    let mut nonce = [0u8; NONCE_SIZE];
    nonce.copy_from_slice(&envelope[1..1 + NONCE_SIZE]);

    let ct_len = envelope.len() - MIN_ENVELOPE_LEN;
    let ciphertext = &envelope[1 + NONCE_SIZE..1 + NONCE_SIZE + ct_len];

    let mut tag = [0u8; TAG_SIZE];
    tag.copy_from_slice(&envelope[envelope.len() - TAG_SIZE..]);

    let plaintext = cng_aes_gcm_decrypt(key, &nonce, ciphertext, &mut tag).ok()?;
    serde_json::from_slice::<NotificationPayload>(&plaintext).ok()
}

fn cng_aes_gcm_decrypt(
    key: &[u8; 32],
    nonce: &[u8; NONCE_SIZE],
    ciphertext: &[u8],
    tag: &mut [u8; TAG_SIZE],
) -> windows::core::Result<Vec<u8>> {
    struct AlgGuard(BCRYPT_ALG_HANDLE);
    impl Drop for AlgGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = BCryptCloseAlgorithmProvider(self.0, 0);
            }
        }
    }

    struct KeyGuard(BCRYPT_KEY_HANDLE);
    impl Drop for KeyGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = BCryptDestroyKey(self.0);
            }
        }
    }

    unsafe {
        let mut alg_handle = BCRYPT_ALG_HANDLE::default();
        BCryptOpenAlgorithmProvider(
            &mut alg_handle,
            BCRYPT_AES_ALGORITHM,
            None,
            BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
        )
        .ok()?;
        let _alg = AlgGuard(alg_handle);

        // Set chaining mode to GCM (UTF-16 NUL-terminated bytes from BCRYPT_CHAIN_MODE_GCM).
        let mode_wide = BCRYPT_CHAIN_MODE_GCM.as_wide();
        let mode_bytes = std::slice::from_raw_parts(
            mode_wide.as_ptr() as *const u8,
            (mode_wide.len() + 1) * 2,
        );
        BCryptSetProperty(alg_handle.into(), BCRYPT_CHAINING_MODE, mode_bytes, 0).ok()?;

        let mut key_handle = BCRYPT_KEY_HANDLE::default();
        BCryptGenerateSymmetricKey(alg_handle, &mut key_handle, None, key, 0).ok()?;
        let _key = KeyGuard(key_handle);

        let mut nonce_copy = *nonce;
        let auth_info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
            dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
            pbNonce: nonce_copy.as_mut_ptr(),
            cbNonce: nonce_copy.len() as u32,
            pbTag: tag.as_mut_ptr(),
            cbTag: tag.len() as u32,
            ..Default::default()
        };

        let mut plaintext = vec![0u8; ciphertext.len()];
        let mut out_len = 0u32;
        BCryptDecrypt(
            key_handle,
            Some(ciphertext),
            Some(&auth_info as *const _ as *const std::ffi::c_void),
            None,
            Some(&mut plaintext),
            &mut out_len,
            BCRYPT_FLAGS(0),
        )
        .ok()?;

        plaintext.truncate(out_len as usize);
        Ok(plaintext)
    }
}

pub struct NotificationDeduplicator {
    capacity: usize,
    inner: Mutex<DedupState>,
}

struct DedupState {
    order: VecDeque<String>,
    seen: HashSet<String>,
}

impl NotificationDeduplicator {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            inner: Mutex::new(DedupState {
                order: VecDeque::with_capacity(capacity),
                seen: HashSet::with_capacity(capacity),
            }),
        }
    }

    pub fn should_accept(&self, id: &str) -> bool {
        if id.trim().is_empty() {
            return false;
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.seen.insert(id.to_string()) {
            return false;
        }
        guard.order.push_back(id.to_string());
        while guard.order.len() > self.capacity {
            if let Some(evicted) = guard.order.pop_front() {
                guard.seen.remove(&evicted);
            }
        }
        true
    }
}
