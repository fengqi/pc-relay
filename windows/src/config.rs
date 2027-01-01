use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use windows::core::GUID;

use crate::crypto::fill_random;

pub const BLE_SERVICE_UUID: GUID = GUID::from_u128(0x7C5A0001_9E4B_4F3A_B2D1_8E6F1A2B3C4D);
pub const BLE_WRITE_CHAR_UUID: GUID = GUID::from_u128(0x7C5A0002_9E4B_4F3A_B2D1_8E6F1A2B3C4D);
pub const BLE_STATUS_CHAR_UUID: GUID = GUID::from_u128(0x7C5A0003_9E4B_4F3A_B2D1_8E6F1A2B3C4D);

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub channel_id: String,
    pub e2ee_key_base64_url: String,
    pub relay_url: String,
    pub relay_token: String,
    pub device_name: String,
    pub ble_enabled: bool,
    pub relay_enabled: bool,
    #[serde(default = "default_true")]
    pub pause_when_locked: bool,
}

impl AppConfig {
    pub fn generate_default() -> Self {
        let mut channel_bytes = [0u8; 16];
        let mut key_bytes = [0u8; 32];
        let _ = fill_random(&mut channel_bytes);
        let _ = fill_random(&mut key_bytes);

        let host = std::env::var("COMPUTERNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "WindowsPC".to_string());

        Self {
            channel_id: hex_lower(&channel_bytes),
            e2ee_key_base64_url: URL_SAFE_NO_PAD.encode(key_bytes),
            relay_url: String::new(),
            relay_token: String::new(),
            device_name: host,
            ble_enabled: true,
            relay_enabled: true,
            pause_when_locked: true,
        }
    }

    pub fn regenerate_credentials(&mut self) {
        let mut channel_bytes = [0u8; 16];
        let mut key_bytes = [0u8; 32];
        let _ = fill_random(&mut channel_bytes);
        let _ = fill_random(&mut key_bytes);
        self.channel_id = hex_lower(&channel_bytes);
        self.e2ee_key_base64_url = URL_SAFE_NO_PAD.encode(key_bytes);
    }

    pub fn e2ee_key_bytes(&self) -> Option<[u8; 32]> {
        let decoded = decode_base64url(&self.e2ee_key_base64_url)?;
        if decoded.len() != 32 {
            return None;
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&decoded);
        Some(key)
    }

    pub fn build_pairing_uri(&self) -> String {
        let mut parts = vec![
            format!("channel={}", percent_encode(&self.channel_id)),
            format!("key={}", percent_encode(&self.e2ee_key_base64_url)),
        ];
        let relay = self.relay_url.trim();
        if !relay.is_empty() {
            parts.push(format!("relay={}", percent_encode(relay)));
        }
        let token = self.relay_token.trim();
        if !token.is_empty() {
            parts.push(format!("token={}", percent_encode(token)));
        }
        format!("pcrelay://v1?{}", parts.join("&"))
    }

    pub fn apply_pairing_uri(&mut self, raw: &str) -> bool {
        let trimmed = raw.trim();
        let Some(query) = trimmed
            .strip_prefix("pcrelay://v1?")
            .or_else(|| trimmed.strip_prefix("PCRELAY://v1?"))
        else {
            return false;
        };

        let mut channel = String::new();
        let mut key = String::new();
        let mut relay = String::new();
        let mut token = String::new();

        for pair in query.split('&') {
            let Some((k, v)) = pair.split_once('=') else {
                continue;
            };
            let val = percent_decode(v);
            match k {
                "channel" => channel = val.trim().to_string(),
                "key" => key = val.trim().to_string(),
                "relay" => relay = val.trim().to_string(),
                "token" => token = val.trim().to_string(),
                _ => {}
            }
        }

        let Some(key_bytes) = decode_base64url(&key) else {
            return false;
        };
        if channel.len() < 16 || key_bytes.len() != 32 {
            return false;
        }

        self.channel_id = channel;
        self.e2ee_key_base64_url = key;
        self.relay_url = relay;
        self.relay_token = token;
        true
    }

    pub fn config_path() -> PathBuf {
        let base = std::env::var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir());
        base.join("PCRelay").join("config.json")
    }

    pub fn load_or_create() -> Self {
        let path = Self::config_path();
        if let Ok(text) = fs::read_to_string(&path)
            && let Ok(cfg) = serde_json::from_str::<AppConfig>(&text)
            && cfg.e2ee_key_bytes().is_some()
            && cfg.channel_id.len() >= 16
        {
            return cfg;
        }
        let fresh = Self::generate_default();
        fresh.save();
        fresh
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}

fn decode_base64url(input: &str) -> Option<Vec<u8>> {
    let trimmed = input.trim().trim_end_matches('=');
    if trimmed.is_empty() {
        return None;
    }
    URL_SAFE_NO_PAD.decode(trimmed).ok()
}

pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
