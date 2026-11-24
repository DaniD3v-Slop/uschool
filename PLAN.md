# Plan: Rust rewrite of the school server

AI-written (fullslop mode).

## Goals (from the user)

- Rewrite the Python server in clean Rust with maintained libraries.
- Keep the frontend; keep the HTTP API compatible wherever that isn't bad design.
- Equivalent behavior to the Python server, but secure, fast and with a low memory footprint.
- Multiple reviews at the end.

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
- The Python server and its requirements are deleted once every route is ported.

## Next steps

1. Scaffold: config, error shape, auth, CSRF, prefs, SPA serving, `/healthz`. Done when `just check` passes and the built
   frontend loads from the Rust server.
2. Microsoft: device login, chats, teams, files, assignments, MCP with these tools. Done when the ported behavior tests pass
   against wiremock upstreams.
3. Mail. 4. Absences, WebUntis, letter, timetable. 5. Moodle. 6. Books. Each done when its ported Python tests pass.
7. Container image and compose; docs/API.md updated; Python removed. Done when `podman build` succeeds and the image serves
   the frontend and `/healthz`.
8. Review rounds (security, correctness, performance); findings fixed or listed.
