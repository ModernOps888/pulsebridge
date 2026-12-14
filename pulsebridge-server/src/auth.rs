use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use axum::http::HeaderMap;
use parking_lot::RwLock;
use qrcode::render::unicode;
use qrcode::QrCode;
use uuid::Uuid;

const TOKEN_TTL: Duration = Duration::from_secs(24 * 60 * 60); // 24 hours
const MAX_ACTIVE_TOKENS: usize = 64;
const LOCKOUT_DURATION: Duration = Duration::from_secs(300); // 5 minutes
const MAX_FAILED_ATTEMPTS: u32 = 5;

#[derive(Clone)]
pub struct AuthManager {
    pin: String,
    secret_token: String,
    authorized_tokens: Arc<RwLock<HashMap<String, Instant>>>,
    failed_attempts: Arc<RwLock<HashMap<String, (u32, Instant)>>>,
    ws_failed_attempts: Arc<RwLock<HashMap<String, (u32, Instant)>>>,
    lan_ip: String,
    port: u16,
    tunnel_url: Arc<RwLock<Option<String>>>,
}

fn token_file_path() -> PathBuf {
    std::env::temp_dir().join("pulsebridge_tokens.json")
}

/// Extracts the physical TCP peer IP, honoring forwarded headers only when the peer is loopback.
pub fn extract_client_ip(addr: SocketAddr, headers: &HeaderMap) -> String {
    if addr.ip().is_loopback() {
        headers
            .get("cf-connecting-ip")
            .or_else(|| headers.get("x-forwarded-for"))
            .and_then(|h| h.to_str().ok())
            .and_then(|s| s.split(',').next())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| addr.ip().to_string())
    } else {
        addr.ip().to_string()
    }
}

fn restrict_token_file_permissions(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if let Ok(user) = std::env::var("USERNAME") {
            let trimmed = user.trim();
            if !trimmed.is_empty() {
                let grant = format!("{trimmed}:(R,W)");
                let _ = std::process::Command::new("icacls")
                    .arg(path)
                    .args(["/inheritance:r", "/grant:r", &grant])
                    .creation_flags(CREATE_NO_WINDOW)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
        }
    }
}

fn save_persisted_tokens(tokens: &HashMap<String, Instant>) {
    if cfg!(test) {
        return;
    }
    let path = token_file_path();
    let now = Instant::now();
    let active: Vec<&String> = tokens
        .iter()
        .filter(|(_, exp)| **exp > now)
        .map(|(tok, _)| tok)
        .collect();
    if let Ok(json) = serde_json::to_string(&active) {
        let is_new = !path.exists();
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&path)
            {
                let _ = f.write_all(json.as_bytes());
            }
        }
        #[cfg(not(unix))]
        {
            if std::fs::write(&path, json).is_ok() && is_new {
                restrict_token_file_permissions(&path);
            } else if is_new {
                restrict_token_file_permissions(&path);
            } else {
                restrict_token_file_permissions(&path);
            }
        }
    }
}

pub fn cleanup_persisted_tokens() {
    if cfg!(test) {
        return;
    }
    let path = token_file_path();
    let _ = std::fs::remove_file(path);
}

#[allow(dead_code)]
impl AuthManager {
    pub fn new(port: u16, custom_pin: Option<String>, tunnel_url: Option<String>) -> Self {
        let pin = match custom_pin {
            Some(p) if p.len() >= 4 => p,
            _ => {
                let random_u32 = (Uuid::new_v4().as_u128() % 900_000 + 100_000) as u32;
                format!("{:06}", random_u32)
            }
        };

        let secret_token = Uuid::new_v4().to_string();
        let lan_ip = local_ip_address::local_ip()
            .map(|ip| ip.to_string())
            .unwrap_or_else(|_| "127.0.0.1".to_string());

        // Single-session cleanup: start with a clean in-memory map for this server instance
        // instead of inheriting stale tokens from previous sessions.
        let mut auth_tokens = HashMap::new();
        auth_tokens.insert(secret_token.clone(), Instant::now() + TOKEN_TTL);
        save_persisted_tokens(&auth_tokens);

        Self {
            pin,
            secret_token,
            authorized_tokens: Arc::new(RwLock::new(auth_tokens)),
            failed_attempts: Arc::new(RwLock::new(HashMap::new())),
            ws_failed_attempts: Arc::new(RwLock::new(HashMap::new())),
            lan_ip,
            port,
            tunnel_url: Arc::new(RwLock::new(tunnel_url)),
        }
    }

    pub fn get_pin(&self) -> &str {
        &self.pin
    }

    pub fn get_lan_ip(&self) -> &str {
        &self.lan_ip
    }

    pub fn get_port(&self) -> u16 {
        self.port
    }

    pub fn set_tunnel_url(&self, url: String) {
        *self.tunnel_url.write() = Some(url);
    }

    pub fn get_tunnel_url(&self) -> Option<String> {
        self.tunnel_url.read().clone()
    }

    pub fn get_wifi_pairing_url(&self) -> String {
        format!("http://{}:{}/?pin={}&token={}", self.lan_ip, self.port, self.pin, self.secret_token)
    }

    pub fn get_tunnel_pairing_url(&self) -> Option<String> {
        self.tunnel_url.read().as_ref().map(|url| {
            let base = url.trim_end_matches('/');
            format!("{}/?pin={}&token={}", base, self.pin, self.secret_token)
        })
    }

    pub fn get_pairing_url(&self) -> String {
        if let Some(tunnel_url) = self.get_tunnel_pairing_url() {
            tunnel_url
        } else {
            self.get_wifi_pairing_url()
        }
    }

    pub fn print_startup_banner(&self) {
        let wifi_url = self.get_wifi_pairing_url();
        println!("============================================================");
        println!("           PULSEBRIDGE - UNIVERSAL AI IDE COMPANION          ");
        println!("============================================================");
        println!("  Access PIN:    {}", self.pin);
        println!("  Localhost:     http://localhost:{}", self.port);
        println!("  Wi-Fi LAN IP:  http://{}:{}", self.lan_ip, self.port);
        if let Some(ref tunnel) = *self.tunnel_url.read() {
            println!("  4G Tunnel URL: {}", tunnel);
        }
        println!("============================================================");
        println!("  [1] 📶 WI-FI PAIRING (Same Local Network / Wi-Fi):");
        println!("      URL: {}", wifi_url);
        if let Ok(code) = QrCode::new(wifi_url.as_bytes()) {
            let qr_string = code.render::<unicode::Dense1x2>()
                .dark_color(unicode::Dense1x2::Light)
                .light_color(unicode::Dense1x2::Dark)
                .build();
            println!("{}", qr_string);
        }

        if let Some(tunnel_pairing) = self.get_tunnel_pairing_url() {
            println!("------------------------------------------------------------");
            println!("  [2] 🌐 4G / WAN CELLULAR PAIRING (Outside Wi-Fi / Worldwide):");
            println!("      URL: {}", tunnel_pairing);
            if let Ok(code) = QrCode::new(tunnel_pairing.as_bytes()) {
                let qr_string = code.render::<unicode::Dense1x2>()
                    .dark_color(unicode::Dense1x2::Light)
                    .light_color(unicode::Dense1x2::Dark)
                    .build();
                println!("{}", qr_string);
            }
        }
        println!("============================================================\n");
    }

    pub fn verify_pin_and_issue_token(&self, client_ip: &str, entered_pin: &str) -> Result<String, String> {
        let now = Instant::now();

        // 1. Check brute force status for this client IP
        {
            let mut attempts = self.failed_attempts.write();
            if attempts.len() > 100 {
                attempts.retain(|_, (_, last_time)| now.duration_since(*last_time) < LOCKOUT_DURATION);
            }
            if let Some((count, last_time)) = attempts.get(client_ip) {
                if *count >= MAX_FAILED_ATTEMPTS {
                    if now.duration_since(*last_time) < LOCKOUT_DURATION {
                        let remaining = (LOCKOUT_DURATION - now.duration_since(*last_time)).as_secs();
                        return Err(format!("Too many failed PIN attempts. Locked out for {remaining}s"));
                    } else {
                        // Lockout expired, reset counter
                        attempts.remove(client_ip);
                    }
                }
            }
        }

        // 2. Constant-time comparison to prevent timing attacks
        let is_valid = constant_time_compare(entered_pin.trim().as_bytes(), self.pin.as_bytes());

        if is_valid {
            // Reset failed counter
            self.failed_attempts.write().remove(client_ip);
            let new_token = Uuid::new_v4().to_string();
            let snapshot = {
                let mut tokens = self.authorized_tokens.write();
                tokens.retain(|_, exp| *exp > now);
                if tokens.len() >= MAX_ACTIVE_TOKENS {
                    // Evict oldest non-primary token if cap reached
                    if let Some(oldest_key) = tokens
                        .iter()
                        .filter(|(k, _)| *k != &self.secret_token)
                        .min_by_key(|(_, exp)| *exp)
                        .map(|(k, _)| k.clone())
                    {
                        tokens.remove(&oldest_key);
                    }
                }
                tokens.insert(new_token.clone(), now + TOKEN_TTL);
                tokens.clone()
            };
            save_persisted_tokens(&snapshot);
            Ok(new_token)
        } else {
            // Increment failed attempts
            let mut attempts = self.failed_attempts.write();
            let entry = attempts.entry(client_ip.to_string()).or_insert((0, now));
            entry.0 += 1;
            entry.1 = now;
            let remaining_tries = MAX_FAILED_ATTEMPTS.saturating_sub(entry.0);
            if remaining_tries == 0 {
                Err("Maximum PIN attempts exceeded. Client locked out for 5 minutes.".to_string())
            } else {
                Err(format!("Invalid PIN code. {remaining_tries} attempts remaining."))
            }
        }
    }

    pub fn verify_ws_token(&self, client_ip: &str, token: &str) -> Result<(), String> {
        let now = Instant::now();
        {
            let mut attempts = self.ws_failed_attempts.write();
            if attempts.len() > 100 {
                attempts.retain(|_, (_, last_time)| now.duration_since(*last_time) < LOCKOUT_DURATION);
            }
            if let Some((count, last_time)) = attempts.get(client_ip) {
                if *count >= MAX_FAILED_ATTEMPTS {
                    if now.duration_since(*last_time) < LOCKOUT_DURATION {
                        let remaining = (LOCKOUT_DURATION - now.duration_since(*last_time)).as_secs();
                        return Err(format!("Too many failed WebSocket auth attempts. Locked out for {remaining}s"));
                    } else {
                        attempts.remove(client_ip);
                    }
                }
            }
        }

        if self.is_token_valid(token) {
            self.ws_failed_attempts.write().remove(client_ip);
            Ok(())
        } else {
            let mut attempts = self.ws_failed_attempts.write();
            let entry = attempts.entry(client_ip.to_string()).or_insert((0, now));
            entry.0 += 1;
            entry.1 = now;
            let remaining_tries = MAX_FAILED_ATTEMPTS.saturating_sub(entry.0);
            if remaining_tries == 0 {
                Err("Maximum WebSocket auth attempts exceeded. Client locked out for 5 minutes.".to_string())
            } else {
                Err(format!("Invalid authentication token ({remaining_tries} attempts remaining)"))
            }
        }
    }

    pub fn is_token_valid(&self, token: &str) -> bool {
        if token.is_empty() {
            return false;
        }
        let now = Instant::now();
        let tokens = self.authorized_tokens.read();
        match tokens.get(token) {
            Some(exp) => *exp > now,
            None => false,
        }
    }

    pub fn get_qr_svg(&self, mode: Option<&str>) -> Result<String, String> {
        let pairing_url = match mode {
            Some("wifi") | Some("lan") => self.get_wifi_pairing_url(),
            Some("wan") | Some("4g") | Some("cellular") => self.get_tunnel_pairing_url().unwrap_or_else(|| self.get_wifi_pairing_url()),
            _ => self.get_pairing_url(),
        };
        let code = QrCode::new(pairing_url.as_bytes()).map_err(|e| e.to_string())?;
        let svg = code.render::<qrcode::render::svg::Color>()
            .min_dimensions(200, 200)
            .build();
        Ok(svg)
    }
}

// Constant-time slice comparison
fn constant_time_compare(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (byte_a, byte_b) in a.iter().zip(b.iter()) {
        diff |= byte_a ^ byte_b;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_constant_time_compare_logic() {
        assert!(constant_time_compare(b"123456", b"123456"));
        assert!(!constant_time_compare(b"123456", b"123457"));
        assert!(!constant_time_compare(b"123456", b"023456"));
        assert!(!constant_time_compare(b"12345", b"123456"));
        assert!(!constant_time_compare(b"", b"123456"));
        assert!(constant_time_compare(b"", b""));
    }

    #[test]
    fn test_rate_limiter_lockout_enforcement() {
        let auth = AuthManager::new(8080, Some("998877".to_string()), None);
        let client_ip = "198.51.100.42";

        // Attempts 1 to 4 should report remaining attempts
        for attempt in 1..=4 {
            let res = auth.verify_pin_and_issue_token(client_ip, "000000");
            assert!(res.is_err());
            let err_msg = res.unwrap_err();
            let expected_remaining = 5 - attempt;
            assert!(
                err_msg.contains(&format!("{expected_remaining} attempts remaining")),
                "Attempt {attempt} expected {expected_remaining} remaining, got: {err_msg}"
            );
        }

        // Attempt 5 triggers the 5-minute lockout
        let res5 = auth.verify_pin_and_issue_token(client_ip, "000000");
        assert!(res5.is_err());
        assert!(res5.unwrap_err().contains("Client locked out for 5 minutes"));

        // Subsequent attempt (even with CORRECT PIN) should be locked out!
        let locked_res = auth.verify_pin_and_issue_token(client_ip, "998877");
        assert!(locked_res.is_err());
        assert!(locked_res.unwrap_err().contains("Too many failed PIN attempts. Locked out for"));

        // A different IP address should NOT be affected
        let other_ip = "198.51.100.99";
        let valid_res = auth.verify_pin_and_issue_token(other_ip, "998877");
        assert!(valid_res.is_ok());
        let token = valid_res.unwrap();
        assert!(auth.is_token_valid(&token));
        assert!(!auth.is_token_valid("fake-token"));
        assert!(!auth.is_token_valid(""));
    }

    #[test]
    fn test_ws_rate_limiter_lockout_enforcement() {
        let auth = AuthManager::new(8080, Some("998877".to_string()), None);
        let attacker_ip = "203.0.113.77";

        for attempt in 1..=4 {
            let res = auth.verify_ws_token(attacker_ip, "invalid-ws-token");
            assert!(res.is_err());
            let msg = res.unwrap_err();
            let expected = 5 - attempt;
            assert!(msg.contains(&format!("{expected} attempts remaining")), "Got: {msg}");
        }

        let res5 = auth.verify_ws_token(attacker_ip, "invalid-ws-token");
        assert!(res5.is_err());
        assert!(res5.unwrap_err().contains("locked out for 5 minutes"));

        // Even a valid token is blocked for the locked-out IP
        let valid_tok = auth.verify_pin_and_issue_token("203.0.113.88", "998877").unwrap();
        let locked = auth.verify_ws_token(attacker_ip, &valid_tok);
        assert!(locked.is_err());
        assert!(locked.unwrap_err().contains("Locked out for"));

        // Other IP still succeeds
        assert!(auth.verify_ws_token("203.0.113.88", &valid_tok).is_ok());
    }
}

