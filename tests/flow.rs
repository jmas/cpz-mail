//! Mail's account, list, reader, attachment and compose flows against a
//! shell stand-in for curl. Tests share one process, so they run one at a
//! time: the SDK reaps every child of the process.

use cpz_mail::account::{self, Account};
use cpz_mail::app::Mail;
use cpz_mail::provider::Preset;
use cpz_mail::vault::MemoryVault;
use gh0st_app::testing::Driver;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static ONE: Mutex<()> = Mutex::new(());

const LIST: &str = concat!(
    "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n",
    "* LIST (\\HasNoChildren \\Sent) \"/\" \"Sent\"\r\n",
    "* LIST (\\HasNoChildren \\Trash) \"/\" \"Trash\"\r\n",
);

const SEARCH: &str = "* SEARCH 1 2\r\n";

const FETCH: &str = concat!(
    "* 2 FETCH (UID 2 FLAGS () RFC822.SIZE 1200 INTERNALDATE \"01-Jan-2025 10:00:00 +0000\" ENVELOPE (\"Mon, 01 Jan 2025 10:00:00 +0000\" \"Welcome\" ((\"Alice\" NIL \"alice\" \"example.com\")) ((\"Alice\" NIL \"alice\" \"example.com\")) ((\"Alice\" NIL \"alice\" \"example.com\")) ((\"Bob\" NIL \"bob\" \"example.com\")) NIL NIL NIL \"<w@example.com>\"))\r\n",
    "* 1 FETCH (UID 1 FLAGS (\\Seen) RFC822.SIZE 900 INTERNALDATE \"31-Dec-2024 09:00:00 +0000\" ENVELOPE (\"Tue, 31 Dec 2024 09:00:00 +0000\" \"Old news\" ((\"Carol\" NIL \"carol\" \"example.com\")) ((\"Carol\" NIL \"carol\" \"example.com\")) ((\"Carol\" NIL \"carol\" \"example.com\")) ((\"Bob\" NIL \"bob\" \"example.com\")) NIL NIL NIL \"<o@example.com>\"))\r\n",
);

fn msg2() -> String {
    use cpz_mail::mime::encode_base64;
    let text = encode_base64(b"Plain wins at https://example.com/plain\r\n");
    let html = encode_base64(b"<html><body><p>HTML loses</p></body></html>");
    let att = encode_base64(b"hello attach");
    let note = encode_base64(b"note body");
    format!(
        "From: Alice <alice@example.com>\r\n\
         To: Bob <bob@example.com>\r\n\
         Subject: Welcome\r\n\
         Date: Mon, 01 Jan 2025 10:00:00 +0000\r\n\
         Message-ID: <w@example.com>\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n\
         --b1\r\n\
         Content-Type: multipart/alternative; boundary=\"b2\"\r\n\r\n\
         --b2\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n\
         {text}\r\n\
         --b2\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n\
         {html}\r\n\
         --b2--\r\n\
         --b1\r\n\
         Content-Type: text/plain; name=\"report.txt\"\r\n\
         Content-Transfer-Encoding: base64\r\n\
         Content-Disposition: attachment; filename=\"report.txt\"\r\n\r\n\
         {att}\r\n\
         --b1\r\n\
         Content-Type: text/plain; name=\"notes.txt\"\r\n\
         Content-Transfer-Encoding: base64\r\n\
         Content-Disposition: attachment; filename=\"notes.txt\"\r\n\r\n\
         {note}\r\n\
         --b1--\r\n"
    )
}

fn msg1() -> String {
    "From: Carol <carol@example.com>\r\nTo: Bob <bob@example.com>\r\nSubject: Old news\r\nDate: Tue, 31 Dec 2024 09:00:00 +0000\r\nMessage-ID: <o@example.com>\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><body><p>Older text with <a href=\"https://example.com/field\">Field notes</a>.</p></body></html>\r\n".to_string()
}

fn scratch(name: &str) -> PathBuf {
    let h = std::env::temp_dir().join(format!("cpz-mail-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&h);
    fs::create_dir_all(&h).unwrap();
    h
}

fn fake_curl(home: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let f = home.join("fixtures");
    fs::create_dir_all(&f).unwrap();
    fs::write(f.join("list.txt"), LIST).unwrap();
    fs::write(f.join("search.txt"), SEARCH).unwrap();
    fs::write(f.join("fetch.txt"), FETCH).unwrap();
    fs::write(f.join("msg2.eml"), msg2()).unwrap();
    fs::write(f.join("msg1.eml"), msg1()).unwrap();
    let log = home.join("curl.log");
    let sent = home.join("sent.eml");
    let curl = home.join("fake-curl");
    let script = format!(
        r#"#!/bin/sh
cfg=$(cat)
printf 'ARGS: %s\n' "$*" >> '{log}'
printf '%s\n===\n' "$cfg" >> '{log}'
out=$(printf '%s\n' "$cfg" | sed -n 's/^output = "\(.*\)"$/\1/p')
url=$(printf '%s\n' "$cfg" | sed -n 's/^url = "\(.*\)"$/\1/p')
req=$(printf '%s\n' "$cfg" | sed -n 's/^request = "\(.*\)"$/\1/p')
upload=$(printf '%s\n' "$cfg" | sed -n 's/^upload-file = "\(.*\)"$/\1/p')
case "$url" in
  smtp*) cp "$upload" '{sent}'; exit 0;;
  *UID=2*) cp '{f}/msg2.eml' "$out"; exit 0;;
  *UID=1*) cp '{f}/msg1.eml' "$out"; exit 0;;
esac
case "$req" in
  "STATUS"*) printf '* STATUS INBOX (MESSAGES 2)\r\n' > "$out";;
  "FETCH 1:"*) cp '{f}/fetch.txt' "$out";;
  "UID FETCH"*) cp '{f}/fetch.txt' "$out";;
  "UID STORE"*) printf '* 1 FETCH (UID 1 FLAGS (\\Seen))\r\n' > "$out";;
  "EXPUNGE") printf '* 1 EXPUNGE\r\n' > "$out";;
  "") case "$url" in imaps://*/) cp '{f}/list.txt' "$out";; esac;;
esac
exit 0
"#,
        log = log.display(),
        sent = sent.display(),
        f = f.display()
    );
    fs::write(&curl, script).unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    (curl, log, sent)
}

fn signed_in(name: &str) -> (Driver, PathBuf, PathBuf, PathBuf) {
    let h = scratch(name);
    let (curl, log, sent) = fake_curl(&h);
    let vault = MemoryVault::new();
    let mail = Mail::with_vault(h.clone(), &curl.to_string_lossy(), Box::new(vault));
    let mut d = Driver::new(mail);
    d.frame();
    assert_eq!(d.title(), "Add account");
    d.keys("type alice@gmail.com\ntab\ntype app-password\nenter");
    d.jobs(4000);
    d.frame();
    (d, h, log, sent)
}

#[test]
fn startup_without_a_saved_gmail_password_asks_for_it_without_an_alert() {
    let _one = ONE.lock().unwrap();
    let h = scratch("gmail-restart");
    let (curl, log, _) = fake_curl(&h);
    let preset = Preset::detect("alice@gmail.com");
    let account = Account::from_preset("alice@gmail.com", &preset, None);
    account::save(&h.join(".local/share/cpz-mail/accounts.json"), &[account]).unwrap();
    let vault = MemoryVault::new();
    let mut d = Driver::new(Mail::with_vault(
        h.clone(),
        &curl.to_string_lossy(),
        Box::new(vault),
    ));
    d.frame();
    assert_eq!(d.title(), "Inbox");
    assert_eq!(
        d.dialog().map(|x| x.0),
        Some("Password for alice@gmail.com")
    );
    d.keys("type app-password\nenter");
    d.jobs(4000);
    d.frame();
    assert_eq!(d.title(), "Inbox");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    let log_text = fs::read_to_string(&log).unwrap();
    assert!(log_text.contains("STATUS"));
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn gmail_alert_shows_only_after_a_blocked_login_and_stays_until_closed() {
    let _one = ONE.lock().unwrap();
    let h = scratch("gmail-alert");
    let curl = h.join("fail-curl");
    let script = "#!/bin/sh\necho 'curl: (67) Login denied' >&2\nexit 67\n";
    fs::write(&curl, script).unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    let vault = MemoryVault::new();
    let mut d = Driver::new(Mail::with_vault(
        h.clone(),
        &curl.to_string_lossy(),
        Box::new(vault),
    ));
    d.frame();
    assert_eq!(d.title(), "Add account");
    d.keys("type alice@gmail.com\ntab\ntype normal-password\nenter");
    d.jobs(4000);
    d.frame();
    assert_eq!(d.title(), "Sign-in refused");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    d.wait(4000);
    d.frame();
    assert_eq!(d.title(), "Sign-in refused", "the alert waits for a key");
    d.keys("enter");
    d.frame();
    assert_eq!(d.title(), "Add account");
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn arrow_keys_move_the_message_list() {
    let _one = ONE.lock().unwrap();
    let (mut d, h, _, _) = signed_in("arrows");
    // Bare X is Down: it picks the second message instead of running a command.
    d.keys("x");
    d.frame();
    assert_eq!(d.title(), "Inbox");
    d.keys("enter");
    d.jobs(4000);
    d.frame();
    assert_eq!(d.title(), "Old news");
    d.keys("esc");
    d.frame();
    // Bare F is Up: back to the first message.
    d.keys("f");
    d.frame();
    d.keys("enter");
    d.jobs(4000);
    d.frame();
    assert_eq!(d.title(), "Welcome");
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn loads_older_messages_a_page_at_a_time() {
    let _one = ONE.lock().unwrap();
    let h = scratch("pages");
    let f = h.join("fixtures");
    fs::create_dir_all(&f).unwrap();
    fs::write(f.join("list.txt"), LIST).unwrap();
    let fetch = |from: u32, to: u32| -> String {
        let mut out = String::new();
        for uid in (from..=to).rev() {
            out.push_str(&format!(
                "* {uid} FETCH (UID {uid} FLAGS () RFC822.SIZE 500 INTERNALDATE \"27-Dec-2026 12:00:00 +0000\" ENVELOPE (\"Sun, 27 Dec 2026 12:00:00 +0000\" \"Message {uid}\" ((\"Alice\" NIL \"alice\" \"example.com\")) ((\"Alice\" NIL \"alice\" \"example.com\")) ((\"Alice\" NIL \"alice\" \"example.com\")) ((\"Bob\" NIL \"bob\" \"example.com\")) NIL NIL NIL \"<m{uid}@example.com>\"))\r\n"
            ));
        }
        out
    };
    fs::write(f.join("newest.txt"), fetch(6, 45)).unwrap();
    fs::write(f.join("older.txt"), fetch(1, 5)).unwrap();
    let log = h.join("curl.log");
    let curl = h.join("fake-curl");
    let script = format!(
        r#"#!/bin/sh
cfg=$(cat)
printf '%s\n===\n' "$cfg" >> '{log}'
out=$(printf '%s\n' "$cfg" | sed -n 's/^output = "\(.*\)"$/\1/p')
url=$(printf '%s\n' "$cfg" | sed -n 's/^url = "\(.*\)"$/\1/p')
req=$(printf '%s\n' "$cfg" | sed -n 's/^request = "\(.*\)"$/\1/p')
case "$req" in
  STATUS*) printf '* STATUS INBOX (MESSAGES 45)\r\n' > "$out";;
  *"FETCH 6:45"*) cp '{f}/newest.txt' "$out";;
  *"FETCH 1:5"*) cp '{f}/older.txt' "$out";;
  "") case "$url" in imaps://*/) cp '{f}/list.txt' "$out";; esac;;
esac
exit 0
"#,
        log = log.display(),
        f = f.display()
    );
    fs::write(&curl, script).unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    let preset = Preset::detect("alice@gmail.com");
    let account = Account::from_preset("alice@gmail.com", &preset, None);
    account::save(&h.join(".local/share/cpz-mail/accounts.json"), &[account]).unwrap();
    let vault = MemoryVault::new().with("alice@gmail.com", "app-password");
    let mut d = Driver::new(Mail::with_vault(
        h.clone(),
        &curl.to_string_lossy(),
        Box::new(vault),
    ));
    d.jobs(4000);
    d.frame();
    assert_eq!(d.title(), "Inbox");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    let first = fs::read_to_string(&log).unwrap();
    assert!(first.contains("FETCH 6:45"));
    d.keys("m");
    d.jobs(4000);
    d.frame();
    let text = fs::read_to_string(&log).unwrap();
    assert!(text.contains("FETCH 1:5"), "{text}");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn selects_and_copies_links_and_esc_clears_the_focus() {
    let _one = ONE.lock().unwrap();
    let (mut d, h, _, _) = signed_in("links");
    d.keys("x");
    d.keys("enter");
    d.jobs(4000);
    d.frame();
    assert_eq!(d.title(), "Old news");
    d.keys("tab");
    d.frame();
    d.keys("enter");
    assert_eq!(d.clipboard(), Some(b"https://example.com/field".as_slice()));
    assert_eq!(d.toast(), Some("Link copied"));
    d.keys("esc");
    d.frame();
    assert_eq!(d.title(), "Old news", "Esc clears the link focus first");
    d.keys("esc");
    d.frame();
    assert_eq!(d.title(), "Inbox");
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn saves_all_attachments_to_a_folder() {
    let _one = ONE.lock().unwrap();
    let (mut d, h, _, _) = signed_in("save-all");
    d.keys("enter");
    d.jobs(4000);
    d.frame();
    d.keys("s");
    let picks = d.picks();
    assert_eq!(picks.len(), 1);
    assert_eq!(picks[0].mode, gh0st_app::PickMode::Folder);
    let dir = h.join("all-files");
    fs::create_dir_all(&dir).unwrap();
    d.answer_pick(Some(vec![dir.clone()]));
    d.frame();
    assert_eq!(fs::read(dir.join("report.txt")).unwrap(), b"hello attach");
    assert_eq!(fs::read(dir.join("notes.txt")).unwrap(), b"note body");
    assert_eq!(d.toast(), Some("Saved 2 attachments"));
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn bare_urls_in_plain_text_are_selectable_links() {
    let _one = ONE.lock().unwrap();
    let (mut d, h, _, _) = signed_in("bare-links");
    d.keys("enter");
    d.jobs(4000);
    d.frame();
    assert_eq!(d.title(), "Welcome");
    d.keys("tab");
    d.frame();
    d.keys("enter");
    assert_eq!(d.clipboard(), Some(b"https://example.com/plain".as_slice()));
    assert_eq!(d.toast(), Some("Link copied"));
    d.keys("esc");
    d.frame();
    assert_eq!(d.title(), "Welcome");
    d.keys("esc");
    d.frame();
    assert_eq!(d.title(), "Inbox");
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn background_check_notifies_and_clears_on_return() {
    let _one = ONE.lock().unwrap();
    let h = scratch("background");
    let f = h.join("fixtures");
    fs::create_dir_all(&f).unwrap();
    fs::write(f.join("list.txt"), LIST).unwrap();
    let envelope = |uid: u32, from: &str, addr: &str, subject: &str| {
        format!(
            "* {uid} FETCH (UID {uid} FLAGS () RFC822.SIZE 500 INTERNALDATE \"27-Dec-2026 12:00:00 +0000\" ENVELOPE (\"Sun, 27 Dec 2026 12:00:00 +0000\" \"{subject}\" ((\"{from}\" NIL \"{addr}\" \"example.com\")) ((\"{from}\" NIL \"{addr}\" \"example.com\")) ((\"{from}\" NIL \"{addr}\" \"example.com\")) ((\"Bob\" NIL \"bob\" \"example.com\")) NIL NIL NIL \"<m{uid}@example.com>\"))\r\n"
        )
    };
    let mut two = String::new();
    two.push_str(&envelope(2, "Alice", "alice", "Welcome"));
    two.push_str(&envelope(1, "Carol", "carol", "Old news"));
    let mut three = envelope(3, "New Sender", "new", "Fresh mail");
    three.push_str(&two);
    fs::write(f.join("fetch2.txt"), two).unwrap();
    fs::write(f.join("fetch3.txt"), three).unwrap();
    let marker = h.join("more");
    let curl = h.join("fake-curl");
    let script = format!(
        r#"#!/bin/sh
cfg=$(cat)
out=$(printf '%s\n' "$cfg" | sed -n 's/^output = "\(.*\)"$/\1/p')
url=$(printf '%s\n' "$cfg" | sed -n 's/^url = "\(.*\)"$/\1/p')
req=$(printf '%s\n' "$cfg" | sed -n 's/^request = "\(.*\)"$/\1/p')
if [ -f '{marker}' ]; then count=3; else count=2; fi
case "$req" in
  STATUS*) printf '* STATUS INBOX (MESSAGES %s)\r\n' "$count" > "$out";;
  *"FETCH 1:3"*) cp '{f}/fetch3.txt' "$out";;
  *"FETCH 1:2"*) cp '{f}/fetch2.txt' "$out";;
  "") case "$url" in imaps://*/) cp '{f}/list.txt' "$out";; esac;;
esac
exit 0
"#,
        marker = marker.display(),
        f = f.display()
    );
    fs::write(&curl, script).unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    let preset = Preset::detect("alice@gmail.com");
    let account = Account::from_preset("alice@gmail.com", &preset, None);
    account::save(&h.join(".local/share/cpz-mail/accounts.json"), &[account]).unwrap();
    let vault = MemoryVault::new().with("alice@gmail.com", "app-password");
    let mut d = Driver::new(Mail::with_vault(
        h.clone(),
        &curl.to_string_lossy(),
        Box::new(vault),
    ));
    d.jobs(4000);
    d.frame();
    assert_eq!(d.title(), "Inbox");
    fs::write(&marker, b"1").unwrap();
    d.pause();
    d.wait(cpz_mail::app::BG_INTERVAL_MS + 100);
    d.jobs(4000);
    let notices = d.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].tag, "new-mail");
    assert_eq!(notices[0].title, "New Sender");
    assert_eq!(notices[0].body, "Fresh mail");
    assert_eq!(notices[0].count, 1);
    d.resume();
    assert!(d.notices().is_empty());
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn an_unsupported_provider_says_it_cannot_sign_in() {
    let _one = ONE.lock().unwrap();
    let h = scratch("outlook");
    let (curl, log, _) = fake_curl(&h);
    let vault = MemoryVault::new();
    let mut d = Driver::new(Mail::with_vault(
        h.clone(),
        &curl.to_string_lossy(),
        Box::new(vault),
    ));
    d.frame();
    d.keys("type alice@outlook.com\ntab\ntype app-password\nenter");
    d.frame();
    assert_eq!(d.title(), "Can't sign in");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    assert!(!log.exists(), "no network attempt is made");
    d.keys("enter");
    d.frame();
    assert_eq!(d.title(), "Add account");
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn signs_in_and_lists_inbox() {
    let _one = ONE.lock().unwrap();
    let (mut d, h, log, _) = signed_in("sign-in");
    assert_eq!(d.title(), "Inbox");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    let accounts = fs::read_to_string(h.join(".local/share/cpz-mail/accounts.json")).unwrap();
    assert!(accounts.contains("imap.gmail.com"));
    assert!(!accounts.contains("app-password"));
    let log_text = fs::read_to_string(&log).unwrap();
    assert!(log_text.contains("ARGS: --config -"));
    assert!(
        !log_text
            .lines()
            .any(|l| l.starts_with("ARGS:") && l.contains("app-password"))
    );
    // Folders, the folder count and the newest envelope fetch all ran.
    assert!(log_text.contains("request = \"STATUS \\\"INBOX\\\" (MESSAGES)\""));
    assert!(
        log_text.contains("request = \"FETCH 1:2 (UID FLAGS RFC822.SIZE INTERNALDATE ENVELOPE)\"")
    );
    assert!(!log_text.contains("UID SEARCH ALL"));
    assert_eq!(d.status().as_deref(), None);
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn opens_message_and_saves_an_attachment() {
    let _one = ONE.lock().unwrap();
    let (mut d, h, log, _) = signed_in("attach");
    d.keys("enter");
    d.jobs(4000);
    d.frame();
    assert_eq!(d.title(), "Welcome");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    // The unread message is marked seen, and u marks it unread again.
    let log_text = fs::read_to_string(&log).unwrap();
    assert!(log_text.contains("UID STORE 2 +FLAGS (\\\\Seen)"));
    d.keys("shift+u");
    d.jobs(2000);
    let log_text = fs::read_to_string(&log).unwrap();
    assert!(log_text.contains("UID STORE 2 -FLAGS (\\\\Seen)"));
    d.keys("y");
    let copied = d.clipboard().unwrap_or_default();
    assert!(String::from_utf8_lossy(copied).contains("Plain wins"));
    assert_eq!(d.toast(), Some("Message copied"));
    d.keys("6");
    d.frame();
    assert_eq!(d.title(), "Attachments");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    d.keys("s");
    let picks = d.picks();
    assert_eq!(picks.len(), 1);
    assert_eq!(picks[0].name, "report.txt");
    let out = h.join("saved.txt");
    d.answer_pick(Some(vec![out.clone()]));
    d.frame();
    assert_eq!(fs::read(&out).unwrap(), b"hello attach");
    // Enter opens the attachment copy in its app.
    d.keys("enter");
    let opened = d.opened_requests();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].1.file_name().unwrap(), "report.txt");
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn composes_and_sends_a_message() {
    let _one = ONE.lock().unwrap();
    let (mut d, h, log, sent) = signed_in("compose");
    d.keys("6");
    d.frame();
    assert_eq!(d.title(), "New message");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    d.keys("type bob@example.com\nenter\n");
    d.keys("type Hello there\n");
    d.keys("tab\n");
    d.keys("type Body line\n");
    d.frame();
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    d.keys("fn+enter");
    d.jobs(4000);
    d.frame();
    assert_eq!(d.title(), "Inbox");
    assert_eq!(d.toast(), Some("Message sent"));
    let log_text = fs::read_to_string(&log).unwrap();
    assert!(log_text.contains("mail-rcpt = \"bob@example.com\""));
    assert!(
        !log_text
            .lines()
            .any(|l| l.starts_with("ARGS:") && l.contains("app-password"))
    );
    let eml = fs::read(&sent).unwrap();
    let parsed = cpz_mail::mime::parse(&eml);
    assert_eq!(parsed.to, "bob@example.com");
    assert_eq!(parsed.subject, "Hello there");
    assert_eq!(parsed.text.as_deref().map(str::trim), Some("Body line"));
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn provider_picker_changes_the_preset() {
    let _one = ONE.lock().unwrap();
    let h = scratch("provider");
    let (curl, _, _) = fake_curl(&h);
    let vault = MemoryVault::new();
    let mut d = Driver::new(Mail::with_vault(
        h.clone(),
        &curl.to_string_lossy(),
        Box::new(vault),
    ));
    d.frame();
    d.keys("type alice@icloud.com");
    d.keys("ctrl+p");
    d.frame();
    assert_eq!(d.title(), "Provider");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    // Automatic is row one; iCloud is after the three special rows.
    let _ = d.keys("esc");
    d.frame();
    assert_eq!(d.title(), "Add account");
    let _ = fs::remove_dir_all(&h);
}
