//! Accounts on disk: server settings only. Passwords stay in the keyring.

use crate::provider::{Preset, Server, Tls};
use gh0st_core::json::{self, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub email: String,
    pub username: String,
    pub provider: String,
    pub provider_name: String,
    pub imap: Server,
    pub smtp: Server,
}

impl Account {
    pub fn from_preset(email: &str, preset: &Preset, username: Option<&str>) -> Account {
        Account {
            email: email.trim().to_string(),
            username: username
                .map(|u| u.trim().to_string())
                .filter(|u| !u.is_empty())
                .unwrap_or_else(|| email.trim().to_string()),
            provider: preset.id.clone(),
            provider_name: preset.name.clone(),
            imap: preset.imap.clone(),
            smtp: preset.smtp.clone(),
        }
    }

    pub fn domain(&self) -> &str {
        self.email.rsplit_once('@').map(|(_, d)| d).unwrap_or("")
    }
}

fn tls_text(t: Tls) -> &'static str {
    match t {
        Tls::Implicit => "tls",
        Tls::StartTls => "starttls",
        Tls::Plain => "none",
    }
}

fn tls_from(s: &str) -> Tls {
    match s {
        "starttls" => Tls::StartTls,
        "none" => Tls::Plain,
        _ => Tls::Implicit,
    }
}

pub fn load(path: &Path) -> Vec<Account> {
    let Ok(text) = fs::read(path) else {
        return Vec::new();
    };
    let Some(v) = json::parse(&text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in v.as_arr() {
        let Some(email) = item.str("email").filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(imap_host) = item.str("imap_host").filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(smtp_host) = item.str("smtp_host").filter(|s| !s.is_empty()) else {
            continue;
        };
        let imap_port = item
            .get("imap_port")
            .and_then(Value::as_int)
            .and_then(|n| u16::try_from(n).ok())
            .filter(|&p| p > 0)
            .unwrap_or(993);
        let smtp_port = item
            .get("smtp_port")
            .and_then(Value::as_int)
            .and_then(|n| u16::try_from(n).ok())
            .filter(|&p| p > 0)
            .unwrap_or(465);
        out.push(Account {
            email: email.to_string(),
            username: item.str("username").unwrap_or(email).to_string(),
            provider: item.str("provider").unwrap_or("other").to_string(),
            provider_name: item.str("provider_name").unwrap_or("Other").to_string(),
            imap: Server::new(
                imap_host,
                imap_port,
                tls_from(item.str("imap_tls").unwrap_or("tls")),
            ),
            smtp: Server::new(
                smtp_host,
                smtp_port,
                tls_from(item.str("smtp_tls").unwrap_or("tls")),
            ),
        });
    }
    out
}

fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn save(path: &Path, accounts: &[Account]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    let mut s = String::from("[\n");
    for (i, a) in accounts.iter().enumerate() {
        s.push_str("  {");
        let fields = [
            ("email", a.email.clone()),
            ("username", a.username.clone()),
            ("provider", a.provider.clone()),
            ("provider_name", a.provider_name.clone()),
            ("imap_host", a.imap.host.clone()),
            ("imap_port", a.imap.port.to_string()),
            ("imap_tls", tls_text(a.imap.tls).to_string()),
            ("smtp_host", a.smtp.host.clone()),
            ("smtp_port", a.smtp.port.to_string()),
            ("smtp_tls", tls_text(a.smtp.tls).to_string()),
        ];
        for (j, (k, v)) in fields.iter().enumerate() {
            if j > 0 {
                s.push_str(", ");
            }
            s.push_str(&quote(k));
            s.push_str(": ");
            if k.ends_with("_port") {
                s.push_str(v);
            } else {
                s.push_str(&quote(v));
            }
        }
        s.push('}');
        if i + 1 < accounts.len() {
            s.push(',');
        }
        s.push('\n');
    }
    s.push_str("]\n");
    fs::write(path, s)?;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_round_trip_through_disk_without_passwords() {
        let dir =
            std::env::temp_dir().join(format!("cpz-mail-account-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("accounts.json");
        let preset = crate::provider::Preset::detect("me@gmail.com");
        let a = Account::from_preset("me@gmail.com", &preset, None);
        save(&path, std::slice::from_ref(&a)).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("password"));
        assert_eq!(load(&path), vec![a]);
        let _ = fs::remove_dir_all(&dir);
    }
}
