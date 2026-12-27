//! Mail's screens into mockups/cpz-mail. Run from the workspace root:
//!
//!     cargo run -p cpz-mail --example mockups

use cpz_mail::account::{self, Account};
use cpz_mail::app::Mail;
use cpz_mail::mime::encode_base64;
use cpz_mail::provider::Preset;
use cpz_mail::vault::MemoryVault;
use gh0st_app::testing::Driver;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[cfg_attr(test, allow(dead_code))]
fn main() {
    let out = PathBuf::from("mockups/cpz-mail");
    fs::create_dir_all(&out).unwrap();
    each_scene(|name, d| {
        d.save(&out.join(format!("{name}.png"))).unwrap();
    });
    println!("wrote {}", out.display());
}

#[test]
fn every_scene_keeps_the_design_rules() {
    let mut found = Vec::new();
    each_scene(|name, d| {
        for p in gh0st_app::gfx::theme::PALETTES {
            d.palette(p.name);
            found.extend(
                d.lint()
                    .into_iter()
                    .map(|f| format!("{name} {}: {f}", p.name)),
            );
        }
    });
    assert!(found.is_empty(), "{found:#?}");
}

const LIST: &str = concat!(
    "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n",
    "* LIST (\\HasNoChildren \\Sent) \"/\" \"Sent\"\r\n",
    "* LIST (\\HasNoChildren \\Drafts) \"/\" \"Drafts\"\r\n",
    "* LIST (\\HasNoChildren \\Trash) \"/\" \"Trash\"\r\n",
    "* LIST (\\HasNoChildren) \"/\" \"Lists/Field team\"\r\n",
);

const SEARCH: &str = "* SEARCH 1 2 3\r\n";

const FETCH: &str = concat!(
    "* 3 FETCH (UID 3 FLAGS () RFC822.SIZE 2400 INTERNALDATE \"27-Dec-2026 11:00:00 +0000\" ENVELOPE (\"Sun, 27 Dec 2026 11:00:00 +0000\" \"Welcome to Mail\" ((\"Alice\" NIL \"alice\" \"example.com\")) ((\"Alice\" NIL \"alice\" \"example.com\")) ((\"Alice\" NIL \"alice\" \"example.com\")) ((\"Bob\" NIL \"bob\" \"example.com\")) NIL NIL NIL \"<w@example.com>\"))\r\n",
    "* 2 FETCH (UID 2 FLAGS (\\Seen) RFC822.SIZE 2100 INTERNALDATE \"26-Dec-2026 18:30:00 +0000\" ENVELOPE (\"Sat, 26 Dec 2026 18:30:00 +0000\" \"Field notes from the road\" ((\"Carol\" NIL \"carol\" \"example.com\")) ((\"Carol\" NIL \"carol\" \"example.com\")) ((\"Carol\" NIL \"carol\" \"example.com\")) ((\"Bob\" NIL \"bob\" \"example.com\")) NIL NIL NIL \"<f@example.com>\"))\r\n",
    "* 1 FETCH (UID 1 FLAGS (\\Seen) RFC822.SIZE 1800 INTERNALDATE \"25-Dec-2026 09:15:00 +0000\" ENVELOPE (\"Fri, 25 Dec 2026 09:15:00 +0000\" \"Receipt for December\" ((\"Shop\" NIL \"billing\" \"example.com\")) ((\"Shop\" NIL \"billing\" \"example.com\")) ((\"Shop\" NIL \"billing\" \"example.com\")) ((\"Bob\" NIL \"bob\" \"example.com\")) NIL NIL NIL \"<r@example.com>\"))\r\n",
);

fn msg_attachment() -> String {
    let text =
        encode_base64(b"Hello from the field.\r\n\r\nThe report is attached for the team.\r\n");
    let html = encode_base64(b"<html><body><p>HTML fallback</p></body></html>");
    let att = encode_base64(b"PDF DATA");
    format!(
        "From: Alice <alice@example.com>\r\n\
         To: Bob <bob@example.com>\r\n\
         Subject: Welcome to Mail\r\n\
         Date: Sun, 27 Dec 2026 11:00:00 +0000\r\n\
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
         Content-Type: application/pdf; name=\"field-notes.pdf\"\r\n\
         Content-Transfer-Encoding: base64\r\n\
         Content-Disposition: attachment; filename=\"field-notes.pdf\"\r\n\r\n\
         {att}\r\n\
         --b1--\r\n"
    )
}

fn msg_html() -> String {
    "From: Carol <carol@example.com>\r\n\
     To: Bob <bob@example.com>\r\n\
     Subject: Field notes from the road\r\n\
     Date: Sat, 26 Dec 2026 18:30:00 +0000\r\n\
     Message-ID: <f@example.com>\r\n\
     Content-Type: text/html; charset=utf-8\r\n\r\n\
     <html><head><title>Field notes</title></head><body>\
     <h1>Field notes from the road</h1>\
     <p>A short note with <a href=\"https://example.com/more\">a link to more</a>.</p>\
     <ul><li>One stop</li><li>Two stops</li></ul>\
     </body></html>"
        .to_string()
}

fn msg_plain() -> String {
    "From: Shop <billing@example.com>\r\nTo: Bob <bob@example.com>\r\nSubject: Receipt for December\r\nDate: Fri, 25 Dec 2026 09:15:00 +0000\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nThanks for the order.\r\n".to_string()
}

fn scratch(name: &str) -> PathBuf {
    let h = std::env::temp_dir().join(format!("cpz-mail-mockups-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&h);
    fs::create_dir_all(&h).unwrap();
    h
}

fn fake_curl(home: &Path) -> PathBuf {
    let f = home.join("fixtures");
    fs::create_dir_all(&f).unwrap();
    fs::write(f.join("list.txt"), LIST).unwrap();
    fs::write(f.join("search.txt"), SEARCH).unwrap();
    fs::write(f.join("fetch.txt"), FETCH).unwrap();
    fs::write(f.join("msg3.eml"), msg_attachment()).unwrap();
    fs::write(f.join("msg2.eml"), msg_html()).unwrap();
    fs::write(f.join("msg1.eml"), msg_plain()).unwrap();
    let curl = home.join("fake-curl");
    let script = format!(
        r#"#!/bin/sh
cfg=$(cat)
out=$(printf '%s\n' "$cfg" | sed -n 's/^output = "\(.*\)"$/\1/p')
url=$(printf '%s\n' "$cfg" | sed -n 's/^url = "\(.*\)"$/\1/p')
req=$(printf '%s\n' "$cfg" | sed -n 's/^request = "\(.*\)"$/\1/p')
printf 'silent\n' > /dev/null
case "$url" in
  smtp*) exit 0;;
  *UID=3*) cp '{f}/msg3.eml' "$out"; exit 0;;
  *UID=2*) cp '{f}/msg2.eml' "$out"; exit 0;;
  *UID=1*) cp '{f}/msg1.eml' "$out"; exit 0;;
esac
case "$req" in
  "STATUS"*) printf '* STATUS INBOX (MESSAGES 3)\r\n' > "$out";;
  "FETCH 1:"*) cp '{f}/fetch.txt' "$out";;
  "UID FETCH"*) cp '{f}/fetch.txt' "$out";;
  "UID STORE"*) printf '* 1 FETCH (UID 3 FLAGS (\\Seen))\r\n' > "$out";;
  "EXPUNGE") printf '* 1 EXPUNGE\r\n' > "$out";;
  "") case "$url" in imaps://*/) cp '{f}/list.txt' "$out";; esac;;
esac
exit 0
"#,
        f = f.display()
    );
    fs::write(&curl, script).unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    curl
}

fn signed_in(name: &str) -> (Driver, PathBuf) {
    let h = scratch(name);
    let curl = fake_curl(&h);
    let preset = Preset::detect("alice@gmail.com");
    let account = Account::from_preset("alice@gmail.com", &preset, None);
    account::save(&h.join(".local/share/cpz-mail/accounts.json"), &[account]).unwrap();
    let vault = MemoryVault::new().with("alice@gmail.com", "app-password");
    let mail = Mail::with_vault(h.clone(), &curl.to_string_lossy(), Box::new(vault));
    let mut d = Driver::new(mail);
    let _ = &mut d;
    d.jobs(4000);
    d.frame();
    (d, h)
}

fn each_scene(mut each: impl FnMut(&str, &mut Driver)) {
    let scenes: &[(&str, &str)] = &[
        ("01-setup", "setup"),
        ("02-provider", "provider"),
        ("03-manual", "manual"),
        ("04-inbox", "inbox"),
        ("05-message", "message"),
        ("06-attachments", "attachments"),
        ("07-compose", "compose"),
        ("08-compose-files", "compose-files"),
        ("09-folders", "folders"),
        ("10-accounts", "accounts"),
        ("11-links", "links"),
        ("12-html-message", "html"),
        ("13-menu", "menu"),
        ("14-sign-in-help", "sign-in-help"),
        ("15-gmail-alert", "gmail-alert"),
        ("16-icloud-alert", "icloud-alert"),
        ("17-outlook-alert", "outlook-alert"),
    ];
    for &(name, kind) in scenes {
        match kind {
            "setup" => {
                let h = scratch(name);
                let curl = fake_curl(&h);
                let vault = MemoryVault::new();
                let mut d = Driver::new(Mail::with_vault(
                    h.clone(),
                    &curl.to_string_lossy(),
                    Box::new(vault),
                ));
                d.frame();
                each(name, &mut d);
                let _ = fs::remove_dir_all(&h);
            }
            "gmail-alert" => {
                let h = scratch(name);
                let curl = h.join("fail-curl");
                fs::write(
                    &curl,
                    "#!/bin/sh\necho 'curl: (67) Login denied' >&2\nexit 67\n",
                )
                .unwrap();
                fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
                let vault = MemoryVault::new();
                let mut d = Driver::new(Mail::with_vault(
                    h.clone(),
                    &curl.to_string_lossy(),
                    Box::new(vault),
                ));
                d.frame();
                d.keys("type alice@gmail.com\ntab\ntype normal-password\nenter");
                d.jobs(4000);
                d.frame();
                each(name, &mut d);
                let _ = fs::remove_dir_all(&h);
            }
            "icloud-alert" => {
                let h = scratch(name);
                let curl = h.join("fail-curl");
                fs::write(
                    &curl,
                    "#!/bin/sh\necho 'curl: (67) Login denied' >&2\nexit 67\n",
                )
                .unwrap();
                fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
                let vault = MemoryVault::new();
                let mut d = Driver::new(Mail::with_vault(
                    h.clone(),
                    &curl.to_string_lossy(),
                    Box::new(vault),
                ));
                d.frame();
                d.keys("type alice@icloud.com\ntab\ntype normal-password\nenter");
                d.jobs(4000);
                d.frame();
                each(name, &mut d);
                let _ = fs::remove_dir_all(&h);
            }
            "outlook-alert" => {
                let h = scratch(name);
                let vault = MemoryVault::new();
                let mut d = Driver::new(Mail::with_vault(h.clone(), "curl", Box::new(vault)));
                d.frame();
                d.keys("type alice@outlook.com\ntab\ntype app-password\nenter");
                d.frame();
                each(name, &mut d);
                let _ = fs::remove_dir_all(&h);
            }
            "sign-in-help" => {
                let h = scratch(name);
                let curl = fake_curl(&h);
                let vault = MemoryVault::new();
                let mut d = Driver::new(Mail::with_vault(
                    h.clone(),
                    &curl.to_string_lossy(),
                    Box::new(vault),
                ));
                d.frame();
                d.keys("type alice@gmail.com\nctrl+h");
                d.frame();
                each(name, &mut d);
                let _ = fs::remove_dir_all(&h);
            }
            "provider" => {
                let h = scratch(name);
                let curl = fake_curl(&h);
                let vault = MemoryVault::new();
                let mut d = Driver::new(Mail::with_vault(
                    h.clone(),
                    &curl.to_string_lossy(),
                    Box::new(vault),
                ));
                d.frame();
                d.keys("type alice@gmail.com\nctrl+p");
                d.frame();
                each(name, &mut d);
                let _ = fs::remove_dir_all(&h);
            }
            "manual" => {
                let h = scratch(name);
                let curl = fake_curl(&h);
                let vault = MemoryVault::new();
                let mut d = Driver::new(Mail::with_vault(
                    h.clone(),
                    &curl.to_string_lossy(),
                    Box::new(vault),
                ));
                d.frame();
                d.keys("type alice@example.org\ntab\ntype app-password\nctrl+p\ndown\nenter");
                d.frame();
                d.keys("enter");
                d.frame();
                each(name, &mut d);
                let _ = fs::remove_dir_all(&h);
            }
            _ => {
                let (mut d, h) = signed_in(name);
                match kind {
                    "inbox" => {}
                    "message" => {
                        d.keys("enter");
                        d.jobs(4000);
                        d.frame();
                    }
                    "attachments" => {
                        d.keys("enter");
                        d.jobs(4000);
                        d.frame();
                        d.keys("6");
                        d.frame();
                    }
                    "compose" => {
                        d.keys("6");
                        d.frame();
                        d.keys("type bob@example.com\nenter");
                        d.keys("type Field report\n");
                        d.keys("tab\ntype Hello from the road.");
                        d.frame();
                    }
                    "compose-files" => {
                        let a = h.join("field-notes.pdf");
                        let b = h.join("photo.jpg");
                        fs::write(&a, b"PDF").unwrap();
                        fs::write(&b, b"JPG").unwrap();
                        d.keys("6");
                        d.frame();
                        d.keys("ctrl+o");
                        d.answer_pick(Some(vec![a, b]));
                        d.frame();
                        d.keys("ctrl+l");
                        d.frame();
                    }
                    "folders" => {
                        d.keys("5");
                        d.frame();
                    }
                    "accounts" => {
                        d.keys("a");
                        d.frame();
                    }
                    "links" => {
                        d.keys("down\nenter");
                        d.jobs(4000);
                        d.frame();
                        d.keys("l");
                        d.frame();
                    }
                    "html" => {
                        d.keys("down\nenter");
                        d.jobs(4000);
                        d.frame();
                    }
                    "menu" => {
                        d.keys("8");
                        d.frame();
                    }
                    _ => {}
                }
                each(name, &mut d);
                let _ = fs::remove_dir_all(&h);
            }
        }
    }
}
