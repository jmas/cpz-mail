# cpz-mail

Mail for the **M5Stack CardputerZero**, written in Rust on **Gh0st SDK v1**.
It reads mail over IMAP and sends over SMTP through `curl`, with provider
presets for popular mailboxes, keyring passwords, clean text and HTML mail,
attachments, compose and reply, background new-mail checks and
notifications.

Demo video: https://youtu.be/T2PYS8cAJLg

![Inbox](store/inbox.png)
![Message](store/message.png)
![Compose](store/compose.png)
![Attachments](store/attachments.png)
![Folders](store/folders.png)
![Provider guidance](store/providers.png)

## Accounts and providers

On the first start, Mail asks for an email address and password. The
provider is picked from the address's domain:

| Provider | Domains | IMAP | SMTP |
|---|---|---|---|
| Gmail | gmail.com, googlemail.com | imap.gmail.com:993 TLS | smtp.gmail.com:465 TLS |
| iCloud | icloud.com, me.com, mac.com | imap.mail.me.com:993 TLS | smtp.mail.me.com:587 STARTTLS |
| Outlook | outlook.com, hotmail.com, live.com, msn.com, office365.com | outlook.office365.com:993 TLS | smtp.office365.com:587 STARTTLS |
| Yahoo | yahoo.com, ymail.com, rocketmail.com | imap.mail.yahoo.com:993 TLS | smtp.mail.yahoo.com:465 TLS |
| Fastmail | fastmail.com, fastmail.fm | imap.fastmail.com:993 TLS | smtp.fastmail.com:465 TLS |
| GMX | gmx.com, gmx.net, gmx.de | imap.gmx.com:993 TLS | smtp.gmx.com:465 TLS |
| Mail.ru | mail.ru, inbox.ru, bk.ru, list.ru | imap.mail.ru:993 TLS | smtp.mail.ru:465 TLS |
| Ukr.net | ukr.net | imap.ukr.net:993 TLS | smtp.ukr.net:465 TLS |
| Meta.ua | meta.ua | imap.meta.ua:993 TLS | smtp.meta.ua:465 TLS |
| Zoho Mail | zoho.com, zohomail.com | imap.zoho.com:993 TLS | smtp.zoho.com:465 TLS |

Each preset carries a one-line sign-in note under the form, such as where
to make a Gmail or iCloud app password. Providers that need 2-Step
Verification or two-factor authentication expect an app password in the
password field. A domain without a preset guesses `imap.<domain>:993` and
`smtp.<domain>:465`.

`Ctrl+P` opens Provider, which lists Automatic, the presets and the two
manual choices: `Other (TLS)` and `Other (STARTTLS)`. With a manual choice,
Enter moves to Servers, where the IMAP and SMTP hosts are typed as `host`
or `host:port`; ports default by the chosen TLS scheme. Tab moves between
fields and Alt shows a password.

`Ctrl+H` or Sign-in help shows the provider's IMAP and SMTP servers and the
full app-password note in a card. When a known provider refuses a sign-in, an alert named for that provider
shows the provider's app-password page (Gmail, iCloud or Yahoo) or its
sign-in note (the other presets), and waits until Enter or Esc closes it back
to the form with the error. Outlook and Microsoft 365 cannot sign in with a
password yet: trying them shows a clear `Can't sign in` alert saying
Microsoft requires OAuth2, and makes no network request. A sign-in that works does not show the alert. If
the keyring is locked when a password is stored, Mail asks the keyring to
unlock and stores the password once it opens. Signing in lists the account's folders first, which proves the servers
and password, before the account is saved. A failed sign-in keeps the form open
with the reason in critical text. Accounts (`a`) lists saved accounts and
switches, adds or removes one after a held confirmation. Removing an
account removes its saved password too.

## Folders and message list

Mail opens Inbox after sign-in. `5` opens Folders, `6` composes and `7`
reloads. Enter opens the selected message; arrows move the selection. `b`
or Check mail in background in the menu toggles periodic background checks
on and off; it is on by default and saved under `cpz-mail.background`. Folders come from IMAP `LIST`, with special-use flags mapped to
friendly names: Inbox, Sent, Drafts, Archive, All Mail, Junk and Trash.
Other folder names decode modified UTF-7 for display.

The message list asks `STATUS` for the folder's message count, then fetches
the newest 40 by sequence number with their envelopes, flags and sizes in
one IMAP fetch. It avoids `SEARCH ALL` because a large folder's one-line
reply can pass curl's 64 KB line cap. Rows show the sender, the date and
the subject. Unread messages carry the mail icon; opening a message marks it
read on the server. `r` reloads the folder, `a` opens Accounts.

Older messages are a click or `m` away: the last row is `Load older` while
the folder has more, and Enter on it or `m` fetches the next older 40 by
sequence range and appends them. PgUp and PgDn move a screen of rows and
Home and End jump to the ends. Enter opens the selected message, including an
envelope that a server sent as a literal: such a UID falls back to its full
message headers.

## Reading

The reader lays the sender and the date and recipients at the top of the
same scrolled document as the body, in the same Markdown and panel layout
Web Reader uses, so the full page area is reading space and the header
scrolls away. It always prefers a non-empty `text/plain` part. Only when
there is no text part does it convert the `text/html` part to Markdown and
render it as clean text. Multipart, nested multipart, base64,
quoted-printable, RFC 2047 encoded headers and common UTF-8, ISO-8859-1 and
Windows-1251 bodies are handled.

Plain `http://` and `https://` URLs written in the text, as well as HTML
links, are drawn as links. Up and Down scroll a line, Fn+L and Fn+M a screen,
Fn+K and Fn+N go to the ends. Tab highlights the next link; Enter or `u`, or
pressing the link with
the pointer, copies its URL to the shared clipboard and says `Link copied`.
Esc clears the link selection first and backs out with the next press. The
wheel scrolls.

Keys on a message:

| Key | Does |
|---|---|
| 5 or y | Copy the message, subject and readable text, to the clipboard |
| 6 or t | Attachments, when the message has any |
| 7 or R | Reply |
| F | Forward |
| a | Reply all |
| U | Mark unread or read |
| u | Copy the selected link |
| d | Delete after a held confirmation |
| l | Links in the message |
| s | Save the message's attachments |
| r | Reload the message |

Deleting marks the message `\Deleted` and expunges it from the folder.

## Attachments

Attachments are listed with their name, MIME type and decoded size, and an
icon for the kind. Enter writes a decoded copy to the app cache and opens it
in the app its type uses. `s` or Save asks the file portal where to save the
original name; `A` or Save all asks for a folder and saves every attachment
there, adding a number to a name already present. On the message screen `s`
does the same directly: one attachment opens the save picker, several choose
a folder and save them all. Inline images and other non-text parts are
attachments too. Each attachment is capped at 20 MB, and a message at 25 MB.
Raw messages are kept in the cache so an attachment is decoded from its
original bytes later.

## Composing and sending

New message (Compose on `6`), Reply, Reply all and Forward share one composer. To,
Cc (optional), Bcc (optional) and Subject are compact single-line fields.
Body is a wrapped multi-line editor with a caret. Tab moves between fields,
Enter moves to the next field (and adds a newline in Body), Backspace and
Delete edit, the arrows and Home and End move inside the body.

| While composing | Does |
|---|---|
| Fn+Enter | Send |
| Ctrl+O | Attach files from the file chooser |
| Ctrl+L | Attached files list, where Enter or `del` removes one |
| Ctrl+D | Remove the last attached file |
| Ctrl+K | Show Cc |
| Ctrl+B | Show Bcc |
| Tab | Next field |
| Esc | Discard after a held confirmation |

Reply fills the recipient from Reply-To when present, otherwise From, and
prefixes the subject with `Re:`. Reply all adds the other To and Cc
addresses except your own, removes duplicates, and sets In-Reply-To and
References. Forward prefixes `Fwd:`. Both quote the original text. Messages
are built as UTF-8 MIME with base64 parts and multipart/mixed attachments,
sent through curl SMTP, and rejected with a clear form error when a
recipient is missing or malformed. The password is passed to curl in a
config file on stdin, never in its argv.

## Keys and data

The app declares `X-Gh0st-Permissions=network`, so the sandbox allows the
mail servers and nothing else. Data lives in `~/.local/share/cpz-mail`:
`accounts.json` (mode 0600, server settings and provider names only, no
passwords). Passwords live in the keyring under the `cpz-mail` service and
the account email. `~/.cache/cpz-mail` holds fetched `.eml` copies, opened
attachments and temporary curl output. The active account is remembered in
`~/.config/cardputerzero/config.json` under `cpz-mail.account`.

The app starts no service and keeps no timer while in front and idle. Its
desktop entry declares `X-Gh0st-Background=true`, so the shell may keep it
running behind other apps when Settings > Apps has Background on.
With Check mail in background on, going behind starts a five minute timer:
each tick checks the active account's INBOX with `STATUS` and the newest 20
envelopes, and posts a `new-mail` notification with the sender and subject
for unread messages whose UID is newer than the last seen one, or a count
when several arrived. Returning to the app clears the notification and stops
the timer. Every server operation is one curl job; the top bar says `SYNC`
while one runs, `SIGN IN` while the first sign-in is checking folders,
`LOAD` while an inbox loads and `SEND` while a message is going out.

## What is built to grow

The protocol layer is plain functions in `provider`, `transport` and `mime`:
provider presets, curl configs, IMAP reply parsers, MIME parsing and
message building. New server features such as drafts, append to Sent,
server-side search, move and archive can add one `Op` and one parser case
without touching the layout. The renderer is the small Markdown and layout
subset shared with Web Reader, so richer HTML mail gains from the same
improvements. The rest of a mail client still to grow: draft storage and
sending from Drafts, copying sent mail on servers that do not do it
themselves, marking whole folders read, threaded conversations, server-side
search and HTML inline images by Content-ID.

## Tests and mockups

`tests/flow.rs` signs in through the form, lists folders and
messages, opens a message, checks that opening marks it read, saves and opens
an attachment, switches providers and composes and sends a message, all
against a shell stand-in for curl that records its config. Unit tests cover
provider detection, manual servers, MIME parsing and composition, IMAP
replies, modified UTF-7 and curl config quoting.

```sh
cargo test
cargo run --example mockups    # writes mockups/cpz-mail
```


## Build

Rust 1.98 or newer, as SDK v1 asks:

```sh
rustup target add aarch64-unknown-linux-musl
cargo build --release --target aarch64-unknown-linux-musl
./build-deb.sh
sudo apt install ./cpz-mail_0.1.0_arm64.deb
```

The package installs the app in `/usr/share/APPLaunch/bin/cpz-mail`, its
desktop entry in `/usr/share/APPLaunch/applications/cpz-mail.desktop`, the
icon in `/usr/share/APPLaunch/share/images/cpz-mail.png` and the licences in
`/usr/share/doc/cpz-mail/`. It depends on `curl` and asks for the `network`
permission in its desktop entry. It builds on Gh0st SDK v1 from the
`cpz-mail` branch of `jmas/CardPuterZeroOS`.

The mockups double as a design-lint test:

```sh
cargo run --example mockups   # writes mockups/cpz-mail/*.png
```

## Builds and releases

`.github/workflows/ci.yml` runs on every push to `main`, every pull request
and on demand. It formats, lints, tests, builds the static arm64 binary,
packages the `.deb` and uploads it as the `cpz-mail-arm64-deb` artifact.

`.github/workflows/release.yml` runs on a `v*` tag or by manual dispatch. It
checks the version in `Cargo.toml`, `DEBIAN/control` and `app-builder.json`,
runs the tests, builds and packages the `.deb`, writes `SHA256SUMS` and
creates the GitHub Release with both assets.

Cut a release from clean `main` with:

```sh
python3 scripts/release.py 0.1.0 --push
```

A `-suffix` tag such as `v0.1.0-dev.1` is a prerelease.

## Publishing to the store

The store listing uses `app-builder.json` and the `.deb` from the release
workflow:

```sh
czdev publish --deb cpz-mail_0.1.0_arm64.deb
```

## Licences

The app is MIT. The Gh0st SDK fonts, icons and code are covered by
`gh0st-app-NOTICES.txt`.
