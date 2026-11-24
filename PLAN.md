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
- Drafts of the MCP and the RAG (unified search) design for the user to review; then research, plan and start the RAG
  (2026-11-24).
- Teams assignments: upload files and turn in again, also after the work was turned in or returned (2026-11-25).

## Decisions (from the user)

- The MCP server (tool set, shapes, signed links) is designed in planslop once the HTTP API is ported
  (2026-11-24). Until then only the Microsoft tools from slice 1 exist; later slices port no MCP tools.
- App login via OIDC, and multi-user as far as possible (2026-11-24). Where an IdP is needed, use Pocket ID or
  ZITADEL (2026-11-24).
- The release profile stays as it is (thin LTO, one codegen unit); no build-speed tuning of it (2026-11-24).
- One shared SQLite database with versioned migrations; it also holds the service logins (2026-11-24).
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

## Proposals (fullslop, not confirmed by the user)

- Item prefs: table `item_prefs (user, kind, item, name, hidden, position)` for kinds team, channel, chat, course
  and book. `PUT /api/prefs/{kind}/{id}` takes `{name?, hidden?}`, `PUT /api/prefs/{kind}` takes `{order: [id]}` for
  one list (channels per team). Listings return `name`, `original` and `hidden` and come in the own order: ordered
  items first, the rest in the service's order. Hidden means muted where there is unread state. The website moves rows
  through Move up and Move down in the same context menu as Rename and Hide.
- Embeddings for unified search: the user suggested trying the PPLX v2 Context 0.6B model, later (2026-11-24).
- One crate at the repo root: axum, tokio, reqwest (rustls), rusqlite (bundled, FTS5), rmcp for MCP, typst for the letter PDF,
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
- Storage: `DATA_DIR/school.db` (rusqlite, bundled SQLite, `rusqlite_migration` over `migrations/NNNN_*.sql`,
  WAL, file mode 0600). Every user row owns its logins, prefs and later absences and books; large files (book pages)
  stay on disk under a per-user folder. No import from the Python server's files.
- Users and app login:
  - `APP_AUTH=oidc` (default): authorization code flow with PKCE and nonce (`openidconnect`); discovery and keys are
    cached 10 minutes, so a key rotation needs no restart. A user is the pair (issuer, `sub`); who may sign in is decided at the IdP.
  - The pending login is bound to the browser by a short-lived `SameSite=Lax` cookie holding the state.
  - Sessions are random tokens, stored as SHA-256 hashes with an expiry; logout deletes the row.
  - `APP_AUTH=none`: one implicit local user, for development and tests. The password mode is removed.
  - The frontend's login page redirects to `/api/auth/login?redirect=` instead of asking for a password.
- Per-user runtime state: one Microsoft account object per user, kept for the process lifetime (no eviction, so two
  objects never race on the rotating refresh token).
- MCP until its planslop: per-user bearer tokens stored as hashes, issued by `POST /api/mcp/token` (rotates).
- Unified search, open points:
  - Store: Postgres with pgvector (HNSW, iterative scans for the per-user filter), with Postgres's German full text
    search alongside, replacing SQLite for the whole app. The alternative is SQLite plus a separate vector database.
  - Embeddings: text-embeddings-inference (CPU image) serving Qwen3-Embedding-0.6B.
  - Extraction: Kreuzberg 4.x (MIT; its successor Xberg ships an HTTP server image) in its own container without
    network access.
  - Chunking along structure (book paragraphs with their page, a few consecutive chat messages, mail bodies without
    quotes, file sections by heading), without overlap.
  - Books: every book's text is indexed from `assets/content.xml` without downloading its pages.
  - Change feeds: Graph delta for mail, chat messages and drive items; Moodle `core_course_check_updates`.
  - A shared `school-api` crate of request and response types for the server and a terminal frontend.

## Next steps

1. Storage and users: SQLite with migrations, OIDC login, per-user Microsoft accounts, prefs and MCP tokens. Done when
   a wiremock IdP login works end to end and two users see only their own data.
2. Mail. 3. Absences, WebUntis, letter, timetable. 4. Moodle. 5. Books. Each done when its ported Python tests pass,
   per user.
6. MCP planslop: propose the tool set and its auth, implement after approval.
7. Container image and compose; the website moved to `frontend/web/`; docs/API.md updated; Python removed. Done when `podman build` succeeds and the image serves
   the frontend and `/healthz`.
8. Review rounds (security, correctness, performance); findings fixed or listed.
9. Unified search: settle the open points with the user, then build it in slices.
10. Rename, hide and reorder for teams, channels, chats, Moodle courses and books (the user's choice of scope
    replaces separate designs for team rearranging and for renaming more items).
11. Pins in the Mail tab: design them with the user first.
12. WebUntis school search in Settings. Proposal: the public school search Untis Mobile uses
    (`mobile.webuntis.com/ms/schoolquery2`, `searchSchool`), which returns the server and login name.
13. Cleaner upstream calls, auth and multi-user improvements, the copyable compose file, a security audit.
14. One task list for Teams and Moodle assignments: design it with the user first.
15. Drafts for the MCP and the RAG design; then RAG research and plan before building.
