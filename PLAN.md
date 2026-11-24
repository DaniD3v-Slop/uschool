# Plan: Rust rewrite of the school server

AI-written (fullslop mode).

## Goals (from the user)

- Rewrite the Python server in clean Rust with maintained libraries.
- Keep the frontend; keep the HTTP API compatible wherever that isn't bad design.
- Equivalent behavior to the Python server, but secure, fast and with a low memory footprint.
- Multiple reviews at the end.

## Decisions (from the user)

- The MCP server (tool set, shapes, signed links) is designed in planslop once the HTTP API is ported
  (2026-11-24). Until then only the Microsoft tools from slice 1 exist; later slices port no MCP tools.
- App login via OIDC, and multi-user as far as possible (2026-11-24).
- One shared SQLite database with versioned migrations; it also holds the service logins (2026-11-24).
- Service logins use the integrated sign-in wherever the service offers one; report what each service supports
  (2026-11-24).

## Proposals (fullslop, not confirmed by the user)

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

## Next steps

1. Storage and users: SQLite with migrations, OIDC login, per-user Microsoft accounts, prefs and MCP tokens. Done when
   a wiremock IdP login works end to end and two users see only their own data.
2. Mail. 3. Absences, WebUntis, letter, timetable. 4. Moodle. 5. Books. Each done when its ported Python tests pass,
   per user.
6. MCP planslop: propose the tool set and its auth, implement after approval.
7. Container image and compose; docs/API.md updated; Python removed. Done when `podman build` succeeds and the image serves
   the frontend and `/healthz`.
8. Review rounds (security, correctness, performance); findings fixed or listed.
