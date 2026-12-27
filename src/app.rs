//! Mail's one page: accounts, folders, message lists, the reader, attachments
//! and the composer. Server work runs through curl jobs in the SDK loop.

use crate::account::{self, Account};
use crate::html;
use crate::layout::{self, Layout, LinkTarget};
use crate::markdown::{self, Doc};
use crate::mime::{self, Draft, OutgoingAttachment, Parsed};
use crate::provider::{self, Preset, Tls};
use crate::transport::{self, Folder, Meta, Role};
use crate::vault::{Found, KeyringVault, Vault};
use gh0st_app::codes;
use gh0st_app::gfx::theme::Theme;
use gh0st_app::gfx::{Canvas, Color, Rect};
use gh0st_app::prelude::*;
use gh0st_app::{Pick, PickSpec, Post};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const APP_ICON: &str = "mail";
const KEY_ACCOUNT: &str = "cpz-mail.account";
const MAX_LIST: usize = 40;
const MAX_MESSAGE: u64 = 25 * 1024 * 1024;
const MAX_ATTACHMENT: u64 = 20 * 1024 * 1024;
const MAX_BODY: usize = 64 * 1024;
const COMPOSE_GAP: i32 = 2;
const BG_KEY: &str = "cpz-mail.background";
const BG_FETCH: u32 = 20;
/// How often a background Mail checks Inbox for new messages.
pub const BG_INTERVAL_MS: u64 = 5 * 60_000;
const NOTICE_TAG: &str = "new-mail";

// Command ids.
mod cmd {
    pub const COMPOSE: u32 = 1;
    pub const REFRESH: u32 = 2;
    pub const FOLDERS: u32 = 3;
    pub const ACCOUNTS: u32 = 4;
    pub const PROVIDER: u32 = 5;
    pub const REPLY: u32 = 6;
    pub const REPLY_ALL: u32 = 7;
    pub const FORWARD: u32 = 8;
    pub const ATTACHMENTS: u32 = 9;
    pub const MARK: u32 = 10;
    pub const DELETE: u32 = 11;
    pub const LINKS: u32 = 12;
    pub const SEND: u32 = 13;
    pub const ADD_FILE: u32 = 14;
    pub const ADD_CC: u32 = 15;
    pub const ADD_BCC: u32 = 16;
    pub const REMOVE_FILE: u32 = 17;
    pub const COPY_TEXT: u32 = 18;
    pub const COPY_LINK: u32 = 19;
    pub const SCROLL_UP: u32 = 20;
    pub const SCROLL_DOWN: u32 = 21;
    pub const PAGE_UP: u32 = 22;
    pub const PAGE_DOWN: u32 = 23;
    pub const TOP: u32 = 24;
    pub const BOTTOM: u32 = 25;
    pub const NEXT_LINK: u32 = 26;
    pub const SAVE: u32 = 27;
    pub const COMPOSE_FILES: u32 = 29;
    pub const ADD_ACCOUNT: u32 = 30;
    pub const REMOVE_ACCOUNT: u32 = 31;
    pub const OPEN_ATTACHMENT: u32 = 32;
    pub const LOAD_MORE: u32 = 34;
    pub const SAVE_ALL: u32 = 35;
    pub const BACKGROUND: u32 = 36;
    pub const SIGN_IN_HELP: u32 = 33;
}

// Ask ids.
mod ask {
    pub const DISCARD: u32 = 1;
    pub const DELETE: u32 = 2;
    pub const REMOVE_ACCOUNT: u32 = 3;
    pub const PASSWORD: u32 = 4;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Setup,
    Providers,
    ProviderHelp,
    Manual,
    Accounts,
    ProviderAlert,
    Folders,
    List,
    Message,
    Attachments,
    Compose,
    ComposeFiles,
    Links,
}

struct SetupState {
    form: Form,
    /// None is automatic by address; Some(id) overrides the preset.
    provider: Option<String>,
    manual_tls: Tls,
    error: Option<String>,
    busy: bool,
    back: Screen,
}

impl SetupState {
    fn new(back: Screen) -> SetupState {
        SetupState {
            form: Form::new().text("Email").password("Password"),
            provider: None,
            manual_tls: Tls::Implicit,
            error: None,
            busy: false,
            back,
        }
    }
}

struct ManualState {
    form: Form,
    error: Option<String>,
}

impl ManualState {
    fn new() -> ManualState {
        ManualState {
            form: Form::new().text("IMAP server").text("SMTP server"),
            error: None,
        }
    }
}

struct ProviderChoice {
    id: &'static str,
    name: &'static str,
    icon: &'static str,
}

fn provider_choices() -> Vec<ProviderChoice> {
    let mut out = vec![
        ProviderChoice {
            id: "auto",
            name: "Automatic",
            icon: "sparkles",
        },
        ProviderChoice {
            id: "other-tls",
            name: "Other (TLS)",
            icon: "server",
        },
        ProviderChoice {
            id: "other-starttls",
            name: "Other (STARTTLS)",
            icon: "server",
        },
    ];
    for p in provider::PROVIDERS {
        out.push(ProviderChoice {
            id: p.id,
            name: p.name,
            icon: "mail",
        });
    }
    out
}

struct MessageView {
    meta: Meta,
    parsed: Parsed,
    raw_path: PathBuf,
    doc: Doc,
    quote: String,
    scroll: Cell<usize>,
    visible_h: Cell<i32>,
    layout: RefCell<Option<(i32, Layout)>>,
    focus_link: Option<LinkTarget>,
    link_rects: RefCell<Vec<(Rect, LinkTarget)>>,
    loading: bool,
    error: Option<String>,
    attachments_list: List,
}

impl MessageView {
    fn new(meta: Meta) -> MessageView {
        MessageView {
            meta,
            parsed: Parsed::default(),
            raw_path: PathBuf::new(),
            doc: Doc::default(),
            quote: String::new(),
            scroll: Cell::new(0),
            visible_h: Cell::new(80),
            layout: RefCell::new(None),
            focus_link: None,
            link_rects: RefCell::new(Vec::new()),
            loading: true,
            error: None,
            attachments_list: List::stopping(),
        }
    }
}

#[derive(Clone)]
struct BodyEdit {
    text: String,
    caret: usize,
}

impl BodyEdit {
    fn new(text: &str) -> BodyEdit {
        BodyEdit {
            text: text.chars().take(MAX_BODY).collect(),
            caret: 0,
        }
    }

    fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    fn insert(&mut self, c: char) {
        if self.text.len() + c.len_utf8() > MAX_BODY {
            return;
        }
        self.text.insert(self.caret, c);
        self.caret += c.len_utf8();
    }

    fn before(&self) -> Option<usize> {
        self.text[..self.caret]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
    }

    fn after(&self) -> Option<usize> {
        self.text[self.caret..]
            .chars()
            .next()
            .map(|c| self.caret + c.len_utf8())
    }

    fn backspace(&mut self) {
        if let Some(i) = self.before() {
            self.text.replace_range(i..self.caret, "");
            self.caret = i;
        }
    }

    fn delete(&mut self) {
        if let Some(i) = self.after() {
            self.text.replace_range(self.caret..i, "");
        }
    }

    fn left(&mut self) {
        if let Some(i) = self.before() {
            self.caret = i;
        }
    }

    fn right(&mut self) {
        if let Some(i) = self.after() {
            self.caret = i;
        }
    }

    fn line_start(&self) -> usize {
        self.text[..self.caret]
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0)
    }

    fn line_end(&self) -> usize {
        self.text[self.caret..]
            .find('\n')
            .map(|i| self.caret + i)
            .unwrap_or(self.text.len())
    }

    fn home(&mut self) {
        self.caret = self.line_start();
    }

    fn end(&mut self) {
        self.caret = self.line_end();
    }

    fn up(&mut self) {
        let line = self.line_start();
        if line == 0 {
            return;
        }
        let prev_end = line - 1;
        let prev_start = self.text[..prev_end]
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        let col = self.text[line..self.caret].chars().count();
        let mut pos = prev_start;
        for (n, (i, _)) in self.text[prev_start..prev_end].char_indices().enumerate() {
            if n == col {
                break;
            }
            pos = prev_start
                + i
                + self.text[prev_start + i..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8);
        }
        if col == 0 {
            pos = prev_start;
        }
        self.caret = pos.min(prev_end);
    }

    fn down(&mut self) {
        let end = self.line_end();
        if end >= self.text.len() {
            return;
        }
        let next_start = end + 1;
        let next_end = self.text[next_start..]
            .find('\n')
            .map(|i| next_start + i)
            .unwrap_or(self.text.len());
        let col = self.text[self.line_start()..self.caret].chars().count();
        let mut pos = next_start;
        for (n, (i, c)) in self.text[next_start..next_end].char_indices().enumerate() {
            if n == col {
                break;
            }
            pos = next_start + i + c.len_utf8();
        }
        if col == 0 {
            pos = next_start;
        }
        self.caret = pos.min(next_end);
    }

    fn key(&mut self, key: Key) -> bool {
        match key {
            Key::Char(c) if !c.is_control() => {
                self.insert(c);
                true
            }
            Key::Char('\n') => {
                self.insert('\n');
                true
            }
            Key::Enter => {
                self.insert('\n');
                true
            }
            Key::Backspace => {
                self.backspace();
                true
            }
            Key::Delete => {
                self.delete();
                true
            }
            Key::Left => {
                self.left();
                true
            }
            Key::Right => {
                self.right();
                true
            }
            Key::Other(codes::HOME) => {
                self.home();
                true
            }
            Key::Other(codes::END) => {
                self.end();
                true
            }
            Key::Up => {
                self.up();
                true
            }
            Key::Down => {
                self.down();
                true
            }
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    To,
    Cc,
    Bcc,
    Subject,
    Body,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ComposeKind {
    New,
    Reply,
    ReplyAll,
    Forward,
}

struct Compose {
    kind: ComposeKind,
    to: TextField,
    cc: TextField,
    bcc: TextField,
    subject: TextField,
    show_cc: bool,
    show_bcc: bool,
    body: BodyEdit,
    focus: Field,
    attachments: Vec<PathBuf>,
    in_reply_to: String,
    references: String,
    sending: bool,
    error: Option<String>,
}

impl Compose {
    fn order(&self) -> Vec<Field> {
        let mut v = vec![Field::To];
        if self.show_cc {
            v.push(Field::Cc);
        }
        if self.show_bcc {
            v.push(Field::Bcc);
        }
        v.push(Field::Subject);
        v.push(Field::Body);
        v
    }

    fn next(&mut self) {
        let order = self.order();
        let pos = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        self.focus = order[(pos + 1) % order.len()];
    }

    fn field_mut(&mut self, f: Field) -> &mut TextField {
        match f {
            Field::To => &mut self.to,
            Field::Cc => &mut self.cc,
            Field::Bcc => &mut self.bcc,
            Field::Subject => &mut self.subject,
            Field::Body => &mut self.subject,
        }
    }

    fn is_empty(&self) -> bool {
        self.to.text().trim().is_empty()
            && self.cc.text().trim().is_empty()
            && self.bcc.text().trim().is_empty()
            && self.subject.text().trim().is_empty()
            && self.body.is_empty()
            && self.attachments.is_empty()
    }
}

enum Op {
    Folders {
        email: String,
    },
    Count {
        email: String,
        folder: Folder,
    },
    Headers {
        email: String,
        folder: String,
        start: u32,
        end: u32,
        append: bool,
    },
    BgCount {
        email: String,
    },
    BgHeaders {
        email: String,
        start: u32,
        end: u32,
    },
    FullHeader {
        email: String,
        folder: String,
        uid: u32,
    },
    Message {
        email: String,
        folder: String,
        uid: u32,
    },
    Seen {
        email: String,
        folder: String,
        uid: u32,
        seen: bool,
    },
    DeleteStore {
        email: String,
        folder: String,
        uid: u32,
    },
    DeleteExpunge {
        email: String,
        folder: String,
        uid: u32,
    },
    Send {
        email: String,
        path: PathBuf,
        recipients: Vec<String>,
    },
}

struct ActiveJob {
    op: Op,
    job: Job,
    out: PathBuf,
    lines: Vec<String>,
}

enum PickKind {
    SaveAttachment(usize),
    SaveAllAttachments,
    AddAttachments,
}

struct PendingPick {
    pick: Pick,
    kind: PickKind,
}

/// The app's options: the folder holding home, the curl to run, and where
/// passwords live.
pub struct Mail {
    home: PathBuf,
    curl: String,
    vault: Box<dyn Vault>,
    accounts: Vec<Account>,
    active: usize,
    passwords: HashMap<String, Vec<u8>>,
    pending_account: Option<Account>,
    pending_login_new: bool,
    screen: Screen,
    setup: SetupState,
    manual: ManualState,
    providers: Vec<ProviderChoice>,
    provider_list: List,
    accounts_list: List,
    folders: Vec<Folder>,
    folder_list: List,
    current_folder: Option<Folder>,
    messages: Vec<Meta>,
    msg_list: List,
    folder_count: u32,
    window_start: u32,
    has_older: bool,
    loading_list: bool,
    loading_more: bool,
    list_error: Option<String>,
    in_front: bool,
    background: bool,
    bg_timer: Option<Timer>,
    inbox_last_email: String,
    inbox_last_uid: Option<u32>,
    provider_alert: Option<Preset>,
    provider_alert_title: String,
    alert_unsupported: bool,
    msg: Option<MessageView>,
    links: Vec<String>,
    links_list: List,
    compose: Option<Compose>,
    compose_files_list: List,
    queue: VecDeque<Op>,
    active_job: Option<ActiveJob>,
    temp_seq: u64,
    pending_pick: Option<PendingPick>,
    pending_prompt: Option<(String, String)>,
    pending_store: Option<(String, String)>,
    keyring_watch: Option<Watch>,
    theme: Theme,
    width: i32,
}

impl Default for Mail {
    fn default() -> Self {
        Mail::new()
    }
}

impl Mail {
    pub fn new() -> Mail {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        Mail::with_vault(home, "curl", Box::new(KeyringVault::connect()))
    }

    pub fn with_home(home: PathBuf) -> Mail {
        Mail::with_vault(home, "curl", Box::new(KeyringVault::connect()))
    }

    pub fn with_curl(mut self, curl: impl Into<String>) -> Mail {
        self.curl = curl.into();
        self
    }

    pub fn with_vault(home: PathBuf, curl: &str, vault: Box<dyn Vault>) -> Mail {
        let theme = Theme::default();
        let width = content_width(&theme);
        Mail {
            home,
            curl: curl.to_string(),
            vault,
            accounts: Vec::new(),
            active: 0,
            passwords: HashMap::new(),
            pending_account: None,
            pending_login_new: false,
            screen: Screen::Setup,
            setup: SetupState::new(Screen::Setup),
            manual: ManualState::new(),
            providers: provider_choices(),
            provider_list: List::stopping(),
            accounts_list: List::stopping(),
            folders: Vec::new(),
            folder_list: List::stopping(),
            current_folder: None,
            messages: Vec::new(),
            msg_list: List::stopping(),
            folder_count: 0,
            window_start: 1,
            has_older: false,
            loading_list: false,
            loading_more: false,
            list_error: None,
            in_front: true,
            background: true,
            bg_timer: None,
            inbox_last_email: String::new(),
            inbox_last_uid: None,
            provider_alert: None,
            provider_alert_title: String::new(),
            alert_unsupported: false,
            msg: None,
            links: Vec::new(),
            links_list: List::stopping(),
            compose: None,
            compose_files_list: List::stopping(),
            queue: VecDeque::new(),
            active_job: None,
            temp_seq: 1,
            pending_pick: None,
            pending_prompt: None,
            pending_store: None,
            keyring_watch: None,
            theme,
            width,
        }
    }

    fn data_dir(&self) -> PathBuf {
        self.home.join(".local/share/cpz-mail")
    }

    fn cache_dir(&self) -> PathBuf {
        self.home.join(".cache/cpz-mail")
    }

    fn accounts_path(&self) -> PathBuf {
        self.data_dir().join("accounts.json")
    }

    fn active_account(&self) -> Option<&Account> {
        self.accounts.get(self.active)
    }

    fn active_account_cloned(&self) -> Option<Account> {
        self.accounts.get(self.active).cloned()
    }

    fn account_by_email(&self, email: &str) -> Option<Account> {
        self.accounts.iter().find(|a| a.email == email).cloned()
    }

    fn password(&self, email: &str) -> Option<String> {
        self.passwords
            .get(email)
            .map(|b| String::from_utf8_lossy(b).into_owned())
    }

    fn put_password(&mut self, email: &str, pass: &[u8]) {
        if let Some(old) = self.passwords.get_mut(email) {
            old.fill(0);
            *old = pass.to_vec();
        } else {
            self.passwords.insert(email.to_string(), pass.to_vec());
        }
    }

    fn drop_password(&mut self, email: &str) {
        if let Some(mut p) = self.passwords.remove(email) {
            p.fill(0);
        }
    }

    fn save_accounts(&self) {
        let _ = account::save(&self.accounts_path(), &self.accounts);
    }

    fn tmp_path(&mut self, ext: &str) -> PathBuf {
        let dir = self.cache_dir().join("tmp");
        let _ = fs::create_dir_all(&dir);
        let n = self.temp_seq;
        self.temp_seq += 1;
        dir.join(format!("{}-{n}.{ext}", std::process::id()))
    }

    fn message_path(&self, email: &str, folder: &str, uid: u32) -> PathBuf {
        let mut h = 0xcbf29ce484222325u64;
        for b in email.bytes().chain(folder.bytes()) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        self.cache_dir()
            .join("messages")
            .join(format!("{h:016x}"))
            .join(format!("{uid}.eml"))
    }

    fn now() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    fn reset_setup(&mut self, back: Screen) {
        self.setup = SetupState::new(back);
        self.manual = ManualState::new();
    }

    fn provider_summary(&self) -> (String, String, bool) {
        let email = self.setup.form.value(0).trim();
        let preset = self.current_preset(email);
        let name = preset.name.clone();
        let note = preset.note.clone();
        let app = preset.app_password;
        (name, note, app)
    }

    fn current_preset(&self, email: &str) -> Preset {
        match self.setup.provider.as_deref() {
            None | Some("auto") => Preset::detect(email),
            Some("other-tls") | Some("other-starttls") => Preset {
                id: "other".into(),
                name: "Other".into(),
                imap: provider::Server::new(
                    "imap.example.com",
                    if self.setup.manual_tls == Tls::StartTls {
                        143
                    } else {
                        993
                    },
                    self.setup.manual_tls,
                ),
                smtp: provider::Server::new(
                    "smtp.example.com",
                    if self.setup.manual_tls == Tls::StartTls {
                        587
                    } else {
                        465
                    },
                    self.setup.manual_tls,
                ),
                note: "Set the IMAP and SMTP servers by hand.".into(),
                app_password: false,
            },
            Some(id) => provider::by_id(id)
                .map(Preset::from_provider)
                .unwrap_or_else(|| Preset::detect(email)),
        }
    }

    fn is_manual(&self) -> bool {
        matches!(
            self.setup.provider.as_deref(),
            Some("other-tls") | Some("other-starttls")
        )
    }

    fn setup_back(&self) -> Screen {
        self.setup.back
    }

    fn start_login(&mut self, cx: &mut Cx) {
        self.setup.error = None;
        let email = self.setup.form.value(0).trim().to_string();
        let password = self.setup.form.value(1).to_string();
        if !provider::valid_email(&email) {
            self.setup.error = Some("Enter a full email address.".into());
            self.setup.form.error(0, "Enter a full email address");
            return;
        }
        if password.is_empty() {
            self.setup.error = Some("Enter the mailbox password.".into());
            self.setup.form.error(1, "Enter the mailbox password");
            return;
        }
        let preset = self.current_preset(&email);
        if self.is_manual() {
            self.screen = Screen::Manual;
            self.manual.error = None;
            self.manual.form.set(0, "");
            self.manual.form.set(1, "");
            return;
        }
        if provider::oauth_only(&preset.id) {
            self.setup.error = None;
            self.provider_alert = Some(preset);
            self.provider_alert_title = "Can't sign in".into();
            self.alert_unsupported = true;
            self.screen = Screen::ProviderAlert;
            return;
        }
        self.begin_login(email, password, &preset, cx);
    }

    fn begin_login(&mut self, email: String, password: String, preset: &Preset, cx: &mut Cx) {
        let account = Account::from_preset(&email, preset, None);
        self.put_password(&email, password.as_bytes());
        let mut pbytes = password.into_bytes();
        pbytes.fill(0);
        let was_existing = self
            .accounts
            .iter()
            .position(|a| a.email == email)
            .is_some();
        self.pending_account = Some(account);
        self.pending_login_new = !was_existing;
        self.setup.busy = true;
        self.queue.push_back(Op::Folders {
            email: email.clone(),
        });
        self.start_next(cx);
    }

    fn start_next(&mut self, cx: &mut Cx) {
        if self.active_job.is_some() {
            return;
        }
        loop {
            let Some(op) = self.queue.pop_front() else {
                return;
            };
            let email = match &op {
                Op::Folders { email }
                | Op::Count { email, .. }
                | Op::Headers { email, .. }
                | Op::BgCount { email }
                | Op::BgHeaders { email, .. }
                | Op::FullHeader { email, .. }
                | Op::Message { email, .. }
                | Op::Seen { email, .. }
                | Op::DeleteStore { email, .. }
                | Op::DeleteExpunge { email, .. }
                | Op::Send { email, .. } => email.clone(),
            };
            let Some(account) = self.account_by_email(&email).or_else(|| {
                self.pending_account
                    .as_ref()
                    .filter(|a| a.email == email)
                    .cloned()
            }) else {
                continue;
            };
            let Some(pass) = self.password(&email) else {
                continue;
            };
            let out = self.tmp_path("out");
            let config = match &op {
                Op::Folders { .. } => transport::imap_list_config(&account, &pass, &out),
                Op::Count { folder, .. } => {
                    transport::imap_count_config(&account, &pass, &folder.raw, &out)
                }
                Op::Headers {
                    folder, start, end, ..
                } => transport::imap_headers_config(&account, &pass, folder, *start, *end, &out),
                Op::BgCount { .. } => transport::imap_count_config(&account, &pass, "INBOX", &out),
                Op::BgHeaders { start, end, .. } => {
                    transport::imap_headers_config(&account, &pass, "INBOX", *start, *end, &out)
                }
                Op::FullHeader { folder, uid, .. } => {
                    transport::imap_message_config(&account, &pass, folder, *uid, &out)
                }
                Op::Message { folder, uid, .. } => {
                    transport::imap_message_config(&account, &pass, folder, *uid, &out)
                }
                Op::Seen {
                    folder, uid, seen, ..
                } => transport::imap_flag_config(&account, &pass, folder, *uid, *seen, &out),
                Op::DeleteStore { folder, uid, .. } => {
                    transport::imap_delete_store_config(&account, &pass, folder, *uid, &out)
                }
                Op::DeleteExpunge { folder, .. } => {
                    transport::imap_expunge_config(&account, &pass, folder, &out)
                }
                Op::Send {
                    path, recipients, ..
                } => transport::smtp_send_config(&account, &pass, &account.email, recipients, path),
            };
            let argv = [self.curl.as_str(), "--config", "-"];
            let mut input = config.into_bytes();
            let job = cx.spawn_with_input(&argv, &input);
            input.fill(0);
            self.active_job = Some(ActiveJob {
                op,
                job,
                out,
                lines: Vec::new(),
            });
            return;
        }
    }

    fn finish(&mut self, cx: &mut Cx, job: Job, event: JobEvent) {
        let Some(active) = self.active_job.as_ref() else {
            return;
        };
        if active.job != job {
            return;
        }
        match event {
            JobEvent::Line(line) => {
                if let Some(a) = self.active_job.as_mut()
                    && a.lines.len() < 40
                {
                    a.lines.push(line);
                }
            }
            JobEvent::Done(code) => {
                let active = self.active_job.take().unwrap_or_else(|| unreachable!());
                let out = fs::read(&active.out).unwrap_or_default();
                let _ = fs::remove_file(&active.out);
                self.handle_done(active.op, code, out, active.lines, cx);
                self.start_next(cx);
            }
            _ => {}
        }
    }

    fn handle_done(
        &mut self,
        op: Op,
        code: Option<i32>,
        out: Vec<u8>,
        lines: Vec<String>,
        cx: &mut Cx,
    ) {
        let ok = code == Some(0);
        if !ok {
            let err = transport::describe_error(&lines, code);
            self.handle_error(op, err, cx);
            return;
        }
        match op {
            Op::Folders { email } => {
                let text = String::from_utf8_lossy(&out);
                let mut folders = transport::parse_list(&text);
                if folders.is_empty() {
                    folders.push(Folder::inbox());
                }
                self.folders = folders;
                self.folder_list.set_len(self.folders.len());
                if let Some(account) = self.pending_account.take() {
                    let was_new = self.pending_login_new;
                    self.pending_login_new = false;
                    self.remember_password(&email, cx);
                    if was_new || !self.accounts.iter().any(|a| a.email == email) {
                        if let Some(slot) = self.accounts.iter_mut().find(|a| a.email == email) {
                            *slot = account.clone();
                        } else {
                            self.accounts.push(account.clone());
                        }
                    } else if let Some(slot) = self.accounts.iter_mut().find(|a| a.email == email) {
                        *slot = account.clone();
                    }
                    self.active = self
                        .accounts
                        .iter()
                        .position(|a| a.email == email)
                        .unwrap_or(0);
                    self.save_accounts();
                    cx.settings().set_str(KEY_ACCOUNT, &email);
                    self.setup.busy = false;
                    self.setup.form = Form::new().text("Email").password("Password");
                    self.current_folder = Some(Folder::inbox());
                    self.reset_list_window();
                    self.screen = Screen::List;
                    self.loading_list = true;
                    self.queue.push_back(Op::Count {
                        email,
                        folder: Folder::inbox(),
                    });
                    return;
                }
                if self.screen == Screen::Folders {
                    self.folder_list.select(0);
                }
            }
            Op::Count { email, folder } => {
                if !self.is_current(&email, &folder.raw) {
                    return;
                }
                let text = String::from_utf8_lossy(&out);
                let Some(count) = transport::parse_status_messages(&text) else {
                    self.loading_list = false;
                    self.list_error =
                        Some("The mail server sent an unexpected folder reply.".into());
                    cx.toast_tone(Tone::Critical, "Couldn't read the folder size.");
                    return;
                };
                if count == 0 {
                    self.messages.clear();
                    self.folder_count = 0;
                    self.window_start = 1;
                    self.has_older = false;
                    self.loading_list = false;
                    self.loading_more = false;
                    if folder.raw.eq_ignore_ascii_case("INBOX") {
                        self.inbox_last_email = email.clone();
                        self.inbox_last_uid = Some(0);
                    }
                    self.sync_list_len();
                    self.list_error = None;
                    return;
                }
                self.folder_count = count;
                let start = count.saturating_sub(MAX_LIST as u32 - 1).max(1);
                self.loading_list = true;
                self.loading_more = false;
                self.list_error = None;
                self.queue.push_back(Op::Headers {
                    email,
                    folder: folder.raw,
                    start,
                    end: count,
                    append: false,
                });
            }
            Op::Headers {
                email,
                folder,
                start,
                end: _,
                append,
            } => {
                let text = String::from_utf8_lossy(&out);
                let (mut rows, fallback) = transport::parse_fetch_envelopes(&text);
                if self.is_current(&email, &folder) {
                    rows.sort_by_key(|a| std::cmp::Reverse(a.uid));
                    if append {
                        self.messages.extend(rows);
                        self.messages.sort_by_key(|a| std::cmp::Reverse(a.uid));
                        self.messages.dedup_by_key(|a| a.uid);
                    } else {
                        self.messages = rows;
                    }
                    self.window_start = start;
                    self.has_older = start > 1;
                    self.loading_list = false;
                    self.loading_more = false;
                    self.list_error = None;
                    self.sync_list_len();
                    if folder.eq_ignore_ascii_case("INBOX")
                        && let Some(max_uid) = self.messages.iter().map(|m| m.uid).max()
                    {
                        let last = if self.inbox_last_email == email {
                            self.inbox_last_uid
                        } else {
                            None
                        };
                        self.inbox_last_email = email.clone();
                        self.inbox_last_uid = Some(last.map_or(max_uid, |l| l.max(max_uid)));
                    }
                }
                for uid in fallback.into_iter().take(MAX_LIST) {
                    self.queue.push_back(Op::FullHeader {
                        email: email.clone(),
                        folder: folder.clone(),
                        uid,
                    });
                }
            }
            Op::BgCount { email } => {
                if email
                    != self
                        .active_account()
                        .map(|a| a.email.as_str())
                        .unwrap_or("")
                {
                    return;
                }
                let text = String::from_utf8_lossy(&out);
                let Some(count) = transport::parse_status_messages(&text) else {
                    return;
                };
                if count == 0 {
                    return;
                }
                let start = count.saturating_sub(BG_FETCH - 1).max(1);
                self.queue.push_back(Op::BgHeaders {
                    email,
                    start,
                    end: count,
                });
            }
            Op::BgHeaders { email, .. } => {
                if email
                    != self
                        .active_account()
                        .map(|a| a.email.as_str())
                        .unwrap_or("")
                {
                    return;
                }
                let text = String::from_utf8_lossy(&out);
                let (mut rows, _fallback) = transport::parse_fetch_envelopes(&text);
                rows.sort_by_key(|a| std::cmp::Reverse(a.uid));
                let Some(max_uid) = rows.iter().map(|m| m.uid).max() else {
                    return;
                };
                let last = if self.inbox_last_email == email {
                    self.inbox_last_uid
                } else {
                    None
                };
                if let Some(last) = last {
                    let fresh: Vec<&Meta> =
                        rows.iter().filter(|m| m.uid > last && !m.seen).collect();
                    if !fresh.is_empty() && self.background && !self.in_front {
                        self.post_new_mail(&fresh, cx);
                    }
                    self.inbox_last_uid = Some(last.max(max_uid));
                } else {
                    self.inbox_last_uid = Some(max_uid);
                }
                self.inbox_last_email = email;
            }
            Op::FullHeader { email, folder, uid } => {
                let head = mime::parse_head(&out);
                if self.is_current(&email, &folder) {
                    let epoch = mime::parse_date(&head.date);
                    let meta = Meta {
                        uid,
                        seen: false,
                        size: out.len() as u64,
                        subject: head.subject,
                        from: head.from,
                        to: head.to,
                        date: head.date,
                        epoch,
                        message_id: head.message_id,
                    };
                    self.messages.retain(|m| m.uid != uid);
                    self.messages.push(meta);
                    self.messages.sort_by_key(|a| std::cmp::Reverse(a.uid));
                    self.sync_list_len();
                    self.loading_list = false;
                    self.loading_more = false;
                }
            }
            Op::Message { email, folder, uid } => {
                if !self.is_current(&email, &folder) {
                    return;
                }
                if out.len() as u64 > MAX_MESSAGE {
                    if let Some(v) = self.msg.as_mut() {
                        v.loading = false;
                        v.error = Some("This message is too large to open.".into());
                    }
                    return;
                }
                let parsed = mime::parse(&out);
                let raw_path = self.message_path(&email, &folder, uid);
                if let Some(parent) = raw_path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = fs::write(&raw_path, &out);
                let (mut doc, quote) = body_document(&parsed);
                let unread = self.messages.iter().any(|m| m.uid == uid && !m.seen);
                let Some(mut view) = self.msg.take() else {
                    return;
                };
                if !parsed.subject.trim().is_empty() {
                    view.meta.subject = parsed.subject.trim().to_string();
                }
                if !parsed.from.trim().is_empty() {
                    view.meta.from = parsed.from.clone();
                }
                if !parsed.to.trim().is_empty() {
                    view.meta.to = parsed.to.clone();
                }
                if !parsed.date.trim().is_empty() {
                    view.meta.date = parsed.date.clone();
                    view.meta.epoch = mime::parse_date(&parsed.date);
                }
                if !parsed.message_id.trim().is_empty() {
                    view.meta.message_id = parsed.message_id.clone();
                }
                if !doc.is_empty() {
                    prepend_message_header(&mut doc, &view.meta);
                }
                view.parsed = parsed;
                view.raw_path = raw_path;
                view.doc = doc;
                view.quote = quote;
                view.loading = false;
                view.error = None;
                view.scroll.set(0);
                view.layout.replace(None);
                view.attachments_list.set_len(view.parsed.attachments.len());
                view.attachments_list.select(0);
                self.links = view.doc.links.iter().map(|l| l.url.clone()).collect();
                self.links_list.set_len(self.links.len());
                if unread {
                    view.meta.seen = true;
                    if let Some(m) = self.messages.iter_mut().find(|m| m.uid == uid) {
                        m.seen = true;
                    }
                    self.queue.push_back(Op::Seen {
                        email,
                        folder,
                        uid,
                        seen: true,
                    });
                }
                self.msg = Some(view);
            }
            Op::Seen { .. } => {}
            Op::DeleteStore { email, folder, uid } => {
                self.queue
                    .push_back(Op::DeleteExpunge { email, folder, uid });
            }
            Op::DeleteExpunge { email, folder, uid } => {
                if self.is_current(&email, &folder) {
                    self.messages.retain(|m| m.uid != uid);
                    self.folder_count = self.folder_count.saturating_sub(1);
                    self.sync_list_len();
                    if self.msg.as_ref().is_some_and(|v| v.meta.uid == uid) {
                        self.msg = None;
                        self.screen = Screen::List;
                    }
                    cx.toast("Message deleted");
                }
            }
            Op::Send {
                email: _,
                path,
                recipients: _,
            } => {
                let _ = fs::remove_file(&path);
                if let Some(c) = self.compose.as_mut() {
                    c.sending = false;
                    c.error = None;
                }
                self.compose = None;
                self.screen = Screen::List;
                cx.toast("Message sent");
            }
        }
    }

    fn handle_error(&mut self, op: Op, err: String, cx: &mut Cx) {
        match op {
            Op::Folders { email } => {
                if let Some(account) = self.pending_account.take() {
                    self.pending_login_new = false;
                    self.drop_password(&email);
                    self.setup.busy = false;
                    self.setup.error = Some(err.clone());
                    let blocked = err.to_ascii_lowercase().contains("sign in");
                    let known = provider::by_id(&account.provider).map(Preset::from_provider);
                    if self.screen == Screen::Manual {
                        self.manual.error = Some(err.clone());
                        cx.toast_tone(Tone::Critical, &err);
                    } else if blocked && let Some(preset) = known {
                        self.provider_alert = Some(preset);
                        self.provider_alert_title = "Sign-in refused".into();
                        self.alert_unsupported = false;
                        self.screen = Screen::ProviderAlert;
                    } else {
                        cx.toast_tone(Tone::Critical, &err);
                    }
                } else {
                    cx.toast_tone(Tone::Critical, &err);
                }
            }
            Op::Count { .. } | Op::Headers { .. } => {
                self.loading_list = false;
                self.loading_more = false;
                self.list_error = Some(err.clone());
                cx.toast_tone(Tone::Critical, &err);
            }
            Op::BgCount { .. } | Op::BgHeaders { .. } => {}
            Op::FullHeader { .. } => {
                cx.toast_tone(Tone::Warning, &err);
            }
            Op::Message { .. } => {
                if let Some(v) = self.msg.as_mut() {
                    v.loading = false;
                    v.error = Some(err.clone());
                }
                cx.toast_tone(Tone::Critical, &err);
            }
            Op::Seen { .. } => {
                cx.toast_tone(Tone::Warning, &err);
            }
            Op::DeleteStore { .. } | Op::DeleteExpunge { .. } => {
                cx.toast_tone(Tone::Critical, &err);
            }
            Op::Send { path, .. } => {
                let _ = fs::remove_file(&path);
                if let Some(c) = self.compose.as_mut() {
                    c.sending = false;
                    c.error = Some(err.clone());
                }
                cx.toast_tone(Tone::Critical, &err);
            }
        }
    }

    fn is_current(&self, email: &str, folder: &str) -> bool {
        self.active_account().is_some_and(|a| a.email == email)
            && self
                .current_folder
                .as_ref()
                .is_some_and(|f| f.raw == folder)
    }

    fn start_bg_timer(&mut self, cx: &mut Cx) {
        if self.background && !self.in_front && self.bg_timer.is_none() {
            self.bg_timer = Some(cx.every(BG_INTERVAL_MS));
        }
    }

    fn stop_bg_timer(&mut self, cx: &mut Cx) {
        if let Some(t) = self.bg_timer.take() {
            cx.cancel(t);
        }
    }

    fn bg_poll(&mut self, cx: &mut Cx) {
        if !self.background || self.in_front {
            self.stop_bg_timer(cx);
            return;
        }
        if self.active_job.is_some() || !self.queue.is_empty() {
            return;
        }
        let Some(account) = self.active_account_cloned() else {
            return;
        };
        if self.password(&account.email).is_none() {
            return;
        }
        self.queue.push_back(Op::BgCount {
            email: account.email,
        });
        self.start_next(cx);
    }

    fn post_new_mail(&mut self, fresh: &[&Meta], cx: &mut Cx) {
        let n = fresh.len();
        let newest = fresh[0];
        let subj = if newest.subject.trim().is_empty() {
            "(no subject)".to_string()
        } else {
            one_line(newest.subject.trim(), 100)
        };
        let sender = mime::first_address(&newest.from);
        let who = if sender.name.is_empty() {
            sender.email
        } else {
            sender.name
        };
        let (title, body) = if n == 1 {
            (one_line(&who, 60), subj)
        } else {
            (
                format!("{n} new messages"),
                format!("{}: {subj}", one_line(&who, 32)),
            )
        };
        cx.post_with(
            NOTICE_TAG,
            &title,
            &body,
            Post {
                count: n as u32,
                ..Post::default()
            },
        );
    }

    fn sync_list_len(&mut self) {
        let len = self.messages.len() + usize::from(self.has_older);
        self.msg_list.set_len(len);
    }

    fn reset_list_window(&mut self) {
        self.messages.clear();
        self.folder_count = 0;
        self.window_start = 1;
        self.has_older = false;
        self.loading_list = false;
        self.loading_more = false;
        self.msg_list.set_len(0);
    }

    fn load_older(&mut self, cx: &mut Cx) {
        if self.loading_list || self.loading_more || !self.has_older || self.window_start <= 1 {
            return;
        }
        let (Some(account), Some(folder)) =
            (self.active_account_cloned(), self.current_folder.clone())
        else {
            return;
        };
        let end = self.window_start.saturating_sub(1);
        if end == 0 {
            self.has_older = false;
            self.sync_list_len();
            return;
        }
        let start = end.saturating_sub(MAX_LIST as u32 - 1).max(1);
        self.loading_more = true;
        self.queue.push_back(Op::Headers {
            email: account.email,
            folder: folder.raw,
            start,
            end,
            append: true,
        });
        self.start_next(cx);
    }

    fn load_current(&mut self, cx: &mut Cx) {
        let Some(account) = self.active_account_cloned() else {
            return;
        };
        let folder = self.current_folder.clone().unwrap_or_else(Folder::inbox);
        self.current_folder = Some(folder.clone());
        self.reset_list_window();
        self.list_error = None;
        self.loading_list = true;
        self.queue.push_back(Op::Folders {
            email: account.email.clone(),
        });
        self.queue.push_back(Op::Count {
            email: account.email,
            folder,
        });
        self.start_next(cx);
    }

    fn open_account(&mut self, index: usize, cx: &mut Cx) {
        if index >= self.accounts.len() {
            return;
        }
        self.active = index;
        let email = self.accounts[index].email.clone();
        self.stop_bg_timer(cx);
        self.inbox_last_email.clear();
        self.inbox_last_uid = None;
        cx.unpost(NOTICE_TAG);
        cx.settings().set_str(KEY_ACCOUNT, &email);
        self.current_folder = Some(Folder::inbox());
        match self.vault.lookup(&email) {
            Found::Value(v) => {
                self.put_password(&email, &v);
                self.msg = None;
                self.screen = Screen::List;
                self.load_current(cx);
            }
            Found::Locked(items) => {
                if self.unlock_keyring(&items, &email, cx) == Some(true) {
                    self.msg = None;
                    self.screen = Screen::List;
                    self.load_current(cx);
                }
            }
            Found::Missing | Found::Absent => {
                self.ask_password(&email, cx);
            }
        }
    }

    fn ask_password(&mut self, email: &str, cx: &mut Cx) {
        cx.ask(
            ask::PASSWORD,
            Dialog::password(&format!("Password for {email}"))
                .line("Stored in the keyring after this.")
                .yes("save"),
        );
        self.pending_prompt = Some((email.to_string(), "account".into()));
    }

    fn remember_password(&mut self, email: &str, cx: &mut Cx) {
        let pass = self.passwords.get(email).cloned().unwrap_or_default();
        match self.vault.store(email, &pass) {
            Ok(()) => {}
            Err(e) if e.to_ascii_lowercase().contains("lock") => match self.vault.unlock(&[]) {
                Ok(None) => {
                    if let Err(e) = self.vault.store(email, &pass) {
                        cx.toast_tone(Tone::Warning, &format!("Couldn't save the password: {e}"));
                    }
                }
                Ok(Some(prompt)) => {
                    if self.vault.ended(&prompt).is_none() {
                        self.pending_store = Some((email.to_string(), prompt));
                        if let Some(fd) = self.vault.fd() {
                            self.keyring_watch = Some(cx.watch(fd));
                        }
                    } else {
                        cx.toast_tone(Tone::Warning, "Couldn't save the password.");
                    }
                }
                Err(_) => cx.toast_tone(Tone::Warning, "Couldn't save the password."),
            },
            Err(e) => {
                cx.toast_tone(Tone::Warning, &format!("Couldn't save the password: {e}"));
            }
        }
    }

    /// Asks the keyring to unlock. Returns true when a password is already
    /// in hand, or a watch was set up.
    fn unlock_keyring(&mut self, items: &[String], email: &str, cx: &mut Cx) -> Option<bool> {
        match self.vault.unlock(items) {
            Ok(None) => match self.vault.lookup(email) {
                Found::Value(v) => {
                    self.put_password(email, &v);
                    Some(true)
                }
                _ => None,
            },
            Ok(Some(prompt)) => match self.vault.ended(&prompt) {
                Some(false) => match self.vault.lookup(email) {
                    Found::Value(v) => {
                        self.put_password(email, &v);
                        Some(true)
                    }
                    _ => None,
                },
                Some(true) => None,
                None => {
                    if let Some(fd) = self.vault.fd() {
                        self.keyring_watch = Some(cx.watch(fd));
                    }
                    self.pending_prompt = Some((email.to_string(), prompt));
                    Some(false)
                }
            },
            Err(_) => None,
        }
    }

    fn select_folder(&mut self, index: usize, cx: &mut Cx) {
        let Some(folder) = self.folders.get(index).cloned() else {
            return;
        };
        self.current_folder = Some(folder);
        self.screen = Screen::List;
        self.msg = None;
        self.reset_list_window();
        self.loading_list = true;
        self.list_error = None;
        if let Some(account) = self.active_account_cloned() {
            self.queue.push_back(Op::Count {
                email: account.email,
                folder: self.current_folder.clone().unwrap_or_else(Folder::inbox),
            });
            self.start_next(cx);
        }
    }

    fn open_message(&mut self, index: usize, cx: &mut Cx) {
        let Some(meta) = self.messages.get(index).cloned() else {
            return;
        };
        let Some(account) = self.active_account_cloned() else {
            return;
        };
        let Some(folder) = self.current_folder.clone() else {
            return;
        };
        self.msg = Some(MessageView::new(meta.clone()));
        self.screen = Screen::Message;
        self.queue.push_back(Op::Message {
            email: account.email,
            folder: folder.raw,
            uid: meta.uid,
        });
        self.start_next(cx);
    }

    fn reload_message(&mut self, cx: &mut Cx) {
        let (Some(view), Some(account), Some(folder)) = (
            self.msg.as_ref(),
            self.active_account_cloned(),
            self.current_folder.clone(),
        ) else {
            return;
        };
        let uid = view.meta.uid;
        self.queue.push_back(Op::Message {
            email: account.email,
            folder: folder.raw,
            uid,
        });
        if let Some(v) = self.msg.as_mut() {
            v.loading = true;
            v.error = None;
        }
        self.start_next(cx);
    }

    fn mark_message(&mut self, seen: bool, cx: &mut Cx) {
        let (Some(view), Some(account), Some(folder)) = (
            self.msg.as_ref(),
            self.active_account_cloned(),
            self.current_folder.clone(),
        ) else {
            return;
        };
        let uid = view.meta.uid;
        if let Some(m) = self.messages.iter_mut().find(|m| m.uid == uid) {
            m.seen = seen;
        }
        if let Some(v) = self.msg.as_mut() {
            v.meta.seen = seen;
        }
        self.queue.push_back(Op::Seen {
            email: account.email,
            folder: folder.raw,
            uid,
            seen,
        });
        self.start_next(cx);
        cx.toast(if seen { "Marked read" } else { "Marked unread" });
    }

    fn ask_delete(&mut self, cx: &mut Cx) {
        let Some(view) = self.msg.as_ref() else {
            return;
        };
        let subject = if view.meta.subject.trim().is_empty() {
            "this message".to_string()
        } else {
            format!("\"{}\"", one_line(&view.meta.subject, 36))
        };
        cx.ask(
            ask::DELETE,
            Dialog::confirm(
                &format!("Delete {subject}?"),
                "It moves out of this folder.",
            )
            .yes("delete")
            .danger()
            .hold(),
        );
    }

    fn delete_current(&mut self, cx: &mut Cx) {
        let (Some(view), Some(account), Some(folder)) = (
            self.msg.as_ref(),
            self.active_account_cloned(),
            self.current_folder.clone(),
        ) else {
            return;
        };
        let uid = view.meta.uid;
        self.queue.push_back(Op::DeleteStore {
            email: account.email,
            folder: folder.raw,
            uid,
        });
        self.start_next(cx);
    }

    fn open_attachment(&mut self, index: usize, cx: &mut Cx) {
        let Some(view) = self.msg.as_ref() else {
            return;
        };
        let Some(att) = view.parsed.attachments.get(index) else {
            return;
        };
        if att.size as u64 > MAX_ATTACHMENT {
            cx.toast_tone(Tone::Warning, "This attachment is too large to open.");
            return;
        }
        let raw = match fs::read(&view.raw_path) {
            Ok(b) => b,
            Err(e) => {
                cx.toast_tone(Tone::Critical, &format!("Couldn't read the message: {e}"));
                return;
            }
        };
        let bytes = mime::extract_attachment(&raw, att);
        let dir = self
            .cache_dir()
            .join("open")
            .join(view.meta.uid.to_string());
        let _ = fs::create_dir_all(&dir);
        let path = dir.join(&att.name);
        if let Err(e) = fs::write(&path, &bytes) {
            cx.toast_tone(
                Tone::Critical,
                &format!("Couldn't save the attachment: {e}"),
            );
            return;
        }
        cx.open_file(&path);
    }

    fn start_dir(&self, name: &str) -> PathBuf {
        let dir = self.home.join(name);
        if dir.is_dir() { dir } else { self.home.clone() }
    }

    fn ask_save_all_attachments(&mut self, cx: &mut Cx) {
        let Some(view) = self.msg.as_ref() else {
            return;
        };
        if view.parsed.attachments.is_empty() {
            return;
        }
        let spec = PickSpec::folder().starting_in(&self.start_dir("Downloads"));
        let pick = cx.pick(spec);
        self.pending_pick = Some(PendingPick {
            pick,
            kind: PickKind::SaveAllAttachments,
        });
    }

    fn unique_dest(dir: &Path, name: &str) -> PathBuf {
        let first = dir.join(name);
        if !first.exists() {
            return first;
        }
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
            _ => (name, String::new()),
        };
        for n in 2..1000 {
            let p = dir.join(format!("{stem} ({n}){ext}"));
            if !p.exists() {
                return p;
            }
        }
        dir.join(format!("{}-{}", std::process::id(), name))
    }

    fn save_all_attachments_to(&mut self, dir: &Path, cx: &mut Cx) {
        let Some(view) = self.msg.as_ref() else {
            return;
        };
        if view.parsed.attachments.is_empty() {
            return;
        }
        let raw = match fs::read(&view.raw_path) {
            Ok(b) => b,
            Err(e) => {
                cx.toast_tone(Tone::Critical, &format!("Couldn't read the message: {e}"));
                return;
            }
        };
        let mut saved = 0usize;
        for att in &view.parsed.attachments {
            if att.size as u64 > MAX_ATTACHMENT {
                cx.toast_tone(Tone::Warning, &format!("Skipped too large {}", att.name));
                continue;
            }
            let bytes = mime::extract_attachment(&raw, att);
            let path = Self::unique_dest(dir, &att.name);
            if let Err(e) = fs::write(&path, &bytes) {
                cx.toast_tone(Tone::Critical, &format!("Couldn't save {}: {e}", att.name));
                return;
            }
            saved += 1;
        }
        let word = if saved == 1 {
            "attachment"
        } else {
            "attachments"
        };
        cx.toast(&format!("Saved {saved} {word}"));
    }

    fn ask_save_attachment(&mut self, index: usize, cx: &mut Cx) {
        let Some(view) = self.msg.as_ref() else {
            return;
        };
        let Some(att) = view.parsed.attachments.get(index) else {
            return;
        };
        let spec = PickSpec::save(&att.name).starting_in(&self.start_dir("Downloads"));
        let pick = cx.pick(spec);
        self.pending_pick = Some(PendingPick {
            pick,
            kind: PickKind::SaveAttachment(index),
        });
    }

    fn save_attachment_to(&mut self, index: usize, path: &Path, cx: &mut Cx) {
        let Some(view) = self.msg.as_ref() else {
            return;
        };
        let Some(att) = view.parsed.attachments.get(index) else {
            return;
        };
        if att.size as u64 > MAX_ATTACHMENT {
            cx.toast_tone(Tone::Warning, "This attachment is too large to save.");
            return;
        }
        let raw = match fs::read(&view.raw_path) {
            Ok(b) => b,
            Err(e) => {
                cx.toast_tone(Tone::Critical, &format!("Couldn't read the message: {e}"));
                return;
            }
        };
        let bytes = mime::extract_attachment(&raw, att);
        if let Err(e) = fs::write(path, &bytes) {
            cx.toast_tone(Tone::Critical, &format!("Couldn't save the file: {e}"));
            return;
        }
        cx.toast(&format!("Saved {}", att.name));
    }

    fn copy_message_text(&mut self, cx: &mut Cx) {
        let Some(view) = self.msg.as_ref() else {
            return;
        };
        if view.doc.is_empty() {
            cx.toast("This message has no text.");
            return;
        }
        let mut text = String::new();
        let subject = view.meta.subject.trim();
        if !subject.is_empty() {
            text.push_str(&format!("Subject: {subject}\n"));
        }
        text.push_str(&doc_to_text(&view.doc));
        if text.trim().is_empty() {
            cx.toast("This message has no text.");
            return;
        }
        if cx.copy(text.trim_end().as_bytes()) {
            cx.toast("Message copied");
        }
    }

    fn start_compose(&mut self, kind: ComposeKind, cx: &mut Cx) {
        if self.active_account().is_none() {
            cx.toast_tone(Tone::Warning, "Add an account first.");
            return;
        }
        let own = self
            .active_account()
            .map(|a| a.email.clone())
            .unwrap_or_default();
        let mut c = Compose {
            kind,
            to: TextField::new(),
            cc: TextField::new(),
            bcc: TextField::new(),
            subject: TextField::new(),
            show_cc: false,
            show_bcc: false,
            body: BodyEdit::new(""),
            focus: Field::To,
            attachments: Vec::new(),
            in_reply_to: String::new(),
            references: String::new(),
            sending: false,
            error: None,
        };
        if kind != ComposeKind::New {
            let Some(view) = self.msg.as_ref() else {
                return;
            };
            let from = mime::first_address(if !view.parsed.reply_to.trim().is_empty() {
                &view.parsed.reply_to
            } else {
                &view.meta.from
            });
            let subject = view.meta.subject.trim();
            match kind {
                ComposeKind::New => {}
                ComposeKind::Reply | ComposeKind::ReplyAll => {
                    c.subject.set(&prefix_subject(subject, "Re: "));
                    let mut tos = vec![from.email.clone()];
                    if kind == ComposeKind::ReplyAll {
                        for addr in mime::parse_addresses(&view.meta.to)
                            .into_iter()
                            .chain(mime::parse_addresses(&view.parsed.cc))
                        {
                            if !addr.email.eq_ignore_ascii_case(&own)
                                && !tos.iter().any(|x| x.eq_ignore_ascii_case(&addr.email))
                            {
                                tos.push(addr.email);
                            }
                        }
                    }
                    c.to.set(&tos.join(", "));
                    c.in_reply_to = view.meta.message_id.clone();
                    if !view.parsed.references.trim().is_empty() {
                        c.references = view.parsed.references.clone();
                    }
                    if !view.meta.message_id.is_empty() {
                        if !c.references.is_empty() {
                            c.references.push(' ');
                        }
                        c.references.push_str(&view.meta.message_id);
                    }
                    let quoted = quote_lines(&view.quote);
                    let body = format!(
                        "\n\nOn {}, {} wrote:\n{}",
                        view.meta.date.trim(),
                        view.meta.from.trim(),
                        quoted
                    );
                    c.body = BodyEdit::new(&body);
                }
                ComposeKind::Forward => {
                    c.subject.set(&prefix_subject(subject, "Fwd: "));
                    let quoted = view.quote.clone();
                    let body = format!(
                        "\n\n---------- Forwarded message ----------\nFrom: {}\nDate: {}\nSubject: {}\nTo: {}\n\n{}",
                        view.meta.from, view.meta.date, view.meta.subject, view.meta.to, quoted
                    );
                    c.body = BodyEdit::new(&body);
                }
            }
        }
        self.compose = Some(c);
        self.screen = Screen::Compose;
    }

    fn discard_or_ask(&mut self, cx: &mut Cx) {
        let empty = self.compose.as_ref().is_none_or(Compose::is_empty);
        if empty {
            self.compose = None;
            self.screen = Screen::List;
            return;
        }
        cx.ask(
            ask::DISCARD,
            Dialog::confirm("Discard message?", "What you wrote will be lost.")
                .yes("discard")
                .danger()
                .hold(),
        );
    }

    fn send_compose(&mut self, cx: &mut Cx) {
        let Some(c) = self.compose.as_ref() else {
            return;
        };
        if c.sending {
            return;
        }
        let Some(account) = self.active_account_cloned() else {
            return;
        };
        let to = parse_recipients(c.to.text());
        if to.is_empty() {
            if let Some(c) = self.compose.as_mut() {
                c.error = Some("Add at least one recipient.".into());
                c.focus = Field::To;
            }
            cx.toast_tone(Tone::Warning, "Add at least one recipient.");
            return;
        }
        let mut invalid = to.iter().find(|r| !provider::valid_email(r)).cloned();
        let cc = parse_recipients(c.cc.text());
        let bcc = parse_recipients(c.bcc.text());
        if invalid.is_none() {
            invalid = cc
                .iter()
                .chain(bcc.iter())
                .find(|r| !provider::valid_email(r))
                .cloned();
        }
        if let Some(bad) = invalid {
            if let Some(c) = self.compose.as_mut() {
                c.error = Some(format!("Not an email address: {}", one_line(&bad, 32)));
            }
            cx.toast_tone(
                Tone::Warning,
                &format!("Check the address: {}", one_line(&bad, 32)),
            );
            return;
        }
        let mut attachments = Vec::new();
        let mut attachment_error = None;
        for path in &c.attachments {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "attachment.bin".into());
            match fs::read(path) {
                Ok(bytes) if bytes.len() as u64 <= MAX_ATTACHMENT => {
                    attachments.push(OutgoingAttachment { name, bytes });
                }
                Ok(_) => {
                    attachment_error = Some(format!("{} is too large.", name));
                    break;
                }
                Err(e) => {
                    attachment_error = Some(format!("Couldn't read {name}: {e}"));
                    break;
                }
            }
        }
        if let Some(err) = attachment_error {
            if let Some(c) = self.compose.as_mut() {
                c.error = Some(err.clone());
            }
            cx.toast_tone(Tone::Critical, &err);
            return;
        }
        let draft = Draft {
            from: account.email.clone(),
            to: c.to.text().to_string(),
            cc: c.cc.text().to_string(),
            bcc: c.bcc.text().to_string(),
            subject: c.subject.text().to_string(),
            body: c.body.text.clone(),
            in_reply_to: c.in_reply_to.clone(),
            references: c.references.clone(),
            attachments,
        };
        let eml = match mime::build_message(&draft, Self::now()) {
            Ok(b) => b,
            Err(e) => {
                if let Some(c) = self.compose.as_mut() {
                    c.error = Some(e.clone());
                }
                cx.toast_tone(Tone::Critical, &e);
                return;
            }
        };
        let path = self.tmp_path("eml");
        if let Err(e) = fs::write(&path, &eml) {
            cx.toast_tone(
                Tone::Critical,
                &format!("Couldn't prepare the message: {e}"),
            );
            return;
        }
        let mut recipients = to;
        recipients.extend(cc);
        recipients.extend(bcc);
        if let Some(c) = self.compose.as_mut() {
            c.sending = true;
            c.error = None;
        }
        self.queue.push_back(Op::Send {
            email: account.email,
            path,
            recipients,
        });
        self.start_next(cx);
    }

    fn add_compose_cc(&mut self) {
        if let Some(c) = self.compose.as_mut() {
            c.show_cc = true;
            c.focus = Field::Cc;
        }
    }

    fn add_compose_bcc(&mut self) {
        if let Some(c) = self.compose.as_mut() {
            c.show_bcc = true;
            c.focus = Field::Bcc;
        }
    }

    fn pick_compose_files(&mut self, cx: &mut Cx) {
        let spec = PickSpec::open().multiple().starting_in(&self.home);
        let pick = cx.pick(spec);
        self.pending_pick = Some(PendingPick {
            pick,
            kind: PickKind::AddAttachments,
        });
    }

    fn remove_last_attachment(&mut self, cx: &mut Cx) {
        if let Some(c) = self.compose.as_mut() {
            if let Some(path) = c.attachments.pop() {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                cx.toast(&format!("Removed {name}"));
            } else {
                cx.toast("No attached files");
            }
        }
    }

    fn open_compose_files(&mut self) {
        if let Some(c) = self.compose.as_ref() {
            self.compose_files_list.set_len(c.attachments.len());
            self.compose_files_list.select(0);
            self.screen = Screen::ComposeFiles;
        }
    }

    fn remove_selected_compose_file(&mut self, cx: &mut Cx) {
        let i = self.compose_files_list.selected();
        let mut removed = None;
        if let Some(c) = self.compose.as_mut()
            && i < c.attachments.len()
        {
            removed = Some(c.attachments.remove(i));
        }
        if let Some(path) = removed {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let n = self.compose.as_ref().map_or(0, |c| c.attachments.len());
            self.compose_files_list.set_len(n);
            cx.toast(&format!("Removed {name}"));
        }
    }

    fn scroll_by(&mut self, delta: isize) {
        let Some(v) = self.msg.as_ref() else {
            return;
        };
        let cur = v.scroll.get();
        let next = if delta < 0 {
            cur.saturating_sub(delta.unsigned_abs())
        } else {
            cur.saturating_add(delta as usize)
        };
        self.scroll_to(next);
    }

    fn scroll_to(&mut self, next: usize) {
        let Some(v) = self.msg.as_ref() else {
            return;
        };
        let max = self.max_first();
        v.scroll.set(next.min(max));
    }

    fn ensure_layout(&self) {
        let Some(v) = self.msg.as_ref() else {
            return;
        };
        let stale = v
            .layout
            .borrow()
            .as_ref()
            .is_none_or(|(w, _)| *w != self.width);
        if !stale {
            return;
        }
        let mut cache = v.layout.borrow_mut();
        *cache = Some((self.width, layout::layout(&v.doc, &self.theme, self.width)));
    }

    fn max_first(&self) -> usize {
        self.ensure_layout();
        let Some(v) = self.msg.as_ref() else {
            return 0;
        };
        let cache = v.layout.borrow();
        if let Some((_, lay)) = &*cache {
            layout::clamp_first(&lay.lines, v.visible_h.get(), usize::MAX)
        } else {
            0
        }
    }

    fn focus_next_link(&mut self) {
        self.ensure_layout();
        let Some(v) = self.msg.as_ref() else {
            return;
        };
        let picked = {
            let cache = v.layout.borrow();
            let Some((_, lay)) = &*cache else {
                return;
            };
            let visible = v.visible_h.get().max(1);
            let first = layout::clamp_first(&lay.lines, visible, v.scroll.get());
            let end = first + layout::rows_on_screen(&lay.lines, first, visible);
            let targets = layout::interactive_targets(&lay.lines);
            if targets.is_empty() {
                None
            } else {
                let current = v
                    .focus_link
                    .filter(|t| layout::target_on_screen(&lay.lines, first, end, *t));
                let idx = match current {
                    Some(cur) => targets
                        .iter()
                        .position(|(_, t)| *t == cur)
                        .map(|i| (i + 1) % targets.len())
                        .unwrap_or(0),
                    None => targets
                        .iter()
                        .position(|(l, _)| *l >= first && *l < end)
                        .or_else(|| targets.iter().position(|(l, _)| *l >= first))
                        .unwrap_or(0),
                };
                Some((targets[idx].1, targets[idx].0))
            }
        };
        let Some((target, line)) = picked else {
            if let Some(v) = self.msg.as_mut() {
                v.focus_link = None;
            }
            return;
        };
        if let Some(v) = self.msg.as_mut() {
            v.focus_link = Some(target);
        }
        self.scroll_to(line.saturating_sub(1));
    }

    fn activate_link(&mut self, target: LinkTarget, cx: &mut Cx) {
        let url = match self
            .msg
            .as_ref()
            .and_then(|v| {
                v.doc.links.get(match target {
                    LinkTarget::Link(i) => i,
                    LinkTarget::Media(i) => i,
                })
            })
            .map(|l| l.url.clone())
        {
            Some(u) => u,
            None => return,
        };
        self.activate_url(&url, cx);
    }

    fn activate_url(&mut self, url: &str, cx: &mut Cx) {
        let url = url.trim();
        if url.is_empty() {
            return;
        }
        if cx.copy(url.as_bytes()) {
            cx.toast("Link copied");
        } else {
            cx.toast_tone(Tone::Warning, "Couldn't copy link");
        }
    }

    fn copy_focused_link(&mut self, cx: &mut Cx) {
        let Some(target) = self.msg.as_ref().and_then(|v| v.focus_link) else {
            return;
        };
        self.activate_link(target, cx);
    }

    fn copy_selected_link(&mut self, cx: &mut Cx) {
        let i = self.links_list.selected();
        if let Some(url) = self.links.get(i).cloned() {
            self.activate_url(&url, cx);
        }
    }

    fn pending_prompt_answer(&mut self, email: String, answer: Answer, cx: &mut Cx) {
        if let Answer::Yes(pw) = answer {
            let mut bytes = pw.into_bytes();
            self.put_password(&email, &bytes);
            bytes.fill(0);
            self.remember_password(&email, cx);
            if self.active_account().is_some_and(|a| a.email == email) {
                self.screen = Screen::List;
                self.load_current(cx);
            }
        }
    }
}

/// The sender and date go at the top of the same scrolled document as the
/// body, as Web Reader's article does, so no fixed header eats the screen.
fn prepend_message_header(doc: &mut Doc, meta: &Meta) {
    let mut blocks = Vec::new();
    if !meta.from.trim().is_empty() {
        blocks.push(markdown::Block::Heading {
            level: 2,
            spans: vec![markdown::Inline {
                text: meta.from.trim().to_string(),
                style: markdown::Style {
                    bold: true,
                    ..Default::default()
                },
            }],
        });
    }
    let date = mime::short_date(meta.epoch, Mail::now());
    let date = if date.is_empty() {
        meta.date.trim().to_string()
    } else {
        date
    };
    let mut line = String::new();
    if !date.is_empty() {
        line.push_str(&date);
    }
    if !meta.to.trim().is_empty() {
        if !line.is_empty() {
            line.push_str(" · ");
        }
        line.push_str("To: ");
        line.push_str(meta.to.trim());
    }
    if !line.is_empty() {
        blocks.push(markdown::Block::Small(vec![line]));
    }
    blocks.append(&mut doc.blocks);
    doc.blocks = blocks;
}

/// The reader body: the text part always wins; HTML is rendered only when
/// there is no non-empty text part.
fn body_document(parsed: &Parsed) -> (Doc, String) {
    if let Some(text) = parsed.text.as_ref().filter(|t| !t.trim().is_empty()) {
        return (markdown::plain_doc(text), text.clone());
    }
    if let Some(html_src) = parsed.html.as_ref().filter(|h| !h.trim().is_empty()) {
        let (_, md) = html::html_mail_markdown(html_src, None);
        let doc = markdown::parse_markdown(&md, None);
        return (doc, md);
    }
    (Doc::default(), String::new())
}

fn spans_text(spans: &[markdown::Inline], links: &[markdown::Link]) -> String {
    let mut out = String::new();
    for span in spans {
        out.push_str(&span.text);
        if let Some(i) = span.style.link
            && let Some(link) = links.get(i)
            && !link.url.is_empty()
            && !span.text.contains(&link.url)
        {
            out.push_str(" (");
            out.push_str(&link.url);
            out.push(')');
        }
    }
    out
}

fn doc_to_text(doc: &Doc) -> String {
    let mut out = String::new();
    for block in &doc.blocks {
        match block {
            markdown::Block::Heading { spans, .. }
            | markdown::Block::Paragraph(spans)
            | markdown::Block::Quote(spans)
            | markdown::Block::ListItem { spans, .. } => {
                out.push_str(&spans_text(spans, &doc.links));
                out.push('\n');
            }
            markdown::Block::Code(s) => {
                out.push_str(s);
                out.push('\n');
            }
            markdown::Block::Spans(lines) => {
                for spans in lines {
                    out.push_str(&spans_text(spans, &doc.links));
                    out.push('\n');
                }
            }
            markdown::Block::Small(lines) => {
                for line in lines {
                    out.push_str(line);
                    out.push('\n');
                }
            }
            markdown::Block::Rule => out.push('\n'),
        }
        out.push('\n');
    }
    out.trim_end().to_string()
}

fn parse_recipients(s: &str) -> Vec<String> {
    let addrs = mime::parse_addresses(s);
    if !addrs.is_empty() {
        return addrs.into_iter().map(|a| a.email).collect();
    }
    s.split([',', ';'])
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

fn prefix_subject(subject: &str, prefix: &str) -> String {
    let s = subject.trim();
    if s.to_ascii_lowercase()
        .starts_with(&prefix.to_ascii_lowercase())
    {
        s.to_string()
    } else if s.is_empty() {
        prefix.trim().to_string()
    } else {
        format!("{prefix}{s}")
    }
}

fn quote_lines(text: &str) -> String {
    let mut out = String::new();
    for (i, line) in text.trim_end().lines().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str("> ");
        out.push_str(line);
    }
    if out.is_empty() {
        out.push_str("> ");
    }
    out
}

fn url_parts(url: &str) -> Vec<&str> {
    let Some(scheme) = url.find("://") else {
        return vec![url];
    };
    let host_start = scheme + 3;
    if let Some(rel) = url[host_start..].find('/') {
        let cut = host_start + rel;
        vec![&url[..cut], &url[cut..]]
    } else {
        vec![url]
    }
}

fn one_line(s: &str, max: usize) -> String {
    let s: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        s
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('\u{2026}');
        t
    }
}

fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} kB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn content_width(t: &Theme) -> i32 {
    (t.m.width - 2 * t.m.margin - 6).max(40)
}

fn icon_for_attachment(mime: &str, name: &str) -> &'static str {
    let m = mime.to_ascii_lowercase();
    let n = name.to_ascii_lowercase();
    if m.starts_with("image/") {
        "file-image"
    } else if m.starts_with("audio/") {
        "file-music"
    } else if m.starts_with("video/") {
        "file-video"
    } else if m.contains("pdf") || m.contains("zip") || m.contains("archive") || n.ends_with(".pdf")
    {
        "file-archive"
    } else if m.starts_with("text/") || n.ends_with(".txt") || n.ends_with(".md") {
        "file-text"
    } else {
        "file"
    }
}

fn folder_icon(role: Role) -> &'static str {
    match role {
        Role::Inbox => "mail",
        Role::Sent => "send",
        Role::Drafts => "pencil",
        Role::Trash => "trash-2",
        Role::Junk => "triangle-alert",
        Role::Archive => "package",
        Role::All => "mail",
        Role::Other => "folder",
    }
}

impl Drop for Mail {
    fn drop(&mut self) {
        for v in self.passwords.values_mut() {
            v.fill(0);
        }
        if let Some(c) = self.compose.as_mut() {
            c.body.text.clear();
        }
    }
}

impl Page for Mail {
    fn title(&self) -> &str {
        match self.screen {
            Screen::Setup => "Add account",
            Screen::Providers => "Provider",
            Screen::ProviderHelp => "Sign in help",
            Screen::Manual => "Servers",
            Screen::Accounts => "Accounts",
            Screen::ProviderAlert => self.provider_alert_title.as_str(),
            Screen::Folders => "Folders",
            Screen::List => self
                .current_folder
                .as_ref()
                .map(|f| f.name.as_str())
                .unwrap_or("Mail"),
            Screen::Message => match &self.msg {
                Some(v) if !v.meta.subject.trim().is_empty() => v.meta.subject.trim(),
                _ => "Message",
            },
            Screen::Attachments => "Attachments",
            Screen::Compose => match self.compose.as_ref().map(|c| c.kind) {
                Some(ComposeKind::Reply | ComposeKind::ReplyAll) => "Reply",
                Some(ComposeKind::Forward) => "Forward",
                _ => "New message",
            },
            Screen::ComposeFiles => "Files",
            Screen::Links => "Links",
        }
    }

    fn icon(&self) -> &str {
        match self.screen {
            Screen::Setup | Screen::Providers | Screen::ProviderHelp | Screen::Manual => "server",
            Screen::Accounts => "user",
            Screen::ProviderAlert => "mail",
            Screen::Folders => "folder",
            Screen::Message => "file-text",
            Screen::Attachments | Screen::ComposeFiles => "paperclip",
            Screen::Compose => "pencil",
            Screen::Links => "link",
            _ => APP_ICON,
        }
    }

    fn context(&self) -> Option<&str> {
        match self.screen {
            Screen::Setup | Screen::Manual => {
                if self.is_manual() {
                    Some("Manual servers")
                } else {
                    Some("Email and password")
                }
            }
            Screen::Providers => Some("Choose a preset"),
            Screen::ProviderHelp => Some("Servers and app password"),
            Screen::ProviderAlert => self.provider_alert.as_ref().map(|p| p.name.as_str()),
            Screen::List | Screen::Folders => self.active_account().map(|a| a.email.as_str()),
            Screen::Message => self.msg.as_ref().map(|v| v.meta.from.as_str()),
            _ => self.active_account().map(|a| a.email.as_str()),
        }
    }

    fn about(&self) -> &str {
        "Reads mail over IMAP and sends over SMTP. Passwords go in the keyring. Messages show text first, or HTML as clean text."
    }

    fn status(&self) -> Option<(&str, Tone)> {
        if self.compose.as_ref().is_some_and(|c| c.sending) {
            Some(("SEND", Tone::Info))
        } else if self.setup.busy {
            Some(("SIGN IN", Tone::Info))
        } else if self.active_job.is_some() || !self.queue.is_empty() {
            Some(("SYNC", Tone::Info))
        } else if self.loading_list {
            Some(("LOAD", Tone::Info))
        } else {
            None
        }
    }

    fn start(&mut self, cx: &mut Cx) {
        self.theme = *cx.theme();
        self.width = content_width(&self.theme);
        self.background = cx.settings().get_bool(BG_KEY).unwrap_or(true);
        self.in_front = true;
        self.accounts = account::load(&self.accounts_path());
        if self.accounts.is_empty() {
            self.screen = Screen::Setup;
            self.setup = SetupState::new(Screen::Setup);
            return;
        }
        let wanted = cx.settings().get_str(KEY_ACCOUNT).map(str::to_string);
        let index = wanted
            .and_then(|w| self.accounts.iter().position(|a| a.email == w))
            .unwrap_or(0);
        self.active = index;
        let email = self.accounts[index].email.clone();
        match self.vault.lookup(&email) {
            Found::Value(v) => {
                self.put_password(&email, &v);
                self.current_folder = Some(Folder::inbox());
                self.screen = Screen::List;
                self.load_current(cx);
            }
            Found::Locked(items) => {
                self.current_folder = Some(Folder::inbox());
                self.screen = Screen::List;
                self.loading_list = true;
                if self.unlock_keyring(&items, &email, cx) == Some(true) {
                    self.load_current(cx);
                } else if self.pending_prompt.is_none() {
                    self.ask_password(&email, cx);
                }
            }
            Found::Missing | Found::Absent => {
                self.current_folder = Some(Folder::inbox());
                self.screen = Screen::List;
                self.loading_list = true;
                self.ask_password(&email, cx);
            }
        }
    }

    fn bars(&self) -> Bars {
        if matches!(
            self.screen,
            Screen::Setup | Screen::Manual | Screen::Compose | Screen::ProviderAlert
        ) {
            let hints: Vec<(&str, &str)> = match self.screen {
                Screen::Setup => vec![("Esc", "back"), ("Tab", "next"), ("Enter", "sign in")],
                Screen::Manual => vec![("Esc", "back"), ("Tab", "next"), ("Enter", "sign in")],
                Screen::Compose => vec![("Esc", "cancel"), ("Tab", "next"), ("Fn+Enter", "send")],
                Screen::ProviderAlert => vec![("Esc", "close"), ("Enter", "ok")],
                _ => Vec::new(),
            };
            return Bars::top().hints(hints);
        }
        Bars::top()
    }

    fn typing(&self) -> bool {
        matches!(self.screen, Screen::Setup | Screen::Manual)
            || matches!(self.screen, Screen::Compose)
    }

    fn key(&mut self, key: Key, cx: &mut Cx) {
        match self.screen {
            Screen::Setup => {
                if self.setup.busy {
                    return;
                }
                if let Some(edit) = self.setup.form.key(key)
                    && edit == Edit::Submit
                {
                    self.start_login(cx);
                }
            }
            Screen::ProviderHelp => {}
            Screen::ProviderAlert => {
                if key == Key::Enter {
                    self.provider_alert = None;
                    self.alert_unsupported = false;
                    self.screen = Screen::Setup;
                }
            }
            Screen::Manual => {
                if self.setup.busy {
                    return;
                }
                if let Some(edit) = self.manual.form.key(key)
                    && edit == Edit::Submit
                {
                    self.manual.error = None;
                    let email = self.setup.form.value(0).trim().to_string();
                    let password = self.setup.form.value(1).to_string();
                    if !provider::valid_email(&email) {
                        self.manual.error = Some("Enter a full email address.".into());
                        self.manual.form.error(0, "Email was not complete");
                        return;
                    }
                    if password.is_empty() {
                        self.manual.error = Some("Enter the mailbox password.".into());
                        return;
                    }
                    let tls = self.setup.manual_tls;
                    let imap = self.manual.form.value(0).to_string();
                    let smtp = self.manual.form.value(1).to_string();
                    match Preset::manual(&email, &imap, &smtp, tls) {
                        Ok(preset) => {
                            self.begin_login(email, password, &preset, cx);
                        }
                        Err(e) => {
                            self.manual.error = Some(e.clone());
                            self.manual.form.error(0, &e);
                        }
                    }
                }
            }
            Screen::Providers => {
                if let Some(Action::Open(i)) = self.provider_list.key(key)
                    && let Some(choice) = self.providers.get(i)
                {
                    self.setup.provider = if choice.id == "auto" {
                        None
                    } else {
                        Some(choice.id.to_string())
                    };
                    if choice.id == "other-tls" {
                        self.setup.manual_tls = Tls::Implicit;
                    } else if choice.id == "other-starttls" {
                        self.setup.manual_tls = Tls::StartTls;
                    }
                    self.screen = Screen::Setup;
                }
            }
            Screen::Accounts => {
                if let Some(Action::Open(i)) = self.accounts_list.key(key) {
                    self.open_account(i, cx);
                }
            }
            Screen::Folders => {
                if let Some(Action::Open(i)) = self.folder_list.key(key) {
                    self.select_folder(i, cx);
                }
            }
            Screen::List => {
                if let Some(Action::Open(i)) = self.msg_list.key(key) {
                    if i < self.messages.len() {
                        self.open_message(i, cx);
                    } else if self.has_older && !self.loading_more {
                        self.load_older(cx);
                    }
                }
            }
            Screen::Message => match key {
                Key::Enter => {
                    if let Some(target) = self.msg.as_ref().and_then(|v| v.focus_link) {
                        self.activate_link(target, cx);
                    }
                }
                Key::Up => self.scroll_by(-1),
                Key::Down => self.scroll_by(1),
                Key::Other(codes::PAGEUP) => self.scroll_by(-6),
                Key::Other(codes::PAGEDOWN) => self.scroll_by(6),
                Key::Other(codes::HOME) => self.scroll_to(0),
                Key::Other(codes::END) => self.scroll_to(usize::MAX),
                _ => {}
            },
            Screen::Attachments => {
                let action = self.msg.as_mut().and_then(|v| v.attachments_list.key(key));
                if let Some(Action::Open(i)) = action {
                    self.open_attachment(i, cx);
                }
            }
            Screen::Compose => {
                if let Some(c) = self.compose.as_mut() {
                    if key == Key::Tab {
                        c.next();
                        return;
                    }
                    if key == Key::Enter && c.focus != Field::Body {
                        c.next();
                        return;
                    }
                    match c.focus {
                        Field::Body => {
                            let handled = c.body.key(key);
                            if handled {
                                c.error = None;
                            }
                        }
                        f => {
                            let submitted = c.field_mut(f).key(key) == Some(Edit::Submit);
                            if submitted {
                                c.next();
                            }
                            c.error = None;
                        }
                    }
                }
            }
            Screen::ComposeFiles => {
                if let Some(Action::Open(i)) = self.compose_files_list.key(key) {
                    let mut removed = false;
                    if let Some(c) = self.compose.as_mut()
                        && i < c.attachments.len()
                    {
                        c.attachments.remove(i);
                        removed = true;
                    }
                    if removed {
                        let n = self.compose.as_ref().map_or(0, |c| c.attachments.len());
                        self.compose_files_list.set_len(n);
                    }
                }
            }
            Screen::Links => {
                if let Some(Action::Open(i)) = self.links_list.key(key)
                    && let Some(url) = self.links.get(i).cloned()
                {
                    self.activate_url(&url, cx);
                }
            }
        }
    }

    fn back(&mut self, cx: &mut Cx) -> bool {
        match self.screen {
            Screen::Setup => {
                if self.accounts.is_empty() {
                    true
                } else {
                    self.screen = self.setup_back();
                    if self.screen == Screen::Setup {
                        self.screen = Screen::List;
                    }
                    false
                }
            }
            Screen::Providers => {
                self.screen = Screen::Setup;
                false
            }
            Screen::ProviderHelp => {
                self.screen = Screen::Setup;
                false
            }
            Screen::ProviderAlert => {
                self.provider_alert = None;
                self.alert_unsupported = false;
                self.screen = Screen::Setup;
                false
            }
            Screen::Manual => {
                self.screen = Screen::Setup;
                false
            }
            Screen::Accounts => {
                self.screen = if self.current_folder.is_some() {
                    Screen::List
                } else {
                    Screen::Folders
                };
                false
            }
            Screen::Folders => {
                if self.current_folder.is_some() {
                    self.screen = Screen::List;
                    false
                } else {
                    true
                }
            }
            Screen::List => true,
            Screen::Message => {
                if self
                    .msg
                    .as_mut()
                    .is_some_and(|v| v.focus_link.take().is_some())
                {
                    return false;
                }
                self.msg = None;
                self.screen = Screen::List;
                false
            }
            Screen::Attachments => {
                self.screen = Screen::Message;
                false
            }
            Screen::Compose => {
                self.discard_or_ask(cx);
                false
            }
            Screen::ComposeFiles => {
                self.screen = Screen::Compose;
                false
            }
            Screen::Links => {
                self.screen = Screen::Message;
                false
            }
        }
    }

    fn can_back(&self) -> bool {
        match self.screen {
            Screen::Setup => !self.accounts.is_empty(),
            Screen::List => false,
            Screen::Folders => self.current_folder.is_some(),
            _ => true,
        }
    }

    fn commands(&self, c: &mut Commands) {
        match self.screen {
            Screen::Setup => {
                c.group("Account");
                c.add(
                    Command::action(cmd::PROVIDER, "Choose provider")
                        .keys("Ctrl+p")
                        .opens(),
                );
                c.add(
                    Command::action(cmd::SIGN_IN_HELP, "Sign-in help")
                        .keys("Ctrl+h")
                        .opens(),
                );
            }
            Screen::List => {
                c.group("Mail");
                c.add(
                    Command::action(cmd::COMPOSE, "Compose")
                        .chip(6, "pencil", "Compose")
                        .opens(),
                );
                c.add(
                    Command::action(cmd::FOLDERS, "Folders")
                        .chip(5, "folder", "Folders")
                        .opens(),
                );
                c.add(Command::action(cmd::REFRESH, "Reload").keys("r").chip(
                    7,
                    "refresh-cw",
                    "Reload",
                ));
                c.add(Command::action(cmd::ACCOUNTS, "Accounts").keys("a").opens());
                c.add(
                    Command::action(cmd::LOAD_MORE, "Load older")
                        .keys("m")
                        .enabled(self.has_older && !self.loading_more && !self.loading_list),
                );
                c.group("Background");
                c.add(
                    Command::toggle(cmd::BACKGROUND, "Check mail in background", self.background)
                        .keys("b"),
                );
            }
            Screen::Folders => {
                c.group("Folders");
                c.add(
                    Command::action(cmd::COMPOSE, "Compose")
                        .chip(6, "pencil", "Compose")
                        .opens(),
                );
                c.add(
                    Command::action(cmd::ACCOUNTS, "Accounts")
                        .keys("a")
                        .chip(5, "user", "Accounts")
                        .opens(),
                );
                c.add(
                    Command::action(cmd::REFRESH, "Reload folders")
                        .keys("r")
                        .chip(7, "refresh-cw", "Reload"),
                );
            }
            Screen::Accounts => {
                c.group("Accounts");
                c.add(
                    Command::action(cmd::ADD_ACCOUNT, "Add account")
                        .keys("n")
                        .chip(5, "plus", "Add")
                        .opens(),
                );
                c.add(
                    Command::action(cmd::REMOVE_ACCOUNT, "Remove account")
                        .keys("d")
                        .chip(7, "trash-2", "Remove"),
                );
            }
            Screen::Message => {
                c.group("Message");
                c.add(
                    Command::action(cmd::COPY_TEXT, "Copy message")
                        .keys("y")
                        .chip(5, "copy", "Copy"),
                );
                c.add(
                    Command::action(cmd::ATTACHMENTS, "Attachments")
                        .chip(6, "paperclip", "Files")
                        .keys("t")
                        .enabled(
                            self.msg
                                .as_ref()
                                .is_some_and(|v| !v.parsed.attachments.is_empty()),
                        )
                        .opens(),
                );
                c.add(
                    Command::action(cmd::REPLY, "Reply")
                        .chip(7, "corner-down-left", "Reply")
                        .keys("R")
                        .opens(),
                );
                c.add(Command::action(cmd::FORWARD, "Forward").keys("F").opens());
                c.add(
                    Command::action(cmd::REPLY_ALL, "Reply all")
                        .keys("a")
                        .opens(),
                );
                c.add(
                    Command::action(
                        cmd::MARK,
                        if self.msg.as_ref().is_some_and(|v| v.meta.seen) {
                            "Mark unread"
                        } else {
                            "Mark read"
                        },
                    )
                    .keys("U"),
                );
                c.add(
                    Command::action(cmd::DELETE, "Delete")
                        .keys("d")
                        .confirm()
                        .enabled(self.msg.as_ref().is_some_and(|v| !v.loading)),
                );
                c.add(
                    Command::action(cmd::LINKS, "Links")
                        .keys("l")
                        .enabled(!self.links.is_empty())
                        .opens(),
                );
                c.add(
                    Command::action(cmd::SAVE, "Save attachments")
                        .keys("s")
                        .enabled(
                            self.msg
                                .as_ref()
                                .is_some_and(|v| !v.parsed.attachments.is_empty()),
                        ),
                );
                c.add(
                    Command::action(cmd::COPY_LINK, "Copy link")
                        .keys("u")
                        .enabled(self.msg.as_ref().is_some_and(|v| v.focus_link.is_some())),
                );
                c.add(Command::action(cmd::REFRESH, "Reload message").keys("r"));
                c.add(
                    Command::action(cmd::SCROLL_UP, "Scroll up")
                        .keys("f")
                        .keys_only()
                        .repeats(),
                );
                c.add(
                    Command::action(cmd::SCROLL_DOWN, "Scroll down")
                        .keys("x")
                        .keys_only()
                        .repeats(),
                );
                c.add(
                    Command::action(cmd::PAGE_UP, "A screen up")
                        .keys("pgup")
                        .keys_only(),
                );
                c.add(
                    Command::action(cmd::PAGE_DOWN, "A screen down")
                        .keys("pgdn")
                        .keys_only(),
                );
                c.add(Command::action(cmd::TOP, "Top").keys("home").keys_only());
                c.add(
                    Command::action(cmd::BOTTOM, "Bottom")
                        .keys("end")
                        .keys_only(),
                );
                c.add(
                    Command::action(cmd::NEXT_LINK, "Next link")
                        .keys("tab")
                        .enabled(!self.links.is_empty()),
                );
            }
            Screen::Attachments => {
                c.group("Attachments");
                c.add(
                    Command::action(cmd::OPEN_ATTACHMENT, "Open attachment")
                        .keys("enter")
                        .keys_only(),
                );
                c.add(
                    Command::action(cmd::SAVE, "Save as")
                        .keys("s")
                        .chip(6, "download", "Save"),
                );
                c.add(
                    Command::action(cmd::SAVE_ALL, "Save all")
                        .keys("A")
                        .enabled(
                            self.msg
                                .as_ref()
                                .is_some_and(|v| !v.parsed.attachments.is_empty()),
                        ),
                );
            }
            Screen::Compose => {
                c.group("Message");
                c.add(
                    Command::action(cmd::SEND, "Send")
                        .keys("Fn+Enter")
                        .hint("send"),
                );
                c.add(
                    Command::action(cmd::ADD_FILE, "Add file")
                        .keys("Ctrl+o")
                        .hint("attach"),
                );
                c.add(
                    Command::action(cmd::COMPOSE_FILES, "Attached files")
                        .keys("Ctrl+l")
                        .opens()
                        .enabled(
                            self.compose
                                .as_ref()
                                .is_some_and(|c| !c.attachments.is_empty()),
                        ),
                );
                c.add(
                    Command::action(cmd::REMOVE_FILE, "Remove last file")
                        .keys("Ctrl+d")
                        .enabled(
                            self.compose
                                .as_ref()
                                .is_some_and(|c| !c.attachments.is_empty()),
                        ),
                );
                c.add(
                    Command::action(cmd::ADD_CC, "Add Cc")
                        .keys("Ctrl+k")
                        .enabled(self.compose.as_ref().is_some_and(|c| !c.show_cc)),
                );
                c.add(
                    Command::action(cmd::ADD_BCC, "Add Bcc")
                        .keys("Ctrl+b")
                        .enabled(self.compose.as_ref().is_some_and(|c| !c.show_bcc)),
                );
            }
            Screen::ComposeFiles => {
                c.group("Files");
                c.add(
                    Command::action(cmd::REMOVE_FILE, "Remove file")
                        .keys("del")
                        .chip(6, "trash-2", "Remove"),
                );
            }
            Screen::Links => {
                c.group("Links");
                c.add(Command::action(cmd::COPY_LINK, "Copy link").chip(6, "copy", "Copy"));
            }
            _ => {}
        }
    }

    fn command(&mut self, id: u32, _step: Step, cx: &mut Cx) {
        if id == cmd::SAVE {
            match self.screen {
                Screen::Attachments => {
                    let i = self
                        .msg
                        .as_ref()
                        .map_or(0, |v| v.attachments_list.selected());
                    self.ask_save_attachment(i, cx);
                    return;
                }
                Screen::Message => {
                    let n = self.msg.as_ref().map_or(0, |v| v.parsed.attachments.len());
                    if n == 1 {
                        self.ask_save_attachment(0, cx);
                    } else if n > 1 {
                        self.ask_save_all_attachments(cx);
                    }
                    return;
                }
                _ => {}
            }
        }
        match id {
            cmd::PROVIDER => {
                self.screen = Screen::Providers;
                let cur = self.setup.provider.as_deref().unwrap_or("auto");
                if let Some(i) = self.providers.iter().position(|p| p.id == cur) {
                    self.provider_list.select(i);
                }
                self.provider_list.set_len(self.providers.len());
            }
            cmd::SIGN_IN_HELP => {
                self.screen = Screen::ProviderHelp;
            }
            cmd::COMPOSE => self.start_compose(ComposeKind::New, cx),
            cmd::REFRESH => match self.screen {
                Screen::List => {
                    self.loading_list = true;
                    self.list_error = None;
                    if let Some(account) = self.active_account_cloned()
                        && let Some(folder) = self.current_folder.clone()
                    {
                        self.reset_list_window();
                        self.queue.push_back(Op::Count {
                            email: account.email,
                            folder,
                        });
                        self.start_next(cx);
                    }
                }
                Screen::Folders => {
                    if let Some(account) = self.active_account_cloned() {
                        self.queue.push_back(Op::Folders {
                            email: account.email,
                        });
                        self.start_next(cx);
                    }
                }
                Screen::Message => self.reload_message(cx),
                _ => {}
            },
            cmd::FOLDERS => {
                if self.folders.is_empty()
                    && let Some(account) = self.active_account_cloned()
                {
                    self.queue.push_back(Op::Folders {
                        email: account.email,
                    });
                    self.start_next(cx);
                } else {
                    self.folder_list.set_len(self.folders.len());
                }
                self.screen = Screen::Folders;
            }
            cmd::ACCOUNTS => {
                self.accounts_list.set_len(self.accounts.len());
                self.accounts_list.select(self.active);
                self.screen = Screen::Accounts;
            }
            cmd::ADD_ACCOUNT => {
                self.reset_setup(Screen::Accounts);
                self.screen = Screen::Setup;
            }
            cmd::REMOVE_ACCOUNT => {
                if let Some(a) = self.accounts.get(self.accounts_list.selected()) {
                    cx.ask(
                        ask::REMOVE_ACCOUNT,
                        Dialog::confirm(
                            &format!("Remove {}?", a.email),
                            "Its settings and saved password go from this device.",
                        )
                        .yes("remove")
                        .danger()
                        .hold(),
                    );
                }
            }
            cmd::REPLY => self.start_compose(ComposeKind::Reply, cx),
            cmd::REPLY_ALL => self.start_compose(ComposeKind::ReplyAll, cx),
            cmd::FORWARD => self.start_compose(ComposeKind::Forward, cx),
            cmd::ATTACHMENTS => {
                if let Some(v) = self.msg.as_mut() {
                    v.attachments_list.select(0);
                    self.screen = Screen::Attachments;
                }
            }
            cmd::MARK => {
                let seen = self.msg.as_ref().is_some_and(|v| v.meta.seen);
                self.mark_message(!seen, cx);
            }
            cmd::DELETE => self.ask_delete(cx),
            cmd::LINKS => {
                self.links_list.set_len(self.links.len());
                self.links_list.select(0);
                self.screen = Screen::Links;
            }
            cmd::COPY_TEXT => self.copy_message_text(cx),
            cmd::COPY_LINK => match self.screen {
                Screen::Links => self.copy_selected_link(cx),
                _ => self.copy_focused_link(cx),
            },
            cmd::SAVE_ALL => self.ask_save_all_attachments(cx),
            cmd::SCROLL_UP => self.scroll_by(-1),
            cmd::SCROLL_DOWN => self.scroll_by(1),
            cmd::PAGE_UP => self.scroll_by(-6),
            cmd::PAGE_DOWN => self.scroll_by(6),
            cmd::TOP => self.scroll_to(0),
            cmd::BOTTOM => self.scroll_to(usize::MAX),
            cmd::NEXT_LINK => self.focus_next_link(),
            cmd::OPEN_ATTACHMENT => {
                let i = self
                    .msg
                    .as_ref()
                    .map_or(0, |v| v.attachments_list.selected());
                self.open_attachment(i, cx);
            }
            cmd::SEND => self.send_compose(cx),
            cmd::ADD_FILE => self.pick_compose_files(cx),
            cmd::ADD_CC => self.add_compose_cc(),
            cmd::ADD_BCC => self.add_compose_bcc(),
            cmd::REMOVE_FILE => match self.screen {
                Screen::Compose => self.remove_last_attachment(cx),
                Screen::ComposeFiles => self.remove_selected_compose_file(cx),
                _ => {}
            },
            cmd::COMPOSE_FILES => self.open_compose_files(),
            cmd::LOAD_MORE => self.load_older(cx),
            cmd::BACKGROUND => {
                self.background = !self.background;
                cx.settings().set_bool(BG_KEY, self.background);
                if self.background {
                    self.start_bg_timer(cx);
                    cx.toast("Checking mail in background");
                } else {
                    self.stop_bg_timer(cx);
                    cx.unpost(NOTICE_TAG);
                    cx.toast("Background check off");
                }
            }
            _ => {}
        }
    }

    fn answer(&mut self, id: u32, answer: Answer, cx: &mut Cx) {
        match (id, answer) {
            (ask::DISCARD, Answer::Yes(_)) => {
                self.compose = None;
                self.screen = Screen::List;
            }
            (ask::DISCARD, Answer::No) => {}
            (ask::DISCARD, _) => {
                self.compose = None;
                self.screen = Screen::List;
            }
            (ask::DELETE, Answer::Yes(_)) => self.delete_current(cx),
            (ask::REMOVE_ACCOUNT, Answer::Yes(_)) => {
                let i = self
                    .accounts_list
                    .selected()
                    .min(self.accounts.len().saturating_sub(1));
                if self.accounts.is_empty() {
                    return;
                }
                let removed = self.accounts.remove(i);
                self.drop_password(&removed.email);
                let _ = self.vault.delete(&removed.email);
                self.save_accounts();
                self.accounts_list.set_len(self.accounts.len());
                if self.accounts.is_empty() {
                    self.reset_setup(Screen::Accounts);
                    self.screen = Screen::Setup;
                    self.active = 0;
                    self.folders.clear();
                    self.messages.clear();
                    self.current_folder = None;
                    self.msg = None;
                    cx.settings().remove(KEY_ACCOUNT);
                } else {
                    let next = i.min(self.accounts.len() - 1);
                    self.open_account(next, cx);
                }
            }
            (ask::PASSWORD, Answer::Yes(pw)) => {
                if let Some((email, _)) = self.pending_prompt.take() {
                    self.pending_prompt_answer(email, Answer::Yes(pw), cx);
                }
            }
            (ask::PASSWORD, Answer::No) => {
                if let Some((email, _)) = self.pending_prompt.take() {
                    self.loading_list = false;
                    self.reset_setup(Screen::List);
                    self.setup.form.set(0, &email);
                    self.screen = Screen::Setup;
                }
            }
            _ => {}
        }
    }

    fn picked(&mut self, pick: Pick, paths: Option<Vec<PathBuf>>, cx: &mut Cx) {
        let Some(pending) = self.pending_pick.take() else {
            return;
        };
        if pending.pick != pick {
            self.pending_pick = Some(pending);
            return;
        }
        match pending.kind {
            PickKind::SaveAttachment(i) => {
                if let Some(paths) = paths
                    && let Some(path) = paths.first()
                {
                    self.save_attachment_to(i, path, cx);
                }
            }
            PickKind::SaveAllAttachments => {
                if let Some(paths) = paths
                    && let Some(dir) = paths.first()
                {
                    self.save_all_attachments_to(dir, cx);
                }
            }
            PickKind::AddAttachments => {
                if let Some(paths) = paths {
                    if let Some(c) = self.compose.as_mut() {
                        for p in paths {
                            if !c.attachments.contains(&p) {
                                c.attachments.push(p);
                            }
                        }
                    }
                    let n = self.compose.as_ref().map_or(0, |c| c.attachments.len());
                    cx.toast(&format!("{n} attached"));
                }
            }
        }
    }

    fn ready(&mut self, watch: Watch, cx: &mut Cx) {
        if self.keyring_watch != Some(watch) {
            return;
        }
        if let Some((email, prompt)) = self.pending_store.clone()
            && let Some(dismissed) = self.vault.ended(&prompt)
        {
            if self.keyring_watch.take().is_some() {
                cx.unwatch(watch);
            }
            self.pending_store = None;
            if dismissed {
                cx.toast_tone(
                    Tone::Warning,
                    "The password wasn't saved. It will be asked again next time.",
                );
            } else {
                let pass = self.passwords.get(&email).cloned().unwrap_or_default();
                if let Err(e) = self.vault.store(&email, &pass) {
                    cx.toast_tone(Tone::Warning, &format!("Couldn't save the password: {e}"));
                }
            }
            return;
        }
        if let Some((email, prompt)) = self.pending_prompt.clone()
            && let Some(dismissed) = self.vault.ended(&prompt)
        {
            if self.keyring_watch.take().is_some() {
                cx.unwatch(watch);
            }
            if !dismissed {
                if let Found::Value(v) = self.vault.lookup(&email) {
                    self.put_password(&email, &v);
                    self.pending_prompt = None;
                    if self.active_account().is_some_and(|a| a.email == email) {
                        self.current_folder = Some(Folder::inbox());
                        self.screen = Screen::List;
                        self.load_current(cx);
                    }
                }
            } else {
                self.pending_prompt = None;
                self.ask_password(&email, cx);
            }
        }
    }

    fn job(&mut self, job: Job, event: JobEvent, cx: &mut Cx) {
        self.finish(cx, job, event);
    }

    fn pointer(&mut self, e: &Pointer, cx: &mut Cx) -> bool {
        if self.screen != Screen::Message {
            return false;
        }
        match e.kind {
            PointerKind::Press => {
                let hit = self.msg.as_ref().and_then(|v| {
                    v.link_rects
                        .borrow()
                        .iter()
                        .rev()
                        .find(|(r, _)| r.contains(e.x, e.y))
                        .map(|(_, id)| *id)
                });
                if let Some(target) = hit {
                    if let Some(v) = self.msg.as_mut() {
                        v.focus_link = Some(target);
                    }
                    self.activate_link(target, cx);
                    return true;
                }
            }
            PointerKind::Wheel(n) => {
                self.scroll_by(n as isize);
                return true;
            }
            _ => {}
        }
        false
    }

    fn timer(&mut self, timer: Timer, cx: &mut Cx) {
        if self.bg_timer == Some(timer) {
            self.bg_poll(cx);
        }
    }

    fn front(&mut self, front: bool, cx: &mut Cx) {
        self.in_front = front;
        if front {
            self.stop_bg_timer(cx);
            cx.unpost(NOTICE_TAG);
        } else {
            self.start_bg_timer(cx);
        }
    }

    fn stop(&mut self, cx: &mut Cx) {
        self.stop_bg_timer(cx);
        if let Some(w) = self.keyring_watch.take() {
            cx.unwatch(w);
        }
        if let Some(a) = self.active_job.take() {
            let _ = fs::remove_file(&a.out);
        }
        if let Some(c) = self.compose.as_mut() {
            c.body.text.clear();
        }
        for v in self.passwords.values_mut() {
            v.fill(0);
        }
    }

    fn draw(&self, ui: &mut Ui) {
        match self.screen {
            Screen::Setup => self.draw_setup(ui),
            Screen::Providers => self.draw_providers(ui),
            Screen::ProviderHelp => self.draw_provider_help(ui),
            Screen::Manual => self.draw_manual(ui),
            Screen::Accounts => self.draw_accounts(ui),
            Screen::ProviderAlert => self.draw_provider_alert(ui),
            Screen::Folders => self.draw_folders(ui),
            Screen::List => self.draw_list(ui),
            Screen::Message => self.draw_message(ui),
            Screen::Attachments => self.draw_attachments(ui),
            Screen::Compose => self.draw_compose(ui),
            Screen::ComposeFiles => self.draw_compose_files(ui),
            Screen::Links => self.draw_links(ui),
        }
    }
}

impl Mail {
    fn draw_setup(&self, ui: &mut Ui) {
        ui.form(&self.setup.form);
        let theme = *ui.theme();
        let text = if self.setup.busy {
            "Signing in…".to_string()
        } else if let Some(err) = &self.setup.error {
            err.clone()
        } else {
            let (name, note, _) = self.provider_summary();
            format!("{name}: {note}")
        };
        let color = if self.setup.error.is_some() && !self.setup.busy {
            theme.c.critical
        } else {
            theme.c.muted
        };
        let rest = ui.rest();
        if rest.h >= theme.m.note_h {
            let (x, w) = ui.column();
            let y = rest.y + (theme.m.note_h + theme.f.small.cap()) / 2;
            theme
                .f
                .small
                .draw_elided(ui.canvas(), x, y, &text, w, color);
        }
    }

    fn draw_provider_help(&self, ui: &mut Ui) {
        let theme = *ui.theme();
        let email = self.setup.form.value(0).trim().to_string();
        let p = self.current_preset(&email);
        ui.styled(
            &format!("{} sign-in", p.name),
            theme.f.body_bold,
            theme.m.text_h,
            theme.c.fg,
        );
        ui.styled(
            &format!(
                "IMAP {}:{} {}",
                p.imap.host,
                p.imap.port,
                p.imap.tls.label()
            ),
            theme.f.small,
            theme.m.note_h,
            theme.c.muted,
        );
        ui.styled(
            &format!(
                "SMTP {}:{} {}",
                p.smtp.host,
                p.smtp.port,
                p.smtp.tls.label()
            ),
            theme.f.small,
            theme.m.note_h,
            theme.c.muted,
        );
        ui.space(theme.m.block_gap / 2);
        ui.styled(&p.note, theme.f.small, theme.m.note_h, theme.c.fg);
    }

    fn draw_providers(&self, ui: &mut Ui) {
        let cur = self.setup.provider.as_deref().unwrap_or("auto");
        let rows: Vec<Row> = self
            .providers
            .iter()
            .map(|p| Row::pick(p.name, p.id == cur).icon(p.icon).plain())
            .collect();
        ui.list(&self.provider_list, &rows);
    }

    fn draw_manual(&self, ui: &mut Ui) {
        let theme = *ui.theme();
        let email = self.setup.form.value(0).trim().to_string();
        let line = format!("Account: {email}");
        let (x, w) = ui.column();
        let r = ui.take(theme.m.note_h);
        let y = r.y + (theme.m.note_h + theme.f.small.cap()) / 2;
        theme
            .f
            .small
            .draw_elided(ui.canvas(), x, y, &line, w, theme.c.muted);
        ui.form(&self.manual.form);
        let (text, color) = if let Some(err) = &self.manual.error {
            (err.clone(), theme.c.critical)
        } else {
            (
                "Use host or host:port; ports default by TLS scheme.".to_string(),
                theme.c.muted,
            )
        };
        let rest = ui.rest();
        if rest.h >= theme.m.note_h {
            let (x, w) = ui.column();
            let y = rest.y + (theme.m.note_h + theme.f.small.cap()) / 2;
            theme
                .f
                .small
                .draw_elided(ui.canvas(), x, y, &text, w, color);
        }
    }

    fn draw_accounts(&self, ui: &mut Ui) {
        let notes: Vec<String> = self
            .accounts
            .iter()
            .map(|a| format!("{} · {}", a.provider_name, a.imap.host))
            .collect();
        let rows: Vec<Row> = self
            .accounts
            .iter()
            .enumerate()
            .map(|(i, a)| {
                Row::pick(&a.email, i == self.active)
                    .note(&notes[i])
                    .icon("user")
                    .plain()
            })
            .collect();
        if rows.is_empty() {
            ui.message("user", "No accounts yet.");
        } else {
            ui.list(&self.accounts_list, &rows);
        }
    }

    fn draw_provider_alert(&self, ui: &mut Ui) {
        let Some(p) = self.provider_alert.as_ref() else {
            return;
        };
        let t = *ui.theme();
        let a = ui.area();
        let card_w = (a.w - 2 * t.m.dialog_margin).max(120);
        let card_x = a.x + (a.w - card_w) / 2;
        let inner_w = card_w - 2 * t.m.card_inset;
        let url = provider::app_password_url(&p.id);
        let title = if self.alert_unsupported {
            format!("{} sign-in", p.name)
        } else if p.app_password || url.is_some() {
            format!("{} app password", p.name)
        } else {
            format!("{} sign-in", p.name)
        };
        let mut lines: Vec<(String, Color)> = Vec::new();
        if self.alert_unsupported {
            for line in gh0st_ui::text::fold(t.f.small, "Can't sign in with a password.", inner_w) {
                lines.push((line, t.c.critical));
            }
            for line in gh0st_ui::text::fold(t.f.small, &p.note, inner_w) {
                lines.push((line, t.c.soft()));
            }
        } else {
            for line in gh0st_ui::text::fold(t.f.small, "Sign-in was refused.", inner_w) {
                lines.push((line, t.c.critical));
            }
        }
        if self.alert_unsupported {
            // The provider note above explains the block.
        } else if let Some(url) = url {
            for line in gh0st_ui::text::fold(t.f.small, "Create an app password at", inner_w) {
                lines.push((line, t.c.soft()));
            }
            let parts = url_parts(url);
            for part in parts {
                for line in gh0st_ui::text::fold(t.f.small, part, inner_w) {
                    lines.push((line, t.c.accent));
                }
            }
            for line in gh0st_ui::text::fold(t.f.small, "Then paste it as the password.", inner_w) {
                lines.push((line, t.c.soft()));
            }
        } else {
            for line in gh0st_ui::text::fold(t.f.small, &p.note, inner_w) {
                lines.push((line, t.c.soft()));
            }
        }
        let title_h = t.m.text_h;
        let line_h = t.f.small.line.max(14);
        let card_h = t.m.card_pad * 2 + title_h + t.m.card_gap + lines.len() as i32 * line_h;
        let card_h = card_h.min(a.h);
        let r = Rect::new(card_x, a.y + (a.h - card_h).max(0) / 2, card_w, card_h);
        let canvas = ui.canvas();
        canvas.round_rect(r, t.m.card_r, t.c.surface);
        canvas.stroke_round_rect(r, t.m.card_r, t.c.accent);
        let x = r.x + t.m.card_inset;
        let mut y = r.y + t.m.card_pad;
        let base = y + (title_h + t.f.body_bold.cap()) / 2;
        t.f.body_bold.draw(canvas, x, base, &title, t.c.fg);
        y += title_h + t.m.card_gap;
        for (line, color) in &lines {
            let base = y + (line_h + t.f.small.cap()) / 2;
            t.f.small.draw(canvas, x, base, line, *color);
            y += line_h;
        }
    }

    fn draw_folders(&self, ui: &mut Ui) {
        if self.folders.is_empty() {
            ui.message("folder", "Loading folders…");
            return;
        }
        let rows: Vec<Row> = self
            .folders
            .iter()
            .map(|f| {
                let selected = self.current_folder.as_ref().is_some_and(|c| c.raw == f.raw);
                Row::link(&f.name)
                    .value(if selected { "open" } else { "" })
                    .icon(folder_icon(f.role))
                    .plain()
            })
            .collect();
        ui.list(&self.folder_list, &rows);
    }

    fn draw_list(&self, ui: &mut Ui) {
        if let Some(err) = &self.list_error
            && self.messages.is_empty()
        {
            ui.notice(
                "triangle-alert",
                Some(Tone::Critical),
                "Couldn't open this folder",
                err,
                &[("r", "retry")],
            );
            return;
        }
        if self.loading_list && self.messages.is_empty() {
            ui.message("mail", "Loading messages…");
            return;
        }
        if self.messages.is_empty() && !self.has_older {
            ui.message("mail", "No messages here.");
            return;
        }
        let now = Mail::now();
        let labels: Vec<String> = self
            .messages
            .iter()
            .map(|m| {
                let a = mime::first_address(&m.from);
                if a.name.is_empty() { a.email } else { a.name }
            })
            .collect();
        let subjects: Vec<String> = self
            .messages
            .iter()
            .map(|m| {
                if m.subject.trim().is_empty() {
                    "(no subject)".to_string()
                } else {
                    one_line(&m.subject, 80)
                }
            })
            .collect();
        let dates: Vec<String> = self
            .messages
            .iter()
            .map(|m| mime::short_date(m.epoch, now))
            .collect();
        let mut rows: Vec<Row> = self
            .messages
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let row = Row::info(&labels[i], &dates[i]).note(&subjects[i]);
                if m.seen {
                    row.blank().plain()
                } else {
                    row.icon("mail").plain()
                }
            })
            .collect();
        if self.has_older {
            let label = if self.loading_more {
                "Loading older…"
            } else {
                "Load older"
            };
            let row = Row::link(label).icon("arrow-down-wide-narrow").plain();
            rows.push(if self.loading_more { row.dim() } else { row });
        }
        ui.list(&self.msg_list, &rows);
    }

    fn draw_message(&self, ui: &mut Ui) {
        let Some(v) = self.msg.as_ref() else {
            ui.message("file-text", "Message closed.");
            return;
        };
        let theme = *ui.theme();
        if v.loading {
            ui.message("mail", "Loading message…");
            return;
        }
        if let Some(err) = &v.error {
            ui.notice(
                "triangle-alert",
                Some(Tone::Critical),
                "Couldn't open this message",
                err,
                &[("r", "retry")],
            );
            return;
        }
        if v.doc.is_empty() {
            ui.message("file-text", "This message has no text.");
            return;
        }
        let area = ui.rest();
        let (x, _) = ui.column();
        let r = Rect::new(x, area.y, self.width, (area.h - theme.m.margin_v).max(1));
        v.visible_h.set(r.h);
        self.ensure_layout();
        let cache = v.layout.borrow();
        let Some((_, lay)) = &*cache else {
            return;
        };
        let first = layout::clamp_first(&lay.lines, r.h, v.scroll.get());
        if first != v.scroll.get() {
            v.scroll.set(first);
        }
        *v.link_rects.borrow_mut() = layout::link_hits(&lay.lines, first, x, r);
        layout::draw(
            ui.canvas(),
            &theme,
            &lay.lines,
            first,
            x,
            r,
            true,
            v.focus_link,
            None,
        );
    }

    fn draw_attachments(&self, ui: &mut Ui) {
        let Some(v) = self.msg.as_ref() else {
            return;
        };
        if v.parsed.attachments.is_empty() {
            ui.message("paperclip", "No attachments.");
            return;
        }
        let details: Vec<(String, String)> = v
            .parsed
            .attachments
            .iter()
            .map(|a| (a.name.clone(), format_size(a.size as u64)))
            .collect();
        let rows: Vec<Row> = v
            .parsed
            .attachments
            .iter()
            .enumerate()
            .map(|(i, a)| {
                Row::link(&details[i].0)
                    .value(&details[i].1)
                    .note(&a.mime)
                    .icon(icon_for_attachment(&a.mime, &a.name))
                    .plain()
            })
            .collect();
        ui.list(&v.attachments_list, &rows);
    }

    fn draw_compose(&self, ui: &mut Ui) {
        let Some(c) = self.compose.as_ref() else {
            return;
        };
        let theme = *ui.theme();
        let x = ui.area().x + theme.m.margin + 3;
        let w = content_width(&theme);
        let label_w = theme.f.small_bold.measure("Subject") + 5;
        let mut y = ui.area().y + theme.m.margin_v;
        let field_h = theme.m.field_h;
        {
            let canvas = ui.canvas();
            let r = Rect::new(x - 3, y, w + 6, field_h);
            draw_inline_field(
                canvas,
                &theme,
                r,
                "To",
                label_w,
                c.to.text(),
                c.to.caret(),
                c.focus == Field::To,
                "name@example.com",
            );
            y += field_h + COMPOSE_GAP;
            if c.show_cc {
                let r = Rect::new(x - 3, y, w + 6, field_h);
                draw_inline_field(
                    canvas,
                    &theme,
                    r,
                    "Cc",
                    label_w,
                    c.cc.text(),
                    c.cc.caret(),
                    c.focus == Field::Cc,
                    "optional",
                );
                y += field_h + COMPOSE_GAP;
            }
            if c.show_bcc {
                let r = Rect::new(x - 3, y, w + 6, field_h);
                draw_inline_field(
                    canvas,
                    &theme,
                    r,
                    "Bcc",
                    label_w,
                    c.bcc.text(),
                    c.bcc.caret(),
                    c.focus == Field::Bcc,
                    "optional",
                );
                y += field_h + COMPOSE_GAP;
            }
            let r = Rect::new(x - 3, y, w + 6, field_h);
            draw_inline_field(
                canvas,
                &theme,
                r,
                "Subject",
                label_w,
                c.subject.text(),
                c.subject.caret(),
                c.focus == Field::Subject,
                "Subject",
            );
            y += field_h + COMPOSE_GAP;
        }
        if !c.attachments.is_empty() {
            let names: Vec<String> = c
                .attachments
                .iter()
                .map(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "file".into())
                })
                .collect();
            let line = format!("Files ({}): {}", names.len(), names.join(", "));
            let r = Rect::new(x, y, w, theme.m.note_h);
            let base = r.y + (theme.m.note_h + theme.f.small.cap()) / 2;
            theme
                .f
                .small
                .draw_elided(ui.canvas(), r.x, base, &line, r.w, theme.c.muted);
            y += theme.m.note_h;
        }
        if let Some(err) = &c.error {
            let r = Rect::new(x, y, w, theme.m.note_h);
            let base = r.y + (theme.m.note_h + theme.f.small.cap()) / 2;
            theme
                .f
                .small
                .draw_elided(ui.canvas(), r.x, base, err, r.w, theme.c.critical);
            y += theme.m.note_h;
        }
        let rest_h = (ui.area().bottom() - theme.m.margin_v - y).max(24);
        let r = Rect::new(x - 3, y, w + 6, rest_h);
        let canvas = ui.canvas();
        canvas.round_rect(r, theme.m.radius, theme.c.bg);
        let edge = if c.focus == Field::Body {
            theme.c.accent
        } else {
            theme.c.border
        };
        canvas.stroke_round_rect(r, theme.m.radius, edge);
        let inner = Rect::new(r.x + 6, r.y + 3, r.w - 12, r.h - 6);
        draw_body_edit(canvas, &theme, inner, &c.body, c.focus == Field::Body);
    }

    fn draw_compose_files(&self, ui: &mut Ui) {
        let Some(c) = self.compose.as_ref() else {
            return;
        };
        if c.attachments.is_empty() {
            ui.message("paperclip", "No attached files.");
            return;
        }
        let names: Vec<String> = c
            .attachments
            .iter()
            .map(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.to_string_lossy().into_owned())
            })
            .collect();
        let rows: Vec<Row> = names
            .iter()
            .map(|n| Row::text(n).icon("file").plain())
            .collect();
        ui.list(&self.compose_files_list, &rows);
    }

    fn draw_links(&self, ui: &mut Ui) {
        if self.links.is_empty() {
            ui.message("link", "No links in this message.");
            return;
        }
        let shown: Vec<String> = self.links.iter().map(|u| one_line(u, 120)).collect();
        let rows: Vec<Row> = shown
            .iter()
            .map(|u| Row::text(u).icon("link").plain())
            .collect();
        ui.list(&self.links_list, &rows);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_inline_field(
    canvas: &mut Canvas,
    t: &Theme,
    r: Rect,
    label: &str,
    label_w: i32,
    text: &str,
    caret: usize,
    focused: bool,
    placeholder: &str,
) {
    canvas.round_rect(r, t.m.radius, t.c.bg);
    let edge = if focused { t.c.accent } else { t.c.border };
    canvas.stroke_round_rect(r, t.m.radius, edge);
    let lcolor = if focused { t.c.accent } else { t.c.muted };
    let base = r.y + (r.h + t.f.small_bold.cap()) / 2;
    t.f.small_bold.draw(canvas, r.x + 6, base, label, lcolor);
    let tx = r.x + 6 + label_w;
    let tw = (r.right() - 6 - tx).max(0);
    let f = t.f.body;
    let tbase = r.y + (r.h + f.cap()) / 2;
    if text.is_empty() {
        let color = t.c.muted;
        f.draw_elided(canvas, tx, tbase, placeholder, tw, color);
        if focused {
            draw_caret(canvas, t, tx, r.y + 4, r.h - 8, true);
        }
        return;
    }
    if focused {
        let (shown, caret_dx) = fit_caret(f, text, caret, tw - t.m.caret_w - t.m.caret_gap);
        let _ = f.draw(canvas, tx, tbase, &shown, t.c.fg);
        draw_caret(canvas, t, tx + caret_dx, r.y + 4, r.h - 8, true);
    } else {
        f.draw_elided(canvas, tx, tbase, text, tw, t.c.fg);
    }
}

fn fit_caret(f: gh0st_app::gfx::Font, text: &str, caret: usize, width: i32) -> (String, i32) {
    let width = width.max(8);
    let caret = caret.min(text.len());
    let mut start = 0usize;
    while start < caret && f.measure(&text[start..caret]) > width {
        let next = text[start..]
            .char_indices()
            .nth(1)
            .map(|(i, _)| start + i)
            .unwrap_or(text.len());
        start = next;
    }
    let mut end = text.len();
    while end > caret && f.measure(&text[start..end]) > width {
        end -= text[end - 1..]
            .chars()
            .next_back()
            .map_or(1, char::len_utf8);
    }
    let shown = text[start..end].to_string();
    let dx = f.measure(&text[start..caret]);
    (shown, dx)
}

fn draw_caret(canvas: &mut Canvas, t: &Theme, x: i32, y: i32, h: i32, on: bool) {
    if on {
        canvas.fill(Rect::new(x, y, t.m.caret_w, h), t.c.accent);
    }
}

fn wrap_edit(font: gh0st_app::gfx::Font, text: &str, width: i32) -> Vec<(usize, usize)> {
    let width = width.max(8);
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut line_w = 0i32;
    let mut i = 0usize;
    while i <= bytes.len() {
        if i == bytes.len() {
            out.push((start, i));
            break;
        }
        let c = text[i..].chars().next().unwrap_or('\u{fffd}');
        if c == '\n' {
            out.push((start, i));
            i += 1;
            start = i;
            line_w = 0;
            if i == bytes.len() {
                out.push((start, i));
                break;
            }
            continue;
        }
        let adv = font.measure(c.encode_utf8(&mut [0u8; 4]));
        if i > start && line_w + adv > width {
            out.push((start, i));
            start = i;
            line_w = 0;
        }
        line_w += adv;
        i += c.len_utf8();
    }
    if out.is_empty() {
        out.push((0, 0));
    }
    out
}

fn draw_body_edit(canvas: &mut Canvas, t: &Theme, r: Rect, body: &BodyEdit, focused: bool) {
    let f = t.f.body;
    let lines = wrap_edit(f, &body.text, r.w);
    let line_h = t.m.text_h.max(f.line);
    let visible = (r.h / line_h).max(1) as usize;
    let caret = body.caret.min(body.text.len());
    let caret_line = lines
        .iter()
        .position(|(a, b)| caret >= *a && caret <= *b)
        .unwrap_or(lines.len().saturating_sub(1));
    let first = if caret_line >= visible {
        caret_line + 1 - visible
    } else {
        0
    };
    let clip = canvas.clip();
    let clip_r = r.intersect(&clip);
    canvas.set_clip(clip_r);
    for (row, idx) in (first..lines.len()).take(visible).enumerate() {
        let (a, b) = lines[idx];
        let y = r.y + row as i32 * line_h;
        let base = y + (line_h + f.cap()) / 2;
        let s = &body.text[a..b];
        let _ = f.draw(canvas, r.x, base, s, t.c.fg);
        if focused && idx == caret_line {
            let before = &body.text[a..caret.min(b)];
            let cx = r.x + f.measure(before);
            draw_caret(canvas, t, cx, y + 1, (line_h - 2).max(4), true);
        }
    }
    canvas.set_clip(clip);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_part_wins_over_html() {
        let parsed = Parsed {
            text: Some("Plain text wins".into()),
            html: Some("<h1>HTML loses</h1>".into()),
            ..Parsed::default()
        };
        let (doc, quote) = body_document(&parsed);
        assert_eq!(quote, "Plain text wins");
        assert!(matches!(
            doc.blocks.first(),
            Some(markdown::Block::Spans(_))
        ));
    }

    #[test]
    fn html_is_rendered_when_there_is_no_text() {
        let parsed = Parsed {
            html: Some(
                "<html><body><h1>Title</h1><p>See <a href=\"https://example.com\">here</a>.</p></body></html>"
                    .into(),
            ),
            ..Parsed::default()
        };
        let (doc, quote) = body_document(&parsed);
        assert!(
            quote.contains("See [here](https://example.com)."),
            "{quote}"
        );
        assert_eq!(doc.links.len(), 1);
        assert_eq!(doc.links[0].url, "https://example.com");
    }

    #[test]
    fn the_inbox_is_the_root_with_no_back_arrow() {
        let mut m = Mail::with_vault(
            PathBuf::from("/tmp"),
            "curl",
            Box::new(crate::vault::MemoryVault::new()),
        );
        m.screen = Screen::List;
        assert!(!m.can_back());
        m.screen = Screen::Message;
        assert!(m.can_back());
        m.screen = Screen::Folders;
        m.current_folder = Some(Folder::inbox());
        assert!(m.can_back());
        m.current_folder = None;
        assert!(!m.can_back());
        m.screen = Screen::Setup;
        assert!(!m.can_back());
        m.accounts.push(Account::from_preset(
            "a@b.c",
            &Preset::detect("a@b.c"),
            None,
        ));
        assert!(m.can_back());
    }

    #[test]
    fn compose_body_edits_and_moves_lines() {
        let mut b = BodyEdit::new("ab\ncd");
        b.caret = b.text.len();
        b.insert('!');
        b.insert('\n');
        b.insert('x');
        assert_eq!(b.text, "ab\ncd!\nx");
        b.up();
        assert_eq!(b.caret, 4, "column one on the line above");
        b.down();
        assert_eq!(b.caret, 8);
        b.home();
        assert_eq!(b.caret, 7);
        b.backspace();
        assert_eq!(b.text, "ab\ncd!x");
        b.backspace();
        assert_eq!(b.text, "ab\ncdx");
    }
}
