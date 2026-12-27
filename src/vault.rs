//! Where mailbox passwords live: the desktop keyring on the device, or a
//! small in-memory store in tests and mockups.

use gh0st_app::secret::{Keyring, Lookup};
use std::collections::HashMap;
use std::os::fd::RawFd;

pub const SCHEMA: &str = "cpz-mail";

pub enum Found {
    /// The password bytes.
    Value(Vec<u8>),
    /// The keyring is locked, or the items need an unlock prompt first.
    Locked(Vec<String>),
    Missing,
    /// No keyring answers on this system.
    Absent,
}

impl std::fmt::Debug for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Found::Value(_) => f.write_str("Value(..)"),
            Found::Locked(n) => write!(f, "Locked({})", n.len()),
            Found::Missing => f.write_str("Missing"),
            Found::Absent => f.write_str("Absent"),
        }
    }
}

/// The app's lookups, kept behind a trait so tests can fake the keyring.
pub trait Vault {
    fn lookup(&mut self, email: &str) -> Found;
    fn store(&mut self, email: &str, secret: &[u8]) -> Result<(), String>;
    fn delete(&mut self, email: &str) -> Result<Option<String>, String>;
    fn unlock(&mut self, items: &[String]) -> Result<Option<String>, String>;
    fn ended(&mut self, prompt: &str) -> Option<bool>;
    fn fd(&self) -> Option<RawFd>;
}

pub struct KeyringVault {
    kr: Keyring,
}

impl KeyringVault {
    pub fn connect() -> KeyringVault {
        KeyringVault {
            kr: Keyring::connect(),
        }
    }

    fn attrs(email: &str) -> [(&'static str, &str); 2] {
        [("service", SCHEMA), ("account", email)]
    }
}

impl Vault for KeyringVault {
    fn lookup(&mut self, email: &str) -> Found {
        let a = Self::attrs(email);
        match self.kr.lookup(&a) {
            Lookup::Found(s) => Found::Value(s.as_bytes().to_vec()),
            Lookup::Locked(items) => Found::Locked(items),
            Lookup::Missing => Found::Missing,
            Lookup::Absent => Found::Absent,
            _ => Found::Absent,
        }
    }

    fn store(&mut self, email: &str, secret: &[u8]) -> Result<(), String> {
        let a = Self::attrs(email);
        let label = format!("cpz-mail: {email}");
        self.kr.store(&label, &a, secret, true)
    }

    fn delete(&mut self, email: &str) -> Result<Option<String>, String> {
        let a = Self::attrs(email);
        let Ok((open, _)) = self.kr.search(&a) else {
            return Ok(None);
        };
        let mut last = None;
        for item in open {
            last = self.kr.delete(&item)?;
        }
        Ok(last)
    }

    fn unlock(&mut self, items: &[String]) -> Result<Option<String>, String> {
        self.kr.unlock(items)
    }

    fn ended(&mut self, prompt: &str) -> Option<bool> {
        self.kr.ended(prompt)
    }

    fn fd(&self) -> Option<RawFd> {
        self.kr.fd()
    }
}

/// An in-memory vault for tests, mockups and hosts without a keyring.
#[derive(Default)]
pub struct MemoryVault {
    items: HashMap<String, Vec<u8>>,
}

impl MemoryVault {
    pub fn new() -> MemoryVault {
        MemoryVault::default()
    }

    pub fn with(mut self, email: &str, secret: &str) -> MemoryVault {
        self.items
            .insert(email.to_string(), secret.as_bytes().to_vec());
        self
    }

    pub fn put(&mut self, email: &str, secret: &str) {
        self.items
            .insert(email.to_string(), secret.as_bytes().to_vec());
    }

    pub fn get(&self, email: &str) -> Option<&str> {
        self.items
            .get(email)
            .and_then(|v| std::str::from_utf8(v).ok())
    }
}

impl Vault for MemoryVault {
    fn lookup(&mut self, email: &str) -> Found {
        match self.items.get(email) {
            Some(v) => Found::Value(v.clone()),
            None => Found::Missing,
        }
    }

    fn store(&mut self, email: &str, secret: &[u8]) -> Result<(), String> {
        if let Some(v) = self.items.get_mut(email) {
            v.fill(0);
            *v = secret.to_vec();
        } else {
            self.items.insert(email.to_string(), secret.to_vec());
        }
        Ok(())
    }

    fn delete(&mut self, email: &str) -> Result<Option<String>, String> {
        if let Some(mut v) = self.items.remove(email) {
            v.fill(0);
        }
        Ok(None)
    }

    fn unlock(&mut self, _items: &[String]) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn ended(&mut self, _prompt: &str) -> Option<bool> {
        None
    }

    fn fd(&self) -> Option<RawFd> {
        None
    }
}
