# uschool

Personal school hub for HTL Spengergasse at **https://school.galsever.com** (tailnet only, Pocket ID login, one account per user): a fast Microsoft Teams client (chats, channels, meeting chats, teams, assignments), the school mail, the WebUntis absences with own reasons per day, the Entschuldigung PDF and attendance per subject (the former excuses app), the school Moodle (courses, files, assignments with hand-in, grades) and the digi4school books (reader, full text search). One MCP endpoint at `/api/mcp` for all of it, plus WebUntis timetable, exams and homework (docs/API.md).

- Server: Rust, axum, reqwest, Postgres. Talks to Microsoft, WebUntis, Moodle and digi4school directly, no browser, no app registration. The clients for WebUntis, Moodle and digi4school are their own crates in `crates/`.
- Website: React 19, TypeScript, Tailwind, shadcn/ui, TanStack Router / Query (same stack as earworm). Contract: [docs/API.md](docs/API.md).
- Android app: Kotlin, Jetpack Compose with Material You, same API (see [Android app](#android-app)).

## What it does

| Tab | What you get |
|---|---|
| Chats | 1:1 and group chats, meeting chats: read, send, unread state, desktop notifications, images full screen on click |
| Courses | Teams teams and Moodle courses in one list. A team opens its channels, posts and files (Office files open as PDF) with its assignments next to the main channel; a Moodle course opens shaped like Moodle (files open in one click) with assignments and hand-in, grades, choices with voting, publications with upload. The search also covers every Moodle course's activities and files. Details: [docs/MOODLE.md](docs/MOODLE.md) |
| Assignments | Teams and Moodle assignments by due date; each opens in its own course: instructions, material, own work: upload, turn in, undo |
| Mail | school Outlook: inbox, sent, archive, search, conversations shown like a chat, mails in their own look (darkened), reply, reply all, forward and new mail with formatting and attachments. Details: [docs/MAIL.md](docs/MAIL.md) |
| Absences | WebUntis absences with own reasons per day, the Entschuldigung PDF, attendance per subject. Details: [docs/ABSENCES.md](docs/ABSENCES.md) |
| Books | the digi4school shelf; a book downloads when opened, then reads as one long scroll with selectable text, contents and search (in the book and over all books). Details: [docs/BOOKS.md](docs/BOOKS.md) |
| Settings | Microsoft account, WebUntis login, Moodle login, digi4school login, notifications |

**Own names, hiding and order.** Right click a course (Teams team or Moodle course), channel, chat or book (long press on the phone): *Rename* gives it your own name, *Hide* moves it into the folded *Hidden* group at the bottom of the list (*Show* brings it back), *Move up* and *Move down* change its place. A team opens at its default channel, General unless *Make default* on another channel picks that one.
- The name is used everywhere: lists, headers, the class name in assignments, the course of Moodle to-dos, notifications, MCP tools. Search finds both your name and the service's. An empty name puts the service's back.
- Hidden also means muted: never unread, no notification. Assignments of a hidden class stay in the Assignments tab.
- Moved items stay on top in your order; the rest keep the service's order below them, so new chats still come in there.
- Stored on the server per user, so every device shows the same. The school services never see it.

## Data

The Postgres database (`DATABASE_URL`, with pgvector) holds users, logins of every service, MCP token hashes, own names and hidden flags, the WebUntis pull with own reasons, Moodle and book metadata, book text and the search index. It holds every user's school logins: back it up like a password. Files are in the `data` volume (`/data`):

| Path | What |
|---|---|
| `books/<user>/<book>/` | downloaded book pages and cover |
| `moodle-uploads/<user>/` | files on their way into a submission or publication, removed after an hour |

## Microsoft sign-in

Once, in the app under `/connect`: a device code you enter on microsoft.com/devicelogin with the school account. The server signs in as the official Teams public client (`1fec8e78-bce4-4aaf-ab1b-5451cc387264`), so the school tenant needs no consent. Each user's refresh token (in the database) is exchanged per resource:

| Resource | Used for |
|---|---|
| `api.spaces.skype.com` -> authsvc skype token | chat service: chats, channels, meeting chats, send, read state |
| `graph.microsoft.com` | me, people names, joined teams and channels, files, mail (Mail.ReadWrite and Mail.Send are in the Teams client's token) |
| same Graph token on `assignments.onenote.com/api/v1.0/edu` | assignments and submissions (Graph's own `/education` is refused for this client) |

## WebUntis

The login (server, school, user, password, place for the letter) is entered once under Settings and checked once at WebUntis before it is stored. School is the WebUntis login name (`spengergasse`); the real name or an empty field is looked up. Each sync is one login, the whole school year, and a logout; data older than 30 minutes is pulled when the Absences page or an MCP tool asks. A rejected login blocks all syncing until the login is changed: the school locks accounts, so nothing retries. How a pull works, how days and attendance are counted, the letter, the MCP tools and how to test without WebUntis: [docs/ABSENCES.md](docs/ABSENCES.md).

## Moodle

Courses, files, assignments with hand-in, grades, choices and publications, through the Moodle app's web service with the login from Settings (publications through the website, they have no API). Everything about it: [docs/MOODLE.md](docs/MOODLE.md).

## Books

The digi4school books: reader, contents, full text search, MCP `books_*`. The text comes from the book's own `assets/content.xml`, no OCR. Everything about it: [docs/BOOKS.md](docs/BOOKS.md).

## Run your own

Next to a checkout: copy `.env.example` to `.env`, fill it in, then `docker compose up -d --build` ([compose.yaml](compose.yaml)).

- Users sign in through an OIDC provider such as Pocket ID or ZITADEL. Register a client with the callback `PUBLIC_URL/auth/callback` and `PUBLIC_URL` as its logout callback; a public client (PKCE, no secret) is enough. Each account gets its own school logins and data.
- The port listens on loopback; put a TLS reverse proxy in front, since the login cookies need https.
- Back up the database and the `data` volume: the database holds every user's school logins.
- Search by meaning is optional: `docker compose --profile rag up -d` runs an embedder on the CPU (hours for the first pass), or `EMBED_URL` points at any OpenAI-compatible one, such as [TEI](https://github.com/huggingface/text-embeddings-inference) on a GPU or Mac. See `.env.example`.

## Android app

`android/` is a Material You app with every tab of the website. It signs in through the server's OAuth with the `app` scope: a browser tab shows the usual login and consent, and the app keeps the bearer token. The sign-in screen takes any uschool server; the default is `https://school.danidev.vip`. Mail and Moodle HTML shows in a WebView without JavaScript that loads nothing but the server's own URLs.

The tabs are Timetable, Tasks, Courses in the middle, Mail and More (chats, subjects, absences, books, settings); the app opens on Courses. A long press on an own chat message edits or deletes it; on a course, channel, chat, book or assignment it renames, hides or moves it, as on the website, and on a course it also sets the subject. A team opens at its default channel; its # button lists the other channels and the assignments. Subjects under More are made and edited there: name, color, and the WebUntis codes, courses and books they hold. The timetable is the WebUntis one as on the website: the week as a time grid in subject colors with exams, homework and deadlines, the own one or any class, teacher or room, one day at a time on phones and the whole week on wide screens. Every 15 minutes with network, the app asks the server what changed and notifies about new chat messages, unread mail, new and almost due assignments, cancelled or changed lessons, and new exams and homework. There is no push server: Android may delay the checks, and Settings has *Check now*. The first check after signing in only remembers what is there. Each kind has its own channel, so the system settings mute them one by one. Mail and More (for chats) show unread counts in the navigation bar.

Sign-in needs a server with the `app` scope (this commit or newer); older ones reject the app's redirect and the app says the server is too old.

Gradle runs in podman too:

```
just android-image    # Android SDK and Gradle
just android-fetch    # dependencies, the only networked Gradle step
just android-build    # android/out/uschool.apk
adb install -r android/out/uschool.apk
```

The release is signed with the debug key in the `slop-evaluate-uschool-android-home` volume, so builds from that volume install over each other.

CI (`.github/workflows/android.yaml`) builds the APK on every push that touches `android/` and attaches it to the run as `uschool-apk`. It signs with the secret `ANDROID_KEYSTORE` (a base64 `debug.keystore`); without it each run gets a new key and its APK doesn't install over another one.

## How it runs (galsever.com)

- Home server `ghs`, Docker Compose project `school`, deployed by doco-cd (every commit on `main` goes live within about a minute).
- `school.galsever.com` is a personal-infra app (`apps/school-hub`): relay in k3s behind the tailnet gateway, forwarding to `ghs:8788`. Users log in through Pocket ID (OIDC); `.env` next to `compose.yaml` sets `PUBLIC_URL`, `OIDC_ISSUER`, `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET` (empty for a public client), `SCHOOL_BIND` and `CANONICAL_HOST=school.galsever.com`. The old name teams.galsever.com still reaches it: pages redirect, API and MCP calls are answered.

## Develop

Cargo and npm run in podman containers, never on the host (see `justfile`):

```
just image            # Rust image with clippy and rustfmt
just fetch            # dependencies, the only networked cargo step
just check            # clippy, rustfmt, tests
just npm-ci
just web-build
just container        # the production image
```

The tests mock every school service. It is the real school account: never test send, reply, turn-in or delete against it without asking. How to test the mail view without a browser: [docs/MAIL.md](docs/MAIL.md).
