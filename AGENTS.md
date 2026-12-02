# uschool

Personal school hub (HTL Spengergasse): Microsoft Teams client, school mail, assignments, WebUntis absences, Moodle and
digi4school books. Rust server at the root (`src/`), React frontend in `frontend/web/`. Read README.md, docs/API.md and PLAN.md.
AI-written fork of galsever/school (fullslop mode).

- Mode: fullslop. Commits `fullslop-type(scope): summary`, no co-author lines.
  Push to `slop` (DaniD3v-Slop/uschool), never to `upstream`.
- Build only through `just`: cargo and npm run in podman containers, offline on a read-only tree (`just fetch` and
  `just npm-ci` are the only networked steps). Never run cargo, npm or the app's dependencies on the host.
- Tests mock every upstream with wiremock. Never test send, turn-in, submit or delete against real school accounts.
- A rejected WebUntis or digi4school login is never retried: the school locks accounts.
- Never log a Moodle file URL (it carries the token); reqwest errors go through `without_url()`.
- `mod_assign_save_submission` replaces all plugin data: always go through `moodle::save_submission`.
- Book page SVGs are served only with the CSP headers in `books`. Never copy book pages or text into commits or docs.
- Message HTML from Teams is untrusted in the frontend: always `safeHtml`; mail bodies only into `MailFrame`.
- A new route or changed shape goes into docs/API.md in the same commit.
