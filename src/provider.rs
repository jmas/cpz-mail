//! Mail provider presets: the servers and sign-in notes a user needs for a
//! common mailbox, so the usual providers only ask for an address and an
//! app password.

/// How a connection is protected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tls {
    /// TLS from the first byte: imaps on 993, smtps on 465.
    Implicit,
    /// Plain port upgraded with STARTTLS: imap on 143, smtp on 587.
    StartTls,
    /// No TLS: only for a local test server.
    Plain,
}

impl Tls {
    pub fn label(self) -> &'static str {
        match self {
            Tls::Implicit => "TLS",
            Tls::StartTls => "STARTTLS",
            Tls::Plain => "None",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub tls: Tls,
}

impl Server {
    pub fn new(host: &str, port: u16, tls: Tls) -> Server {
        Server {
            host: host.to_string(),
            port,
            tls,
        }
    }

    /// The curl URL scheme for this server's protocol.
    pub fn scheme(&self, base: &str) -> &'static str {
        match (self.tls, base) {
            (Tls::Implicit, "imap") => "imaps",
            (Tls::Implicit, "smtp") => "smtps",
            (_, "imap") => "imap",
            (_, _) => "smtp",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub domains: &'static [&'static str],
    pub imap_host: &'static str,
    pub imap_port: u16,
    pub imap_tls: Tls,
    pub smtp_host: &'static str,
    pub smtp_port: u16,
    pub smtp_tls: Tls,
    /// One line about signing in, such as where an app password is made.
    pub note: &'static str,
    /// True when sign-in normally needs an app password rather than the
    /// mailbox password.
    pub app_password: bool,
}

pub const PROVIDERS: &[Provider] = &[
    Provider {
        id: "gmail",
        name: "Gmail",
        domains: &["gmail.com", "googlemail.com"],
        imap_host: "imap.gmail.com",
        imap_port: 993,
        imap_tls: Tls::Implicit,
        smtp_host: "smtp.gmail.com",
        smtp_port: 465,
        smtp_tls: Tls::Implicit,
        note: "Turn on 2-Step Verification, then create an app password at https://myaccount.google.com/apppasswords.",
        app_password: true,
    },
    Provider {
        id: "icloud",
        name: "iCloud",
        domains: &["icloud.com", "me.com", "mac.com"],
        imap_host: "imap.mail.me.com",
        imap_port: 993,
        imap_tls: Tls::Implicit,
        smtp_host: "smtp.mail.me.com",
        smtp_port: 587,
        smtp_tls: Tls::StartTls,
        note: "Create an app-specific password at https://account.apple.com, then paste it here.",
        app_password: true,
    },
    Provider {
        id: "outlook",
        name: "Outlook",
        domains: &[
            "outlook.com",
            "hotmail.com",
            "live.com",
            "msn.com",
            "office365.com",
        ],
        imap_host: "outlook.office365.com",
        imap_port: 993,
        imap_tls: Tls::Implicit,
        smtp_host: "smtp.office365.com",
        smtp_port: 587,
        smtp_tls: Tls::StartTls,
        note: "Microsoft accounts require OAuth2. Password sign-in is not supported yet.",
        app_password: false,
    },
    Provider {
        id: "yahoo",
        name: "Yahoo",
        domains: &["yahoo.com", "ymail.com", "rocketmail.com"],
        imap_host: "imap.mail.yahoo.com",
        imap_port: 993,
        imap_tls: Tls::Implicit,
        smtp_host: "smtp.mail.yahoo.com",
        smtp_port: 465,
        smtp_tls: Tls::Implicit,
        note: "Create an app password at https://login.yahoo.com/account/security, then paste it here.",
        app_password: true,
    },
    Provider {
        id: "fastmail",
        name: "Fastmail",
        domains: &["fastmail.com", "fastmail.fm"],
        imap_host: "imap.fastmail.com",
        imap_port: 993,
        imap_tls: Tls::Implicit,
        smtp_host: "smtp.fastmail.com",
        smtp_port: 465,
        smtp_tls: Tls::Implicit,
        note: "Use an app password from Settings > Privacy & Security > App passwords.",
        app_password: true,
    },
    Provider {
        id: "gmx",
        name: "GMX",
        domains: &["gmx.com", "gmx.net", "gmx.de"],
        imap_host: "imap.gmx.com",
        imap_port: 993,
        imap_tls: Tls::Implicit,
        smtp_host: "smtp.gmx.com",
        smtp_port: 465,
        smtp_tls: Tls::Implicit,
        note: "Enable IMAP and POP3 in mailbox settings; use an app password when 2FA is on.",
        app_password: false,
    },
    Provider {
        id: "mailru",
        name: "Mail.ru",
        domains: &["mail.ru", "inbox.ru", "bk.ru", "list.ru"],
        imap_host: "imap.mail.ru",
        imap_port: 993,
        imap_tls: Tls::Implicit,
        smtp_host: "smtp.mail.ru",
        smtp_port: 465,
        smtp_tls: Tls::Implicit,
        note: "Use an app password from account security when two-factor authentication is on.",
        app_password: true,
    },
    Provider {
        id: "ukrnet",
        name: "Ukr.net",
        domains: &["ukr.net"],
        imap_host: "imap.ukr.net",
        imap_port: 993,
        imap_tls: Tls::Implicit,
        smtp_host: "smtp.ukr.net",
        smtp_port: 465,
        smtp_tls: Tls::Implicit,
        note: "Enable IMAP in mailbox settings; use an app password when 2FA is on.",
        app_password: true,
    },
    Provider {
        id: "meta",
        name: "Meta.ua",
        domains: &["meta.ua"],
        imap_host: "imap.meta.ua",
        imap_port: 993,
        imap_tls: Tls::Implicit,
        smtp_host: "smtp.meta.ua",
        smtp_port: 465,
        smtp_tls: Tls::Implicit,
        note: "Enable IMAP in mailbox settings, then use the mailbox password.",
        app_password: false,
    },
    Provider {
        id: "zoho",
        name: "Zoho Mail",
        domains: &["zoho.com", "zohomail.com"],
        imap_host: "imap.zoho.com",
        imap_port: 993,
        imap_tls: Tls::Implicit,
        smtp_host: "smtp.zoho.com",
        smtp_port: 465,
        smtp_tls: Tls::Implicit,
        note: "Use an app password from Zoho Account Security when two-factor authentication is on.",
        app_password: true,
    },
];

/// The settings for the provider a domain belongs to, or None for a domain
/// without a preset.
pub fn by_domain(email: &str) -> Option<&'static Provider> {
    let domain = email.rsplit_once('@')?.1.trim().to_ascii_lowercase();
    PROVIDERS
        .iter()
        .find(|p| p.domains.iter().any(|d| *d == domain))
}

pub fn by_id(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// A resolved set of servers, independent of where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub imap: Server,
    pub smtp: Server,
    pub note: String,
    pub app_password: bool,
}

impl Preset {
    pub fn from_provider(p: &Provider) -> Preset {
        Preset {
            id: p.id.to_string(),
            name: p.name.to_string(),
            imap: Server::new(p.imap_host, p.imap_port, p.imap_tls),
            smtp: Server::new(p.smtp_host, p.smtp_port, p.smtp_tls),
            note: p.note.to_string(),
            app_password: p.app_password,
        }
    }

    /// The preset for `email`: a known provider, else the usual
    /// `imap.<domain>` / `smtp.<domain>` guess on the standard TLS ports.
    pub fn detect(email: &str) -> Preset {
        if let Some(p) = by_domain(email) {
            return Preset::from_provider(p);
        }
        let domain = email
            .rsplit_once('@')
            .map(|(_, d)| d.trim().to_ascii_lowercase())
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "example.com".into());
        Preset {
            id: "other".into(),
            name: "Other".into(),
            imap: Server::new(&format!("imap.{domain}"), 993, Tls::Implicit),
            smtp: Server::new(&format!("smtp.{domain}"), 465, Tls::Implicit),
            note: "Servers are guessed from the address. Use Provider to pick a preset or set them by hand."
                .into(),
            app_password: false,
        }
    }

    /// A manual preset with the given server strings "host[:port]".
    pub fn manual(email: &str, imap: &str, smtp: &str, tls: Tls) -> Result<Preset, String> {
        let (imap_host, imap_port) =
            parse_server(imap, if tls == Tls::StartTls { 143 } else { 993 })?;
        let (smtp_host, smtp_port) =
            parse_server(smtp, if tls == Tls::StartTls { 587 } else { 465 })?;
        let _ = email;
        Ok(Preset {
            id: "other".into(),
            name: "Other".into(),
            imap: Server::new(&imap_host, imap_port, tls),
            smtp: Server::new(&smtp_host, smtp_port, tls),
            note: "Manual server settings.".into(),
            app_password: false,
        })
    }
}

/// True for providers that cannot sign in with a password at all yet.
pub fn oauth_only(id: &str) -> bool {
    id == "outlook"
}

/// Where a provider makes app passwords, when it has a single clear page.
pub fn app_password_url(id: &str) -> Option<&'static str> {
    match id {
        "gmail" => Some("https://myaccount.google.com/apppasswords"),
        "icloud" => Some("https://account.apple.com"),
        "yahoo" => Some("https://login.yahoo.com/account/security"),
        _ => None,
    }
}

/// Parses "host" or "host:port".
pub fn parse_server(s: &str, default_port: u16) -> Result<(String, u16), String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("Enter a server name.".into());
    }
    if s.contains('/') || s.contains(' ') || s.contains('\t') {
        return Err("A server name has no spaces or slashes.".into());
    }
    let (host, port) = match s.rsplit_once(':') {
        Some((h, p)) => {
            let port: u16 = p
                .parse()
                .map_err(|_| "The port must be a number.".to_string())?;
            if port == 0 {
                return Err("The port must be 1 or more.".into());
            }
            (h, port)
        }
        None => (s, default_port),
    };
    if host.is_empty() {
        return Err("Enter a server name.".into());
    }
    Ok((host.to_ascii_lowercase(), port))
}

/// A bare email address check for sign-in and recipient fields.
pub fn valid_email(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some((local, domain)) = s.rsplit_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && domain.contains('.')
        && !domain.contains('@')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gmail_and_common_domains_resolve_to_presets() {
        let g = Preset::detect("someone@gmail.com");
        assert_eq!(g.id, "gmail");
        assert_eq!(g.imap.host, "imap.gmail.com");
        assert_eq!(g.imap.port, 993);
        assert_eq!(g.smtp.tls, Tls::Implicit);
        let i = Preset::detect("me@icloud.com");
        assert_eq!(i.smtp.port, 587);
        assert_eq!(i.smtp.tls, Tls::StartTls);
        let other = Preset::detect("me@example.org");
        assert_eq!(other.id, "other");
        assert_eq!(other.imap.host, "imap.example.org");
        assert_eq!(other.smtp.host, "smtp.example.org");
    }

    #[test]
    fn manual_servers_parse_ports_and_refuse_junk() {
        let p = Preset::manual("a@b.c", "imap.b.c:1143", "smtp.b.c:1025", Tls::Plain).unwrap();
        assert_eq!(p.imap.port, 1143);
        assert_eq!(p.smtp.port, 1025);
        assert!(Preset::manual("a@b.c", "", "smtp.b.c", Tls::Implicit).is_err());
        assert!(Preset::manual("a@b.c", "imap b", "smtp.b.c", Tls::Implicit).is_err());
    }

    #[test]
    fn addresses_need_a_local_part_and_domain() {
        assert!(valid_email("me@gmail.com"));
        assert!(!valid_email("me"));
        assert!(!valid_email("@gmail.com"));
        assert!(!valid_email("me@gmail"));
        assert!(!valid_email("a b@c.com"));
    }
}
