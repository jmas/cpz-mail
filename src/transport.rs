//! The wire between the app and curl: URLs and config files for IMAP and
//! SMTP, and parsers for LIST, SEARCH and ENVELOPE replies.

use crate::account::Account;
use crate::mime::{self, decode_base64, decode_encoded_words};
use crate::provider::Server;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Inbox,
    Sent,
    Drafts,
    Trash,
    Junk,
    Archive,
    All,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub raw: String,
    pub name: String,
    pub role: Role,
}

impl Folder {
    pub fn inbox() -> Folder {
        Folder {
            raw: "INBOX".into(),
            name: "Inbox".into(),
            role: Role::Inbox,
        }
    }

    pub fn display(&self) -> &str {
        &self.name
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meta {
    pub uid: u32,
    pub seen: bool,
    pub size: u64,
    pub subject: String,
    pub from: String,
    pub to: String,
    pub date: String,
    pub epoch: i64,
    pub message_id: String,
}

/// Escapes a value for a curl config file line.
pub fn config_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn percent_encode_path(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn server_url(server: &Server, base: &str, path: &str) -> String {
    format!(
        "{}://{}:{}/{}",
        server.scheme(base),
        server.host,
        server.port,
        path
    )
}

pub fn imap_root_url(acc: &Account) -> String {
    server_url(&acc.imap, "imap", "")
}

pub fn imap_folder_url(acc: &Account, folder: &str) -> String {
    server_url(&acc.imap, "imap", &percent_encode_path(folder))
}

pub fn imap_message_url(acc: &Account, folder: &str, uid: u32) -> String {
    let base = server_url(&acc.imap, "imap", &percent_encode_path(folder));
    format!("{base};UID={uid}")
}

fn config_head(
    server: &Server,
    user: &str,
    pass: &str,
    url: &str,
    out: Option<&Path>,
    timeout: &str,
) -> String {
    let mut s = String::new();
    s.push_str("silent\n");
    s.push_str("show-error\n");
    s.push_str("fail\n");
    s.push_str(&format!("connect-timeout = {}\n", config_quote("10")));
    s.push_str(&format!("max-time = {}\n", config_quote(timeout)));
    s.push_str(&format!(
        "user = {}\n",
        config_quote(&format!("{user}:{pass}"))
    ));
    if server.tls == crate::provider::Tls::StartTls {
        s.push_str("ssl-reqd\n");
    }
    s.push_str(&format!("url = {}\n", config_quote(url)));
    if let Some(p) = out {
        s.push_str(&format!(
            "output = {}\n",
            config_quote(&p.to_string_lossy())
        ));
    }
    s
}

pub fn imap_list_config(acc: &Account, pass: &str, out: &Path) -> String {
    config_head(
        &acc.imap,
        &acc.username,
        pass,
        &imap_root_url(acc),
        Some(out),
        "30",
    )
}

fn quote_mailbox(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for c in raw.chars() {
        if c == '\\' || c == '"' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// Asks how many messages a folder has without SELECTing it. A SEARCH ALL
/// reply for a large folder is one line over curl's 64 KB line cap, which
/// fails with CURLE_TOO_LARGE; the count is small, and then only the newest
/// page is fetched by sequence number.
pub fn imap_count_config(acc: &Account, pass: &str, folder: &str, out: &Path) -> String {
    let req = format!("STATUS {} (MESSAGES)", quote_mailbox(folder));
    let mut s = config_head(
        &acc.imap,
        &acc.username,
        pass,
        &imap_root_url(acc),
        Some(out),
        "45",
    );
    s.push_str(&format!("request = {}\n", config_quote(&req)));
    s
}

pub fn imap_headers_config(
    acc: &Account,
    pass: &str,
    folder: &str,
    start: u32,
    end: u32,
    out: &Path,
) -> String {
    let req = format!("FETCH {start}:{end} (UID FLAGS RFC822.SIZE INTERNALDATE ENVELOPE)");
    let mut s = config_head(
        &acc.imap,
        &acc.username,
        pass,
        &imap_folder_url(acc, folder),
        Some(out),
        "60",
    );
    s.push_str(&format!("request = {}\n", config_quote(&req)));
    s
}

pub fn imap_message_config(
    acc: &Account,
    pass: &str,
    folder: &str,
    uid: u32,
    out: &Path,
) -> String {
    let mut s = config_head(
        &acc.imap,
        &acc.username,
        pass,
        &imap_message_url(acc, folder, uid),
        Some(out),
        "180",
    );
    s.push_str("max-filesize = \"26214400\"\n");
    s
}

pub fn imap_flag_config(
    acc: &Account,
    pass: &str,
    folder: &str,
    uid: u32,
    seen: bool,
    out: &Path,
) -> String {
    let sign = if seen { "+" } else { "-" };
    let req = format!("UID STORE {uid} {sign}FLAGS (\\Seen)");
    let mut s = config_head(
        &acc.imap,
        &acc.username,
        pass,
        &imap_folder_url(acc, folder),
        Some(out),
        "45",
    );
    s.push_str(&format!("request = {}\n", config_quote(&req)));
    s
}

pub fn imap_delete_store_config(
    acc: &Account,
    pass: &str,
    folder: &str,
    uid: u32,
    out: &Path,
) -> String {
    let req = format!("UID STORE {uid} +FLAGS (\\Deleted)");
    let mut s = config_head(
        &acc.imap,
        &acc.username,
        pass,
        &imap_folder_url(acc, folder),
        Some(out),
        "45",
    );
    s.push_str(&format!("request = {}\n", config_quote(&req)));
    s
}

pub fn imap_expunge_config(acc: &Account, pass: &str, folder: &str, out: &Path) -> String {
    let mut s = config_head(
        &acc.imap,
        &acc.username,
        pass,
        &imap_folder_url(acc, folder),
        Some(out),
        "60",
    );
    s.push_str(&format!("request = {}\n", config_quote("EXPUNGE")));
    s
}

pub fn smtp_send_config(
    acc: &Account,
    pass: &str,
    from: &str,
    recipients: &[String],
    eml: &Path,
) -> String {
    let mut s = String::new();
    s.push_str("silent\n");
    s.push_str("show-error\n");
    s.push_str("fail\n");
    s.push_str("connect-timeout = \"10\"\n");
    s.push_str("max-time = \"180\"\n");
    s.push_str(&format!(
        "user = {}\n",
        config_quote(&format!("{}:{pass}", acc.username))
    ));
    if acc.smtp.tls == crate::provider::Tls::StartTls {
        s.push_str("ssl-reqd\n");
    }
    s.push_str(&format!(
        "url = {}\n",
        config_quote(&server_url(&acc.smtp, "smtp", ""))
    ));
    s.push_str(&format!("mail-from = {}\n", config_quote(from)));
    for r in recipients {
        s.push_str(&format!("mail-rcpt = {}\n", config_quote(r)));
    }
    s.push_str(&format!(
        "upload-file = {}\n",
        config_quote(&eml.to_string_lossy())
    ));
    s
}

/// Decodes modified UTF-7 mailbox names as IMAP returns them.
pub fn modified_utf7_decode(s: &str) -> String {
    let mut out = String::new();
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some(end) = s[i + 1..].find('-')
        {
            let part = &s[i + 1..i + 1 + end];
            if part.is_empty() {
                out.push('&');
            } else {
                let b64: String = part
                    .chars()
                    .map(|c| if c == ',' { '/' } else { c })
                    .collect();
                let raw = decode_base64(b64.as_bytes());
                let mut j = 0usize;
                while j + 1 < raw.len() {
                    let u = u16::from_be_bytes([raw[j], raw[j + 1]]);
                    out.push(char::from_u32(u as u32).unwrap_or('\u{fffd}'));
                    j += 2;
                }
            }
            i += end + 2;
            continue;
        }
        let c = s[i..].chars().next().unwrap_or('\u{fffd}');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Sexp {
    Atom(String),
    Str(String),
    List(Vec<Sexp>),
    Nil,
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn new(s: &'a str) -> Parser<'a> {
        Parser {
            s: s.as_bytes(),
            i: 0,
        }
    }

    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Result<Sexp, String> {
        if depth > 32 {
            return Err("too deep".into());
        }
        self.ws();
        let b = *self.s.get(self.i).ok_or("unexpected end")?;
        match b {
            b'(' => {
                self.i += 1;
                let mut items = Vec::new();
                loop {
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b')') => {
                            self.i += 1;
                            return Ok(Sexp::List(items));
                        }
                        None => return Err("unbalanced".into()),
                        _ => items.push(self.value(depth + 1)?),
                    }
                }
            }
            b'"' => {
                self.i += 1;
                let mut out = Vec::new();
                while let Some(&c) = self.s.get(self.i) {
                    self.i += 1;
                    match c {
                        b'"' => {
                            return Ok(Sexp::Str(String::from_utf8_lossy(&out).into_owned()));
                        }
                        b'\\' => {
                            if let Some(&e) = self.s.get(self.i) {
                                self.i += 1;
                                out.push(e);
                            }
                        }
                        c => out.push(c),
                    }
                }
                Err("unterminated".into())
            }
            b'{' => Err("literal".into()),
            _ => {
                let start = self.i;
                while self.i < self.s.len() {
                    let c = self.s[self.i];
                    if c.is_ascii_whitespace() || c == b'(' || c == b')' || c == b'"' {
                        break;
                    }
                    self.i += 1;
                }
                if self.i == start {
                    return Err("empty atom".into());
                }
                let text = String::from_utf8_lossy(&self.s[start..self.i]).into_owned();
                if text.eq_ignore_ascii_case("NIL") {
                    Ok(Sexp::Nil)
                } else {
                    Ok(Sexp::Atom(text))
                }
            }
        }
    }
}

fn sexp_str(v: &Sexp) -> Option<String> {
    match v {
        Sexp::Str(s) | Sexp::Atom(s) => Some(s.clone()),
        _ => None,
    }
}

/// Parses curl's `LIST` response into folders, best-known first.
pub fn parse_list(text: &str) -> Vec<Folder> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        let Some(pos) = line.find("LIST ") else {
            continue;
        };
        let rest = &line[pos + 5..];
        let mut p = Parser::new(rest);
        let Ok(flags) = p.value(0) else { continue };
        let Ok(_delim) = p.value(0) else { continue };
        let Ok(name) = p.value(0) else { continue };
        let Some(raw) = sexp_str(&name) else { continue };
        if raw.is_empty() {
            continue;
        }
        let mut role = Role::Other;
        if raw.eq_ignore_ascii_case("INBOX") {
            role = Role::Inbox;
        } else if let Sexp::List(items) = flags {
            for item in items {
                let Some(flag) = sexp_str(&item) else {
                    continue;
                };
                let f = flag.to_ascii_lowercase();
                role = match f.as_str() {
                    "\\sent" => Role::Sent,
                    "\\drafts" => Role::Drafts,
                    "\\trash" => Role::Trash,
                    "\\junk" => Role::Junk,
                    "\\archive" => Role::Archive,
                    "\\all" => Role::All,
                    _ => role,
                };
            }
        }
        let decoded = modified_utf7_decode(&raw);
        if role == Role::Other {
            let low = decoded.to_ascii_lowercase();
            let tail = low.rsplit('/').next().unwrap_or(&low);
            role = match tail {
                "sent" | "sent mail" | "sent items" => Role::Sent,
                "drafts" | "draft" => Role::Drafts,
                "trash" | "deleted items" | "deleted messages" | "bin" => Role::Trash,
                "junk" | "spam" | "junk e-mail" | "bulk mail" => Role::Junk,
                "archive" | "archives" => Role::Archive,
                "all mail" => Role::All,
                _ => Role::Other,
            };
        }
        let display = match role {
            Role::Inbox => "Inbox".to_string(),
            Role::Sent => "Sent".to_string(),
            Role::Drafts => "Drafts".to_string(),
            Role::Trash => "Trash".to_string(),
            Role::Junk => "Junk".to_string(),
            Role::Archive => "Archive".to_string(),
            Role::All => "All Mail".to_string(),
            Role::Other => decoded,
        };
        if out.iter().all(|f: &Folder| f.raw != raw) {
            out.push(Folder {
                raw,
                name: display,
                role,
            });
        }
    }
    sort_folders(&mut out);
    out
}

fn role_rank(r: Role) -> u8 {
    match r {
        Role::Inbox => 0,
        Role::Sent => 1,
        Role::Drafts => 2,
        Role::Archive => 3,
        Role::All => 4,
        Role::Junk => 5,
        Role::Trash => 6,
        Role::Other => 7,
    }
}

pub fn sort_folders(folders: &mut [Folder]) {
    folders.sort_by(|a, b| {
        role_rank(a.role).cmp(&role_rank(b.role)).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
}

/// Reads `* STATUS INBOX (MESSAGES 123)` from a STATUS reply.
pub fn parse_status_messages(text: &str) -> Option<u32> {
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with("* STATUS") {
            continue;
        }
        let Some(pos) = line.find("MESSAGES") else {
            continue;
        };
        let rest = line[pos + "MESSAGES".len()..].trim_start();
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return digits.parse().ok();
        }
    }
    None
}

fn envelope_addr(v: &Sexp) -> Option<mime::Address> {
    let Sexp::List(items) = v else { return None };
    if items.len() < 4 {
        return None;
    }
    let name = sexp_str(&items[0]).unwrap_or_default();
    let mailbox = sexp_str(&items[2]).unwrap_or_default();
    let host = sexp_str(&items[3]).unwrap_or_default();
    if mailbox.is_empty() {
        return None;
    }
    let email = if host.is_empty() {
        mailbox
    } else {
        format!("{mailbox}@{host}")
    };
    Some(mime::Address {
        name: decode_encoded_words(&name),
        email,
    })
}

fn addr_list(v: &Sexp) -> Vec<mime::Address> {
    let Sexp::List(items) = v else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        if let Some(a) = envelope_addr(item) {
            out.push(a);
        }
    }
    out
}

fn join_addrs(addrs: &[mime::Address]) -> String {
    addrs
        .iter()
        .map(|a| {
            if a.name.is_empty() {
                a.email.clone()
            } else {
                format!("{} <{}>", a.name, a.email)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Parses `UID FETCH ... (UID FLAGS RFC822.SIZE INTERNALDATE ENVELOPE)`
/// lines. Returns the rows and any UID whose literal truncated the reply,
/// for a full-message fallback.
pub fn parse_fetch_envelopes(text: &str) -> (Vec<Meta>, Vec<u32>) {
    let mut out = Vec::new();
    let mut fallback = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if !line.starts_with('*') || !line.contains("FETCH") {
            continue;
        }
        let Some(pos) = line.find("FETCH") else {
            continue;
        };
        let rest = line[pos + 5..].trim_start();
        let mut p = Parser::new(rest);
        let parsed = p.value(0);
        let list = match parsed {
            Ok(Sexp::List(items)) => items,
            _ => {
                if let Some(uid) = uid_from_line(line)
                    && !fallback.contains(&uid)
                {
                    fallback.push(uid);
                }
                continue;
            }
        };
        let mut uid = None;
        let mut seen = false;
        let mut size = 0u64;
        let mut subject = String::new();
        let mut from = String::new();
        let mut to = String::new();
        let mut date = String::new();
        let mut message_id = String::new();
        let mut i = 0usize;
        while i + 1 < list.len() {
            let key = sexp_str(&list[i]).unwrap_or_default().to_ascii_uppercase();
            let val = &list[i + 1];
            match key.as_str() {
                "UID" => uid = sexp_str(val).and_then(|s| s.parse::<u32>().ok()),
                "FLAGS" => {
                    if let Sexp::List(flags) = val {
                        seen = flags
                            .iter()
                            .filter_map(sexp_str)
                            .any(|f| f.eq_ignore_ascii_case("\\Seen"));
                    }
                }
                "RFC822.SIZE" => size = sexp_str(val).and_then(|s| s.parse().ok()).unwrap_or(0),
                "ENVELOPE" => {
                    if let Sexp::List(e) = val {
                        let get = |n: usize| e.get(n);
                        date = get(0).and_then(sexp_str).unwrap_or_default();
                        subject =
                            decode_encoded_words(&get(1).and_then(sexp_str).unwrap_or_default());
                        let from_addrs = get(2).map(addr_list).unwrap_or_default();
                        let to_addrs = get(5).or_else(|| get(4)).map(addr_list).unwrap_or_default();
                        from = join_addrs(&from_addrs);
                        to = join_addrs(&to_addrs);
                        message_id = get(9).and_then(sexp_str).unwrap_or_default();
                    }
                }
                _ => {}
            }
            i += 2;
        }
        let Some(uid) = uid else {
            continue;
        };
        let epoch = mime::parse_date(&date);
        out.push(Meta {
            uid,
            seen,
            size,
            subject: subject.trim().to_string(),
            from,
            to,
            date,
            epoch,
            message_id,
        });
    }
    (out, fallback)
}

fn uid_from_line(line: &str) -> Option<u32> {
    let i = line.find("UID ")?;
    line[i + 4..]
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .and_then(|s| s.parse().ok())
}

/// Turns curl's stderr lines and exit code into a short sentence for a toast.
pub fn describe_error(lines: &[String], code: Option<i32>) -> String {
    let text = lines.join(" ");
    let lower = text.to_ascii_lowercase();
    if lower.contains("login denied")
        || lower.contains("authentication")
        || lower.contains("login failed")
        || lower.contains("auth")
        || code == Some(67)
    {
        return "Couldn't sign in. Check the address and app password.".into();
    }
    if lower.contains("could not resolve host") {
        return "Couldn't find the mail server.".into();
    }
    if lower.contains("connection refused") {
        return "The mail server refused the connection.".into();
    }
    if lower.contains("timed out") || lower.contains("timeout") || code == Some(28) {
        return "The mail server didn't answer.".into();
    }
    if lower.contains("ssl") || lower.contains("certificate") || lower.contains("tls") {
        return "The mail server's certificate wasn't trusted.".into();
    }
    if lower.contains("upload failed") || lower.contains("failed sending") {
        return "The message couldn't be sent.".into();
    }
    if lower.contains("too large") || lower.contains("maximum file size") {
        return "The message is too large for the server.".into();
    }
    if let Some(last) = lines.iter().rev().map(|l| l.trim()).find(|l| !l.is_empty()) {
        let s = last.strip_prefix("curl: ").unwrap_or(last);
        let s = if s.len() > 120 { &s[..120] } else { s };
        return s.to_string();
    }
    match code {
        Some(n) => format!("The mail server request failed ({n})."),
        None => "Couldn't run curl.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{Preset, Tls};

    fn account() -> Account {
        let p = Preset::detect("me@gmail.com");
        Account::from_preset("me@gmail.com", &p, None)
    }

    #[test]
    fn list_reply_sorts_inbox_then_special_folders() {
        let text = concat!(
            "* LIST (\\HasNoChildren \\Trash) \"/\" \"Trash\"\r\n",
            "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n",
            "* LIST (\\HasNoChildren \\Sent) \"/\" \"[Gmail]/Sent Mail\"\r\n",
            "* LIST (\\HasNoChildren) \"/\" \"Work/Lists\"\r\n",
        );
        let f = parse_list(text);
        let names: Vec<&str> = f.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["Inbox", "Sent", "Trash", "Work/Lists"]);
        assert_eq!(f[0].raw, "INBOX");
        assert_eq!(f[1].raw, "[Gmail]/Sent Mail");
        assert_eq!(f[1].role, Role::Sent);
    }

    #[test]
    fn search_and_envelope_replies_parse() {
        assert_eq!(
            parse_status_messages("* STATUS INBOX (MESSAGES 123)\r\n"),
            Some(123)
        );
        assert_eq!(
            parse_status_messages("* STATUS \"Sent Mail\" (MESSAGES 0)\r\n"),
            Some(0)
        );
        assert_eq!(parse_status_messages("* OK ready\r\n"), None);
        let text = "* 1 FETCH (UID 7 FLAGS (\\Seen) RFC822.SIZE 206 INTERNALDATE \"01-Jan-2024 10:00:00 +0000\" ENVELOPE (\"Mon, 01 Jan 2024 10:00:00 +0000\" \"Hello\" ((\"Alice\" NIL \"alice\" \"example.com\")) ((\"Alice\" NIL \"alice\" \"example.com\")) ((\"Alice\" NIL \"alice\" \"example.com\")) ((\"Bob\" NIL \"bob\" \"example.com\")) NIL NIL NIL \"<abc@example.com>\"))\r\n";
        let (rows, fallback) = parse_fetch_envelopes(text);
        assert!(fallback.is_empty());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].uid, 7);
        assert!(rows[0].seen);
        assert_eq!(rows[0].subject, "Hello");
        assert_eq!(rows[0].from, "Alice <alice@example.com>");
        assert_eq!(rows[0].message_id, "<abc@example.com>");
        assert!(rows[0].epoch > 0);
    }

    #[test]
    fn curl_configs_keep_the_password_off_argv_and_use_starttls() {
        let mut p = Preset::detect("me@icloud.com");
        p.id = "icloud".into();
        let acc = Account::from_preset("me@icloud.com", &p, None);
        let c = imap_count_config(&acc, "p\"w\nx", "Sent Mail", Path::new("/tmp/o"));
        assert!(!c.contains("ssl-reqd"));
        assert!(c.contains("user = \"me@icloud.com:p\\\"w\\nx\""));
        assert!(c.contains("url = \"imaps://imap.mail.me.com:993/\""));
        assert!(c.contains("request = \"STATUS \\\"Sent Mail\\\" (MESSAGES)\""));
        let h = imap_headers_config(&acc, "pw", "Sent Mail", 5, 40, Path::new("/tmp/h"));
        assert!(h.contains("url = \"imaps://imap.mail.me.com:993/Sent%20Mail\""));
        assert!(
            h.contains("request = \"FETCH 5:40 (UID FLAGS RFC822.SIZE INTERNALDATE ENVELOPE)\"")
        );
        let g = account();
        let m = imap_message_url(&g, "[Gmail]/All Mail", 42);
        assert_eq!(
            m,
            "imaps://imap.gmail.com:993/%5BGmail%5D/All%20Mail;UID=42"
        );
        let smtp = smtp_send_config(
            &acc,
            "pw",
            "me@icloud.com",
            &["a@b.c".into(), "d@e.f".into()],
            Path::new("/tmp/m.eml"),
        );
        assert!(smtp.contains("url = \"smtp://smtp.mail.me.com:587/\""));
        assert!(smtp.contains("mail-rcpt = \"a@b.c\""));
        assert!(smtp.contains("mail-rcpt = \"d@e.f\""));
        assert!(smtp.contains("ssl-reqd"));
    }

    #[test]
    fn modified_utf7_decodes_and_errors_are_plain() {
        assert_eq!(modified_utf7_decode("&BB8EQAQ4BDIEVgRC-"), "Привіт");
        assert_eq!(modified_utf7_decode("A &- B"), "A & B");
        assert_eq!(
            describe_error(&["curl: (67) Login denied".into()], Some(67)),
            "Couldn't sign in. Check the address and app password."
        );
        assert_eq!(Tls::StartTls.label(), "STARTTLS");
    }
}
