# Plan: Rust rewrite of the school server

AI-written (fullslop mode).

## Goals (from the user)

- Rewrite the Python server in clean Rust with maintained libraries.
- Keep the frontend; keep the HTTP API compatible wherever that isn't bad design.
- Equivalent behavior to the Python server, but secure, fast and with a low memory footprint.
- Multiple reviews at the end.
- Rearranging teams in the website; designed together with the user before any work (2026-11-24).
- Pins in the Mail tab; what they do is settled with the user before any work (2026-11-24).
- WebUntis settings: search for the school instead of typing server and school name (2026-11-24).
- Renaming and hiding many more website items than Teams teams and channels; designed with the user (2026-11-24).
- One task list across Teams assignments and Moodle assignments; designed with the user (2026-11-24).
- Cleaner architecture and upstream API calls; another audit that the code is safe (2026-11-24).
- A consistent website: teams, channels, chats, Moodle courses and books can all be renamed, hidden and reordered
  (2026-11-24).
- Better app login and multi-user support (2026-11-24).
- A clean compose file that other users can mostly copy (2026-11-24).
- Design the API, the MCP and the RAG with the user, then build them (2026-11-24, 2026-11-25).
- Teams assignments: upload files and turn in again, also after the work was turned in or returned (2026-11-25).
- Teams people search to open new chats; people can be renamed and hidden (2026-11-25).

## Decisions (from the user)

- The MCP server (tool set, shapes, signed links) is designed in planslop once the HTTP API is ported
  (2026-11-24). Until then only the Microsoft tools from slice 1 exist; later slices port no MCP tools.
- App login via OIDC, and multi-user as far as possible (2026-11-24). Where an IdP is needed, use Pocket ID or
  ZITADEL (2026-11-24).
- The release profile stays as it is (thin LTO, one codegen unit); no build-speed tuning of it (2026-11-24).
- One shared Postgres database with versioned migrations; it also holds the service logins and the vectors
  (2026-11-24; Postgres instead of SQLite, user, 2026-11-26, since pgvector already needs it).
- Service logins use the integrated sign-in wherever the service offers one; report what each service supports
  (2026-11-24).
- Order: finish and verify the current port first, then build unified search on it (2026-11-24).
- Frontends live under `frontend/`, the website directly in `frontend/web/`, no deeper nesting; a terminal frontend
  may follow one day (2026-11-24).
- Unified search (after the port, 2026-11-24):
  - One search across every source (books, Moodle, Teams, mail, WebUntis): `GET /api/search?q&source=` and an MCP
    `search` tool, both returning `{source, ref, title, link, snippet}`. The website gets a search bar over all sources.
  - Which sources are indexed, and which of them the MCP may read, is configurable (chat messages are sensitive).
  - Hybrid ranking: full text plus vectors. Embeddings are computed locally, possibly in their own container.
  - Embeddings are stored in a content-hash → embedding table, so equal text is embedded once.
  - A real vector store with an ANN index, not a brute-force scan. Postgres is allowed if it has advantages; more
    containers in the one compose file are fine.
  - Sync by a reconciler that compares upstream listings with the index: a nightly run plus runs on demand, using
    the change feeds services offer.
  - The reconciler downloads every Teams file up to a size limit and indexes it. Files are downloaded again only
    when the service says their content changed, through its change feed or content hash (2026-11-25).
  - Indexing must not turn into stale serving: what the user opens is always fetched fresh.
  - File text extraction runs in a container or a light sandbox.
  - Extraction: Xberg's own prebuilt server image (`xberg:<version>-core`, about 230 MB) in its own container, not
    an extractor of our own, on its default port; no OCR for now and no cache (2026-11-30).
  - Identical documents (books, class files) are stored and embedded once by content hash and shared; a user reaches
    one only through a link row their own sync created (2026-11-25).
  - The file size limit is configurable (`RAG_FILE_LIMIT`) (2026-11-25).
  - After the RAG is finished: the secondary sources gdpr-info and NetAcad courses join the ingestion, maybe the
    viewer too, each optional (2026-11-25).
  - The embedding model is picked by an eval over the user's whole data, not a small sample (2026-11-25).
  - Store: sqlite-vec or Postgres with pgvector, decided by measuring both on the whole data (2026-11-25).

- HTTP API v1 (2026-11-25):
  - Versioned under `/api/v1`; the OIDC routes stay unversioned at `/auth/{login,callback,logout}`, because the
    callback URL is registered at the IdP.
  - Named by feature where several services merge, else under the service: `/api/v1/microsoft/...`,
    `/api/v1/untis/...`, `/api/v1/moodle/...`; books stay at `/api/v1/books`.
  - Merged: `/api/v1/tasks` (Teams and Moodle assignments in one shape), `/api/v1/courses` (one mixed list of
    Teams teams and Moodle courses, renamed, hidden and reordered together; each opens its own backend's
    page; the website's Teams and Moodle tabs become one Courses tab), one file route `/api/v1/files/{ref}` for every source, `/api/v1/search`.
  - Grades stay as they are: Moodle's Grades tab and the points on a Teams assignment.
  - Routes and shapes change freely together with the website; no aliases for old routes.
  - The server publishes an OpenAPI document; the website's types are generated from it.
  - A client forces a fresh fetch with the request header `Cache-Control: no-cache`.
  - Details, agreed as proposed:
    - OpenAPI from utoipa with utoipa-axum, served at `/api/v1/openapi.json`; openapi-typescript writes the website's
      types, and a check fails when they are stale. The website keeps its own fetch wrapper.
    - One login API: `GET /api/v1/me` (user and connections), `PUT`/`DELETE /api/v1/connections/{service}`,
      Microsoft's device login at `/api/v1/connections/microsoft/device`.
    - Errors `{error, detail, service?}` with `bad_request`, `login_required`, `not_found`, `not_connected` (409),
      `upstream` (502); lists `{items, cursor?}`; resources nested under their real parent.
    - Ids are opaque strings that carry their source (`teams:{class}:{id}`, `moodle:{course}:{cmid}`); file refs too.
    - A task: `{id, source, title, course {id, name}, due?, closes?, state (open, submitted, returned, graded),
      points?, maxPoints?}`; its detail adds instructions, material, own work `{files, text?, canEdit, canTurnIn,
      canUndo}` and feedback. Moodle's draft upload, save and submit hide behind the same calls as Teams.
    - People: `GET /api/v1/microsoft/people?q=` (school directory and recent contacts) serves both the new-chat search
      and mail addresses; `POST /api/v1/microsoft/chats {members: [id]}` opens the existing one-to-one chat or creates
      one. Own names and hidden flags for people are prefs of kind `person`.

- MCP tools (2026-11-25):
  - The website's API and the MCP are two thin wrappers around the same service methods; rules such as
    validation, limits and own names live in the services, not in either wrapper (2026-11-25).
  - Few tools that each do more, organized like API v1 and taking its opaque ids; one-line descriptions, compact
    text answers (one line per item with its id, lists capped with a cursor), no outputSchema. A test fails when the
    `tools/list` answer grows past a fixed size.
  - Read (`readOnlyHint`):
    - `list(kind, in?, query?, state?, since?, until?, cursor?, limit)`: one tool for every kind (tasks, courses,
      chats, messages, files, mail, people, absences, choices), so the filters are described once in a table.
    - `read(ref, page?)`: the text of any id (task, file, mail, Moodle page or course, book page).
    - `search(query, kind?, in?, limit)`: the RAG across every source; hits carry refs for `read`.
  - Write: `send(to, text)` (chat, channel or people; opens a new one-to-one chat), `mail_send(to, subject, text,
    reply_to?)`, `edit(message, text)` and `delete(message)` for the user's own chat messages (2026-11-25),
    `upload(target, name, text | from)` for tasks and Moodle publications (`from` copies a file the server
    already has; no binary from the agent), `remove_file(target, file)`, `toggle_turn_in(task)` (answers whether it
    turned in or undid), `excuse(day, reason)`, `vote(choice, options)`. Logins, sync, marking as read and the PDF
    letter stay out.
  - The client asks before write calls; descriptions don't repeat warnings.
  - OAuth with scopes: the school server is the MCP's authorization server (protected resource metadata, client ID
    metadata documents with dynamic registration as fallback, PKCE). The user signs in with the app session and picks
    scopes on a consent page: one per kind, ticked by default, and one per write tool, unticked by default. A token
    sees only its granted kinds and tools; `read` and `search` refuse ids of other kinds. Short-lived access tokens,
    rotating refresh tokens, stored as hashes, revocable on the website. The hand-made bearer tokens are removed.

## Proposals (fullslop, not confirmed by the user)

- MCP refs are `{kind}:{API v1 id}` (`task:moodle:{course}:{cmid}`, `message:{chat}:{id}`, `file:{file id}`), so
  `read` and the write tools know the kind and its scope. `list` has a `books` kind as well. Reading a channel needs
  `messages`, like a chat. `read` gives text files as text; PDF and Office text waits for the search's extraction.

- People prefs: the own name shows in the search, in chat titles without a topic and as sender; a hidden person
  goes to the Hidden group of the search like hidden items of the other lists, and their chats keep their own flags.
- New chats come from the chat list's search: matching school people show below the chats, a click opens the chat.

- Item prefs: table `item_prefs (user, kind, item, name, hidden, position)` for kinds team, channel, chat, course
  and book. `PUT /api/v1/prefs/{kind}/{id}` takes `{name?, hidden?}`, `PUT /api/v1/prefs/{kind}` takes `{order: [id]}` for
  one list (channels per team). Listings return `name`, `original` and `hidden` and come in the own order: ordered
  items first, the rest in the service's order. Hidden means muted where there is unread state. The website moves rows
  through Move up and Move down in the same context menu as Rename and Hide.
- MCP OAuth: a narrow authorization server of its own (oauth-as 1.1 is three months old with one maintainer and
  wants a 20-method storage trait). Issuer is `PUBLIC_URL`, resource `PUBLIC_URL/api/mcp`; public clients only
  (PKCE S256, no secrets). Clients come as metadata document URLs (https, public addresses only, no redirects,
  16 KB, cached 10 minutes) or through `/oauth/register`. Loopback redirect URIs may use any port. Access tokens
  last an hour, refresh tokens 30 days from their last use and rotate; a reused refresh token ends its grant.
  Codes and consent requests live in memory for 10 minutes. The consent page `/consent` asks for read scopes
  ticked and write scopes unticked, plus whatever the client asked for. Ungranted tools are left out of
  `tools/list`, and calling one answers a tool error. Settings lists the grants under Connected apps.
- Embeddings for unified search: the user suggested trying the PPLX v2 Context 0.6B model, later (2026-11-24).
- One crate at the repo root: axum, tokio, reqwest (rustls), deadpool-postgres, rmcp for MCP, typst for the letter PDF,
  pdf_oxide for PDF text, scraper for Moodle HTML, wiremock for upstream mocks in tests.
- Cargo and npm run only in podman containers through the justfile, offline on a read-only tree after `fetch`/`npm-ci`.
- Security changes against the Python server:
  - CSRF check on unsafe methods (`Sec-Fetch-Site`, else `Origin` vs `Host`).
  - The Teams chat cursor must stay on the chat service origin; upstream URLs are built from encoded path segments.
  - `/api/app/handoff` is removed (it hands the gate cookie to a custom scheme for an app that doesn't exist).
  - MCP links use the configured `PUBLIC_URL`, not `X-Forwarded-Host`.
  - Compose binds to `${SCHOOL_BIND:-127.0.0.1}`.
  - Size limits on zip extraction, uploads and request bodies; bounded Graph concurrency.
  - DOMPurify bumped in the frontend.
  - Each secret has one job: signed links no longer use the MCP bearer token as their HMAC key, and every secret file is
    created with mode 0600 (Python wrote it first and chmodded after).
- The Python server and its requirements are deleted once every route is ported.
- Storage (2026-11-26): Postgres 18 with pgvector at `DATABASE_URL` (`deadpool-postgres`, `refinery` over
  `migrations/V*__*.sql`, starting from one migration with the SQLite schema's final state). The word search uses
  `tsvector` with the `simple` config (no stemming, like FTS5 before). Every user row owns its logins, prefs, absences
  and books; large files (book pages) stay on disk in `DATA_DIR` under a per-user folder. A one-off `uschool-import`
  copies an existing `school.db` and is deleted after the local import. No import from the Python server's files.
- Users and app login:
  - `APP_AUTH=oidc` (default): authorization code flow with PKCE and nonce (`openidconnect`); discovery and keys are
    cached 10 minutes, so a key rotation needs no restart. A user is the pair (issuer, `sub`); who may sign in is decided at the IdP.
  - The pending login is bound to the browser by a short-lived `SameSite=Lax` cookie holding the state.
  - Sessions are random tokens, stored as SHA-256 hashes with an expiry; logout deletes the row.
  - `APP_AUTH=none`: one implicit local user, for development and tests. The password mode is removed.
  - The frontend's login page redirects to `/auth/login?redirect=` instead of asking for a password.
- Per-user runtime state: one Microsoft account object per user, kept for the process lifetime (no eviction, so two
  objects never race on the rotating refresh token).
- Unified search, open points:
  - Embedding candidates, all 0.6B: pplx-embed-v1 (native int8, TEI 1.9.2 and later), pplx-embed-context-v1 (embeds a
    chunk with its document in view; ONNX or Transformers only) and Qwen3-Embedding (TEI on CPU). The eval needs
    questions with known target documents; they stay out of the repository.
  - The embedder runs as its own local container in a compose profile `rag`; without it, search is full text only.
  - Xberg (MIT) is the renamed successor of Kreuzberg by the same maintainers; its `pdf` feature is pure Rust (no
    pdfium). The extraction container has no network and a memory limit.
  - Late chunking in overlapping windows (the user's idea of about 1k tokens of context on each side): windows of
    about 4k tokens advancing by 2k, each keeping only the chunks in its middle; a short header (title, course,
    folder) leads each window without being pooled. No document size limit, and a change re-embeds only the windows
    it touches. Window and stride are tuned in the eval.
  - Reconciler: one cursor per (user, source); one sync per user at a time, two at most overall, `Retry-After`
    honored, users who haven't signed in for a while are skipped. A drive item already stored under the same
    `quickXorHash` is not downloaded again.
  - Ranking: FTS5 or Postgres full text fused with the vector hits by reciprocal rank fusion, filtered by kind, parent
    and date; every hit carries a ref and a snippet.
  - Chunking along structure (book paragraphs with their page, a few consecutive chat messages, mail bodies without
    quotes, file sections by heading), without overlap.
  - Books: every book's text is indexed from `assets/content.xml` without downloading its pages.
  - Change feeds: Graph delta for mail, chat messages and drive items; Moodle `core_course_check_updates`.
  - A shared `school-api` crate of request and response types for the server and a terminal frontend.
  - Store findings (2026-11-25): sqlite-vec's ANN indexes (DiskANN, rescore) exist only in 0.1.10 alphas (last
    2026-05-18; deletes on DiskANN are expensive), stable 0.1.9 is brute force. pgvector 0.8.7 has stable HNSW.
  - Store (fullslop, 2026-11-26): pgvector 0.8.7 HNSW (cosine) in its own container in profile `rag`, rows keyed by
    (model, SHA-256 of the chunk or book page text); the ANN requirement rules out stable sqlite-vec. Query latency is
    still measured on the whole data.
  - Embedder (user, 2026-11-26): pplx-embed-v1-0.6B on TEI cpu-1.9. The comparison with Qwen3-Embedding runs only
    locally and stays out of the repository; changing the model drops the old vectors and embeds everything again.
    Texts are embedded whole (truncated by TEI), not yet with late chunking.
  - The app speaks the OpenAI embeddings API (`EMBED_URL` with `/v1`, `EMBED_MODEL`, optional `EMBED_TOKEN`), not
    TEI's own, so any compatible embedder works; TEI serves it too (user, 2026-12-02). Vectors stay keyed by
    `EMBED_MODEL`. The API has no truncation switch: an embedder that refuses long texts fails their batch.
  - Hidden courses, tasks and books (user, 2026-11-26): searched too, ranked a bit lower and grayed out.
  - Xberg 1.5.2 (MIT): `pdf` is lopdf-based pure Rust, `office` and `excel` pull no C libraries; it releases several
    times a week, so it is pinned exactly and updated on purpose.
  - Schema (`0013_search.sql`, fullslop): `docs (id, hash UNIQUE)` is file text by SHA-256, shared; `chunks (doc_id,
    n, at, text)` of about 2000 characters cut at blank lines, with an FTS5 table like `book_pages_fts`; `items
    (user_id, ref, kind, parent, place, title, mime, modified, version, size, doc_id)` is what one user's sync found,
    keyed by file id, `version` being Graph's `quickXorHash` or Moodle's time and size, with an FTS5 table over
    titles; `cursors (user_id, source, cursor, synced_at)` holds each class's delta link. Every search joins `items`
    on the user, so shared docs are reachable only through an own item; a doc without items is deleted. Text is
    reused across users only for the same file id and version, never by a hash the upstream reports.
  - Search API (fullslop): `GET /api/v1/search` returns `{kind, id, title, course, place, at, page, snippet,
    modified}` hits, the website's ids rather than MCP refs; the MCP `search` turns them into refs. Books are
    searched in `book_pages_fts` directly, not copied into `chunks`. Hidden courses are left out unless asked for.
  - Extractor: a second compose service on an internal network without internet, read-only, 1 GB, with a token
    (`EXTRACT_TOKEN`) though only the server reaches it (2026-11-30). The server posts each file to `/extract` as
    an unknown type, so Xberg goes by the bytes, with the limits and per-page output in the request's config, and
    cuts the text at 8 MB.
    No container socket for the server. Without `EXTRACT_URL` only text files are read.
  - Slices: (1) schema, reconciler for Teams class files and Moodle course files, books linked from `book_pages`,
    FTS5 search behind `GET /api/v1/search` and the MCP `search`; (2) the extractor service; (3) the embedder in
    profile `rag`, the store measurement and the eval; (4) mail and chats, each off by default.

## Redesign around subjects (2026-12-06)

### Goals (from the user)

- An actual redesign that makes the website more intuitive, not a reskin; today it looks AI-made and has too many
  buttons that do the same thing (2026-12-03).
- Keep the new look: warm graphite, one yellow accent, IBM Plex, text tabs (2026-12-03).
- WebUntis homework and upcoming exams, the timetable and the time till the next lesson (2026-12-03).
- The timetable is its own page, not the start page. It is a full WebUntis client: other timetables such as
  teachers', lesson details on click, own colors for lessons (2026-12-04).
- One uniform way to say which Moodle course, Teams class and so on belong to a lesson (2026-12-04), as part of a
  bigger redesign that unifies subjects across every service (2026-12-06).
- Ideas to keep in view (2026-12-06):
  - Each subject's color shows everywhere the subject appears, e.g. a chat with its teacher.
  - Keyboard shortcuts for almost every action, shown in the interface next to what they do, like the ZITADEL
    console.
  - Maybe unify mail and Teams chats, although mail is not chat; look at prior art first.
  - An overview of everything for one subject, and a shortcut that opens it for the current lesson.
  - A subject is the one place for all its resources: its courses' contents and files, Teams files, books, and
    links the user adds to it (2026-12-06).
  - Every list of a kind looks and behaves the same everywhere, e.g. right click hides a task on a subject's page
    too; one shared component per kind of row (2026-12-06).
  - Search bars wherever they make sense: people to write to, subjects, WebUntis classes, teachers and rooms, and
    so on.
- Mail becomes chat: an Outlook thread (its conversation) is one chat; a message shows its recipient list only
  where it differs from the one before; replying lets the user pick the recipients (2026-12-06).
- Where services merge, one generic component serves all of them, e.g. one assignment page for Moodle and Teams,
  one message view for mail and chats, so a change is made once (2026-12-06).
- One cache for everything the school services give, in the server; the website's own caching matters less. How
  long data counts as fresh depends on its kind: WebUntis changes often and refreshes often, teachers and names
  rarely. Any page can be reloaded explicitly. Course contents are not cached, since a teacher often enables them
  while the class looks; Moodle file addresses neither, since they carry the login (2026-12-06).

### Proposals (fullslop, not confirmed by the user)

- Cache: table `cache (user_id, key, value jsonb, fetched)`. A read returns what is stored and refreshes it in the
  background once it is older than its kind allows; with nothing stored it waits for the fetch. A request with
  `Cache-Control: no-cache` fetches anew, which the website sends when the user reloads. Disconnecting a service
  drops its entries. The background sync fills it ahead of use.

- A subject is the user's own: a name, a color, one or more WebUntis subject codes, any Moodle courses, Teams
  classes and books. It replaces the absence page's subject groups, whose rows carry over. Each code and course
  belongs to one subject at most. A setup table prefilled by name matching links them once.
- Table `subjects (id, user_id, name, hue, untis text[], courses text[], books text[], position)` in a new
  migration that copies `subject_groups`. The color is an OKLCH hue; without one the website picks it from the
  name.
- Navigation: Search, Timetable, Chats, Mail, Courses, Assignments, Absences, Settings, on Alt+1 to Alt+8. Search
  stays in the bar, since phones have no Ctrl+K. The subject list is a setup page, opened from Courses, Settings and
  `g u`; subjects show in their colors everywhere and their pages open from lessons and courses. A subject named
  like a WebUntis long name shows by its codes. A hidden subject keeps its links but leaves colors and menus.
- Teachers: WebUntis gives forename and surname per teacher code. A teacher is the same Microsoft person only when
  the full names are equal and the address is on the school's domain, and is stored once matched.
- Timetable: any week, the own timetable or a class, teacher or room picked by search; lessons in their subject's
  color; a click opens a side panel with details, exam, homework, links to the other timetables and the subject.
  The own timetable for this and next week comes from the stored sync, the rest live from the WebUntis week view
  (`api/public/timetable/weekly/data`) with a 15 minute cache.
- A subject page: overview (next lessons, exams, what is due, absence rate), work (Moodle, Teams and WebUntis
  homework in one list), materials (Moodle files, Teams files, books), grades and posts where a service has them.
- Shortcuts: one registry of actions that drives Ctrl+K, the `?` overlay and the key hints on buttons, so a
  shortcut cannot exist without being shown. `?` is the usual key for the overlay (Google Cloud console, Dynatrace,
  GitLab).
- Mail as chat (details of the user's decision below): bubbles without quoted history; the reply box opens with
  the last message's reply-all list, removable chips; a new mail is a new chat with a subject field. Prior art:
  Spike groups mail by participant set and defaults to reply-all; Delta Chat files a sender-only reply into the
  group, which hides who got it; Missive keeps mail and chat apart.

### Findings

- WebUntis lets this student list 154 classes, 319 teachers and 193 rooms through the week view's page config
  (`api/public/timetable/weekly/pageconfig?type=1|2|4`); `getTeachers` is refused. `getTimetable` returns class
  timetables but nothing for a teacher, the week view's data endpoint does (2026-12-06).

## Next steps

1. Storage and users: SQLite with migrations, OIDC login, per-user Microsoft accounts, prefs and MCP tokens. Done when
   a wiremock IdP login works end to end and two users see only their own data.
2. Mail. 3. Absences, WebUntis, letter, timetable. 4. Moodle. 5. Books. Each done when its ported Python tests pass,
   per user.
6. MCP: the designed tools and OAuth with scopes, on top of API v1. Done when a client signs in through OAuth and
   sees only the tools and kinds it was granted.
7. Container image and compose; the website moved to `frontend/web/`; docs/API.md updated; Python removed. Done when `podman build` succeeds and the image serves
   the frontend and `/healthz`.
8. Review rounds (security, correctness, performance); findings fixed or listed.
9. Unified search: the reconciler first, then the store and embedding measurements on the whole data, then search.
10. Rename, hide and reorder for teams, channels, chats, Moodle courses and books (the user's choice of scope
    replaces separate designs for team rearranging and for renaming more items).
11. Pins in the Mail tab: design them with the user first.
12. WebUntis school search in Settings. Proposal: the public school search Untis Mobile uses
    (`mobile.webuntis.com/ms/schoolquery2`, `searchSchool`), which returns the server and login name.
13. Cleaner upstream calls, auth and multi-user improvements, the copyable compose file, a security audit.
14. One task list for Teams and Moodle assignments: design it with the user first.
15. API v1: the agreed routes, shapes and errors, an OpenAPI document and generated website types. Done when the
    website runs on v1 alone and the type check fails on a stale schema.
16. Postgres instead of SQLite (user, 2026-11-26), before the deploy. Done when `just check` passes, the local
    instance runs on Postgres with the imported `school.db` and the kept vectors, and `school.db` support is gone.
17. Deploy to the homelab (user, 2026-11-26): image `ghcr.io/danid3v-slop/uschool` built from `DaniD3v-Slop/uschool`,
    `uschool.danidev.vip` reachable over the VPN only, the embedder with a CPU cap, and the locally computed vectors
    imported. Done when the user signs in there and a search by meaning finds an embedded text.
18. After the deploy (user, 2026-11-26): a visible Hide button on list rows; prefetch a page's data while its link is
    hovered, since every page takes a moment to load; the progress of embedding the user's texts in the website.
19. Later (user, 2026-12-06): events over MCP through the new MCP extension for sending events, so a connected app
    can listen for new mail and similar. Find out which extension and its status first.
20. Later (user, 2026-12-06): read the pages behind a subject's own links into the search index, like files.
