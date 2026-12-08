# API

Routes live under `/api/v1`, the app login under `/auth`. All JSON unless noted. Errors: `{"error": code, "detail": text, "service"?: service}`. `detail` is for people; clients
branch on `error` and `service`. `service` is `microsoft`, `untis`, `moodle` or `digi4school` when the error comes from
or is about that service.

| Status | Code | Meaning |
|---|---|---|
| 400 | `bad_request` | bad input (detail says what), or the service refused the request as malformed |
| 400 | `login_refused` | the service rejected the login being saved (detail says why) |
| 400 / 404 / 502 | `upstream` | the service answered with an error (detail is its message); 400 and 404 keep its status, the rest are 502 |
| 401 | `login_required` | no app session (or no access token with the `app` scope): open `/auth/login` |
| 403 | `forbidden` | a cross-origin write |
| 403 | `login_refused` | the app login was refused (no `service`) |
| 404 | `not_found` | no such route or item |
| 409 | `not_connected` | the service has no working login: connect it again |
| 502 | `upstream` | the app's login provider failed (no `service`) |
| 503 | `unavailable` | the website files are missing |

The website does not retry 400, 401, 404 and 409. Types: `frontend/web/src/lib/types.ts`.

Lists made from the services' answers (mail, tasks, courses, subjects, teams, the timetable) come from the server's
cache at once. Such a response has `Age` (seconds since the service answered), `Cache-Control: private, no-cache,
max-age=N` (how long it counts as fresh) and an `ETag`. When `Age` is above `max-age`, send the request again with
`Cache-Control: no-cache`, which waits for the service, and `If-None-Match` with the tag: `304` means nothing changed.
`Cache-Control: no-cache` on any request also makes it ask Moodle again.

## Account

| Method | Path | Returns |
|---|---|---|
| GET | `/healthz` | `{ok: true}` |
| GET | `/auth/login?redirect=` | 303 to the OIDC provider; after the login back to `redirect` (a path on this site, else `/`) |
| GET | `/auth/callback` | the provider's redirect target: opens the session (`__Host-tm_session` over HTTPS, `tm_session` without); it ends 90 days after the login or after 30 days unused |
| POST | `/auth/logout` | ends this session: `{to}`, the provider's sign-out page for this login (`end_session_endpoint` with `id_token_hint`; Pocket ID then goes to the client's first logout callback URL), or `/` |
| GET | `/api/v1/me` | `{account: {name, email}, connections: {microsoft, untis, moodle, digi4school}}` from the app's own records, without asking the services; `account` as the provider last named the user, empty with `APP_AUTH=none`; 401 without a session |
| DELETE | `/api/v1/me` | deletes the account and everything stored for it (logins, prefs, absences, books, uploads, MCP grants, sessions); the school accounts stay, and the next login starts a new account: 204; 400 with `APP_AUTH=none` |
| GET | `/api/v1/sessions` | the user's sessions, last used first: `[{id, device, createdAt, usedAt, current}]`, `device` such as `Firefox on Linux`; empty with `APP_AUTH=none` |
| DELETE | `/api/v1/sessions/{id}` | signs that session out: 204 |
| DELETE | `/api/v1/sessions` | signs every other session out: 204 |
| PUT | `/api/v1/connections/{service}` | stores the service's login once the service accepted it: 204, or `400 login_refused`; bodies below; not for `microsoft` |
| DELETE | `/api/v1/connections/{service}` | forgets the login (Microsoft's refresh token); what was fetched with it stays, and a login a service rejected stays marked: 204 |
| POST | `/api/v1/connections/microsoft/device` | starts Microsoft's device login: `{state, userCode, url, expiresAt}`; `/api/v1/me` shows its state: `pending`, `done`, `failed`, `expired` |
| GET | `/api/v1/openapi.json` | the OpenAPI description of the converted routes; `just api-types` writes it to `docs/openapi.json` and the website's types |
| GET | `/api/v1/microsoft/me` | the Microsoft account `{id, name, mail}` |

Connections, never with a password: `microsoft` `{connected, device}` (the last device login, or null); `untis`
`{connected, server, school, user, place}`; `moodle` `{connected, url, user, blocked}`; `digi4school`
`{connected, user, blocked}`. `blocked`: the stored login stopped working, enter it again.

## Chats and channels

| Method | Path | Returns |
|---|---|---|
| GET | `/api/v1/microsoft/chats` | `Chat[]` (chats, meeting chats, channels with activity): own order first, the rest newest first. `name` is the own name, `original` the service's; a hidden chat, or a channel of a hidden team, is never `unread` |
| GET | `/api/v1/microsoft/chats/{id}/messages?cursor=` | `{messages: Message[] oldest first, cursor}`; cursor = next older page. A finished meeting recording comes as a message with one file of `type: "recording"` (SharePoint link, title with length); interim recording chunks and transcript notices are left out. `html` is sanitized (ammonia) |
| POST | `/api/v1/microsoft/chats/{id}/messages` | `{text}` -> sends as HTML paragraphs |
| PUT | `/api/v1/microsoft/chats/{id}/messages/{messageId}` | `{text}` -> replaces the text of an own message (204); Teams refuses other people's |
| DELETE | `/api/v1/microsoft/chats/{id}/messages/{messageId}` | deletes an own message for everyone (204) |
| POST | `/api/v1/microsoft/chats/{id}/read` | `{messageId}` (a string) -> sets the read horizon (204) |
| POST | `/api/v1/microsoft/chats` | `{members: [user id]}` (1 to 20 people from `/people` with `user`) -> `{id}`: the one-to-one chat with one person, the existing one when there is one; a new group chat with more. Opening creates no message |
| GET | `/api/v1/microsoft/people?q=` | `Person[]` from 2 characters (shorter: `[]`), best first: the school directory and people you mailed or chatted with. `{id, name, original, hidden, address, user}`; `user` is a school account that chats open with, `address` its mail address or null |
| GET | `/api/v1/microsoft/media?url=` | a pasted image from a message (needs the skype token, so it goes through the server); Teams media hosts only |

## Courses

`GET /api/v1/courses` -> `{items: Course[], failed?: [error]}`: the Teams teams and the current Moodle courses in one
list. The own order comes first, then Moodle's courses by last use, then the teams by name. As with tasks, a service
that isn't connected is left out and one that fails lands in `failed`.

`Course` = `{id, source, name, original, hidden, short?, grade?, channels?}`. `id` is `teams:{teamId}` or
`moodle:{courseId}`, also in the prefs; `short` and `grade` (the course total once graded) are Moodle's, `channels`
(`[{id, name, original, hidden}]` in the own order) a team's. A team opens with its channels' chat routes, a Moodle
course with `/api/v1/moodle/courses/{courseId}`.

## Subjects

The user's own subjects: a name and color over WebUntis subject codes, Moodle courses, Teams classes and books. A code,
course or book is in one subject at most: saving a subject takes its parts out of the others. The absence statistics
count the codes of one subject as one row.

| Method | Route | |
|---|---|---|
| GET | `/api/v1/subjects` | `{subjects: Subject[], untis: [{code, name}]}`: the subjects in the own order and every WebUntis subject of the year's timetable |
| POST | `/api/v1/subjects` | `SubjectInput` -> 201 with the new id; at most 200 subjects |
| PUT | `/api/v1/subjects/{id}` | `SubjectInput`, 204 |
| DELETE | `/api/v1/subjects/{id}` | 204; the courses and books stay |
| PUT | `/api/v1/subjects` | `{order: [id]}`, 204 |

`Subject` = `{id, name, hue, untis, courses, books}`; `SubjectInput` is the same without `id`. `hue` is an OKLCH hue
from 0 to 359, or null to let the website pick one from the name; `untis` holds codes such as `POS1`, `courses` ids
from `/api/v1/courses`, `books` ids from `/api/v1/books`, up to 50 each.

## Files

Every file of every service opens at one route by its file id, which listings carry and which names its source:
`drive:{drive}:{item}` (Teams channel files and assignment files, through Graph), `moodle:file:{path}` (a file of the
Moodle site) and `moodle:pub:{cmid}:{id}` (a file of a Moodle publication). Pasted chat images
(`/api/v1/microsoft/media`) and book pages belong to their message and book and stay there.

| Method | Path | Returns |
|---|---|---|
| GET | `/api/v1/files/{id}?download=&web=` | the file: PDF, images, text, video and audio inline, Office files from Teams converted to PDF, the rest as download; `download=true` always downloads. `web=true` redirects (302) to the file's Office page (Teams files only) |
| GET | `/api/v1/files/{id}/children` | `{items}` of a Teams folder, folders first |
| POST | `/api/v1/uploads?name=` | raw file body, its type as `Content-Type` (max 100 MB, 300 MB waiting per user) -> `{id, size}` for a Moodle submission or publication or a mail; an upload is deleted once used, or after an hour |

A Teams folder item: `{id, name, folder, count, size, modified, webUrl}` (`count` for folders). An unknown id is
`bad_request`. Files of Moodle go through the server because they need the Moodle key, which the browser never sees.

## Teams, names, files

| Method | Path | Returns |
|---|---|---|
| GET | `/api/v1/microsoft/teams` | `Team[]` with channels, in the order and with the names of the course list (Microsoft's list is cached 10 min, prefs apply at once). A channel id opens with the chat routes |
| GET | `/api/v1/microsoft/teams/{teamId}/channels/{channelId}/files` | the channel's folder: `{id, name, webUrl, items}`; its files and subfolders open with the files routes |

Team and channel: `{id, name, original, hidden}`. `original` is always Microsoft's name.

## Own names, hidden flags and order

Courses (Teams teams and Moodle courses), channels, chats and books take an own name, a hidden flag and an own order;
people and tasks take an own name and a hidden flag. They live only in
the hub; the school services never see them.

| Method | Path | Returns |
|---|---|---|
| PUT | `/api/v1/prefs/{kind}/{id}` | body `{name?, hidden?}`, 204. `name` empty or null puts the service's name back (max 80 characters); only the keys you send change |
| PUT | `/api/v1/prefs/{kind}` | body `{order: [id]}` (max 1000), 204. The given items come first in this order; items left out keep their place |

- `kind`: `course`, `channel`, `chat`, `book`, `person` or `task`; anything else is `bad_request`. `id` is the item's id from its listing (`teams:{teamId}` or `moodle:{courseId}` for a course, a book id as a string, a person's `id`, a task's `id`); a bad one is `bad_request`.
- Each list keeps at most 5000 items with a name, hidden flag or position per user; a change past that is `bad_request` and changes nothing.
- Teams and Moodle courses share one order. Channels are ordered within their team: send one team's channels.
  Without an own order a team's channels come in Microsoft's order with `General` / `Allgemein` first. The first
  channel that isn't hidden is the team's default: it opens when the team is opened.
- Listings carry the own name in `name`, the service's in `original`, and `hidden`. Hidden items are still listed; the website folds them away. A hidden team, channel or chat is never `unread`; a hidden team hides and mutes all its channels.
- A person's own name also names their chats without a topic and shows as `from` of their messages.
- The own name also shows in `course.name` of tasks, `className` of Teams assignments, `course` of Moodle's open to-dos and the MCP tools (teams and channels).

## Tasks

`GET /api/v1/tasks` -> `{items: Task[], failed?: [error]}`: the Teams and Moodle assignments in one list, by due date
(none last). A service that isn't connected is left out; one that fails adds its error body (`{error, detail, service}`)
to `failed` while the others still list.

`Task` = `{id, source, title, original, hidden, course {id, name}, due, closes, state, maxPoints}`:

- `id` is `teams:{classId}:{assignmentId}` or `moodle:{courseId}:{cmid}`, `course.id` is `teams:{classId}` or
  `moodle:{courseId}`, `source` is `microsoft` or `moodle`. Each opens in its own service's routes below.
- `title` is the own name (prefs kind `task`), `original` the service's; hidden tasks still list.
- `state`: `open`, `submitted`, `returned` (Teams: returned or excused) or `graded` (Moodle: a released grade).
- `closes`: after it nothing can be handed in (Teams' close date, Moodle's cut-off). `maxPoints` is null for none or a
  Moodle scale.
- Moodle lists assignments due in the last 60 days or later, or opened then when they have no due date; older ones are
  in their course only, since each needs its own status call.

## Teams assignments

| Method | Path | Returns |
|---|---|---|
| GET | `/api/v1/microsoft/assignments/{classId}/{id}` | assignment with instructions, resources and own submission; `canEdit` (add files, turn in) while the work is `working`, `returned` or `reassigned` (returned for revision). A resource is `{id, name, kind, file, url}`: `file` is the file id of a Teams file, `url` any other link |
| POST | `/api/v1/microsoft/assignments/{classId}/{id}/files?name=` | raw file body (max 250 MB) -> added to the own work |
| DELETE | `/api/v1/microsoft/assignments/{classId}/{id}/files/{rid}` | removes a file from the own work |
| POST | `/api/v1/microsoft/assignments/{classId}/{id}/turn-in`, `/undo-turn-in` | 204 |

`classId` is the team id.

## Mail (school Outlook, Graph with the same login)

| Method | Path | Returns |
|---|---|---|
| GET | `/api/v1/microsoft/mail?folder=inbox\|sent\|archive&q=&unread=&cursor=` | `{messages: MailSummary[], cursor}` newest first, 50 per page. `q` searches (as one phrase; quotes and backslashes are dropped), `unread=true` only unread |
| GET | `/api/v1/microsoft/mail/unread` | `{count}` unread in the inbox |
| GET | `/api/v1/microsoft/mail/{id}` | `Mail`: summary plus `cc`, `html`, `files`. **Marks the mail read.** `read` is the state before opening |
| GET | `/api/v1/microsoft/mail/{id}/thread` | `{subject, messages: Mail[]}`: the whole conversation of the mail in every folder (Inbox, Sent, Archive, ...), oldest first, at most 30. Drafts and deleted mails are left out, the mail itself is always in. **Marks its unread mails read**; each `read` is the state before |
| GET | `/api/v1/microsoft/mail/{id}/attachments/{aid}?download=` | the attachment (images and plain text inline, rest as download; a PDF too, since the browser's viewer would show a stranger's file on this origin) |
| GET | `/api/v1/microsoft/mail/{id}/attachments/{aid}/parts/{n}` | a file from inside an S/MIME signed mail, same rules |
| POST | `/api/v1/microsoft/mail/compose` | `{mode: new\|reply\|replyAll\|forward, id?, to[], cc[], subject, html, files[]}` -> 204, saved to Sent. `id` = the mail answered or forwarded (not for `new`). `files[]`: upload ids (`POST /api/v1/uploads`), together at most 25 MB. Replaced `/api/v1/microsoft/mail/send` and `/api/v1/microsoft/mail/{id}/reply` |

- `html` is Microsoft's HTML and untrusted: the website renders it only through `mailHtml` ([MAIL.md](MAIL.md)). Inline images (`cid:`) are already rewritten to the attachment routes.
- `files[]`: `{id, name, size, type, url}`; open `url`, do not build the path yourself (files of signed mails live under `/parts/{n}`).
- `compose`: `html` is the own text as HTML (the website's editor). Replies and forwards go through an Outlook draft (`createReply`, `createReplyAll`, `createForward`): Outlook adds the quoted mail below the own text and, for a forward, the original attachments. Recipients always come from the request, also for replies (`subject` empty = Outlook's `RE:`/`WG:` subject). If anything fails after the draft was made, the draft is deleted. `html` may be empty for a forward or a mail with attachments. Refused with `bad_request` before anything reaches Outlook: no recipient, a bad address, `id` missing or given for `new`, an unknown upload id, over 25 MB. The uploads stay after a failed send, so it can be retried.
- The MCP tools `send_mail` and `reply_mail` still take plain text (`mail.send`, `mail.reply`).

## Absences (WebUntis)

Each user's own WebUntis login (in the database), checked once at WebUntis before it is stored. Only `*.webuntis.com`
hosts are accepted. A rejected login blocks that user's syncing until the login is changed: schools lock accounts, so
nothing retries. Times are minutes since midnight.
Background and rules: [ABSENCES.md](ABSENCES.md).

`sync` = `{connected, lastSync, lastError, blocked, stale}`. An absence entry = `{id, date, start, end, excused, status,
untisReason, late, lateMinutes, units}`. Errors of this area: `400 bad_request` (for the letter: a day without a reason, detail
names the days), `400 login_refused` (detail says why: rejected, school not found, not reachable).

| Route | What |
|---|---|
| `GET /api/v1/untis/absences` | `{sync, name, klasse, days}`; a day has `date, status (excused, partial, open), reason, exportedAt, absences[]` |
| `GET /api/v1/untis/agenda` | `{sync, agenda: {lessons, homework, exams}}` from the last sync: the lessons of this and next week (`date, start, end, subject, subjectLong, teachers, rooms, cancelled, changed, note`, times in minutes), homework given in the last two weeks (`id, subject, given, due, text, remark, completed`) and exams of the next 90 days (`id, date, start, end, subject, name, kind, rooms, text`); a part the school does not show students stays empty |
| `GET /api/v1/untis/elements` | `{classes, teachers, rooms}` whose timetables the user may open (`id, name, long`), live from WebUntis' week view, kept a day; a list the school hides stays empty |
| `GET /api/v1/untis/week?kind=me,class,teacher,room&id=&date=` | the week holding `date` (default today, at most 400 days away) of that timetable, live and kept 15 min: `{name, monday, lessons}`, a lesson `date, start, end, subject, subjectLong, classes, teachers, rooms, state (normal, cancelled, changed, exam, event), note`, each class, teacher and room `id, name, long, was` (`was`: whom a substitution replaces); `409 not_connected` without a usable login |
| `POST /api/v1/untis/absences/sync?force=` | pulls WebUntis when the data is older than 30 min (force: now, at most once a minute); returns `sync` |
| `PUT /api/v1/untis/absences/{date}/reason` | `{reason}`: the own reason of a day (goes into the letter), 204 |
| `POST /api/v1/untis/absences/letter` | `{dates}` -> the Entschuldigung PDF; every day needs a reason; marks the days exported |
| `GET /api/v1/untis/absences/attendance?range=s1,s2,year` or `from=&to=` | `{range, total, subjects, groups, allSubjects}`, per subject `held, present, excused, unexcused, percent` |
| `GET /api/v1/untis/schools?q=` | WebUntis' public school search by name or place (3 to 100 letters): `{schools: [{name, address, server, school}], tooMany}`, `school` being the login name; each query is kept for a day; `502 upstream` when the search does not answer |
| `PUT /api/v1/connections/untis` | WebUntis login `{server, school, user, password, place}`; empty password keeps it; `server` may be a pasted login URL; `school` is the login name, the real name or empty is looked up; one login at WebUntis when the login changed |

## Moodle

The school Moodle (`MOODLE_URL`, default moodle.spengergasse.at) through its mobile app web service. Each user's own
login (in the database), checked once at Moodle before it is stored; a rejected login blocks that user's Moodle calls until
the login is changed. Reads are cached for 60 s on the server. Times are ISO UTC.
A file in a listing is `{id, name, mime, size, modified}` with its file id; images and links to the site's files in
teacher HTML point at the files route.
Errors: 409 `not_connected` (no login, or Moodle rejects it); `bad_request`, `not_found` and `upstream` with Moodle's message.

| Route | What |
|---|---|
| `GET /api/v1/moodle/courses/{id}` | `{id, name, total, grades, sections}`; a section has `modules[]` with `cmid, name, type, url, description (HTML), files[], link, done, restricted, dates[]`, assignments also `status` (none, draft, submitted, reopened) and `grade`. `total` = course total when graded, `grades` = graded items that are not an assignment row |
| `GET /api/v1/moodle/courses/{id}/grades` | every grade item, graded or not (the website uses `grades` of the course instead): `name, type, total, cmid, grade, range, percentage, weight, feedback, gradedAt` |
| `GET /api/v1/moodle/assignments/{cmid}?course=` | the assignment: `description (HTML), attachments, due, cutoff, files, maxFiles, maxBytes, onlineText, submitButton, submission {status, canEdit, needsSubmit, files, text}, feedback` |
| `GET /api/v1/moodle/choices/{cmid}?course=` | a choice activity: `{name, intro (HTML), multiple, answered, canAnswer, note, options[], unanswered[]}`, an option has `id, text, checked, disabled, count, max, people[]` |
| `GET /api/v1/moodle/publications/{cmid}` | a publication (student files): `{own[] {id, name, state}, files[] {id, name, modified, by}, canUpload}`, `id` the file id. The plugin has no app API: read from the Moodle website with a session logged in with the stored password |
| `POST /api/v1/moodle/publications/{cmid}` | `{add: [upload ids], remove: [file names]}` changes the own files through Moodle's own Edit/upload form (limits checked first; a new file with a taken name replaces it; visible to everyone) -> the publication afterwards |
| `GET /api/v1/moodle/publications/{cmid}/zip` | all published files as one zip (Moodle builds it) |
| `POST /api/v1/moodle/choices/{cmid}?course=` | `{options: [ids]}` picks for real -> the choice afterwards |
| `POST /api/v1/moodle/assignments/{cmid}/submission?course=` | `{add: [upload ids], remove: [file names], text}` -> the assignment afterwards. Files already there are kept |
| `POST /api/v1/moodle/assignments/{cmid}/submit?course=` | submits a draft for grading (assignments with a submit button) -> the assignment afterwards |
| `GET /api/v1/moodle/page?file=` | `{html}` of a page activity (untrusted: sanitize); `file` is the file id of its `index.html` |
| `PUT /api/v1/connections/moodle` | `{user, password, url?}`; empty password keeps it |

## Books (digi4school)

The school books from digi4school.at (docs/BOOKS.md), per user. A login is sent to digi4school once and only its session is
stored, never the password; `blocked` means digi4school ended that session and the user has to log in again. A book is
downloaded the first time it is opened; opening one that still has to download needs a session (409 otherwise). A download that would take the user's books past `BOOK_QUOTA_GB` (default 10) ends in state `error`. Page numbers `n` are viewer pages (1-based, all volumes in a row); `label` is the printed page.
Errors: 409 `not_connected`; `bad_request`, `not_found` and `upstream` with digi4school's message.

| Route | What |
|---|---|
| `GET /api/v1/books` | `{connected, user, blocked, books[]}`: a book has `id, code, name, original, hidden, publisher, state (none, loading, text, partial, ready, error), pages, done, error, cover, text`. Own order first, then digi4school's. The shelf is cached 5 min; `Cache-Control: no-cache` reads it again |
| `POST /api/v1/books/{id}/open` | starts the download unless the book is there -> the book: `{id, title, publisher, pages[] {label, w, h}, toc[] {title, page}, state, done, error, text}` (`pages` empty until the text is in) |
| `GET /api/v1/books/{id}` | the same without starting anything; 404 when never opened |
| `DELETE /api/v1/books/{id}` | drops the downloaded files and text, 204 |
| `GET /api/v1/books/{id}/pages/{n}.svg` | one page, images inlined, cached for good; 404 while not downloaded |
| `GET /api/v1/books/{id}/text/{n}` | the page's text runs `[[x, top, width, height, text]]` in the SVG's coordinates; `404` for a book not downloaded or a page it does not have (same for `pages/{n}.svg`) |
| `GET /api/v1/books/{id}/cover.jpg` | first page thumbnail |
| `GET /api/v1/books/search?q=&book=` | full text search (the first 12 different words, all of them, as prefixes except single letters; accents ignored, ß = ss, ae/oe/ue = ä/ö/ü): `[{book, page, label, snippet, title}]`, `\x02...\x03` marks the words; with `book` that book in page order, else the best over all books (200 max) |
| `PUT /api/v1/connections/digi4school` | `{user (email), password}`, both needed |

## Search

One search over the files and assignments of the user's Teams classes and Moodle courses and their downloaded books. Assignments are found by title and instructions, also old ones. Files are found by name, and text files (text types, and code and data files by name) by their text, and with `EXTRACT_URL` set PDF, Word, PowerPoint, Excel and OpenDocument files too (no OCR: scans have no text). A sync fetches what changed in each class's file library (Graph delta) and every current Moodle course's files, then downloads new versions of those files up to `RAG_FILE_LIMIT` MB (default 50). A file the extractor can't read is kept by name only until it changes; while the extractor is down, files wait for the next sync. It runs every night at 03:00 UTC for users who used the app in the last 14 days, and on the user's first search. A service the user isn't connected to drops out of the index. Opening a hit fetches the file fresh.
Words match as in the book search. With `EMBED_URL` set, texts and book pages are also found by meaning, without a shared word: each text is embedded once after it comes in, and until then, or while the embedder is down, the search is by words only.

| Route | What |
|---|---|
| `GET /api/v1/search?q=&kind=&course=&book=&limit=&cursor=` | `{hits[], next, syncing}`, best first (the text, name, book page and meaning rankings fused, course files a bit ahead of book pages, hidden courses, tasks and books a bit lower). A hit is `{kind (file, task, book), id, title, course, place, at, page, snippet, modified, hidden}`: `id` a file id, task id (as in `/api/v1/tasks`) or book id, `title` a task's own name when set, `course` and `place` the file's or task's course id and own course name, `at` where (`line 12`, `p. 3`, `slide 2`, `sheet 1`, or empty; for a book the printed page), `page` the PDF page or book viewer page, `snippet` with `\x02...\x03` around the words, empty for a name match, the start of the text for a match by meaning only. `hidden`: the user hid the task, its course or the book. `kind` and `course` (`teams:{team}`, `moodle:{course}`) or `book` narrow it. `limit` 20, at most 50; `next` is the `cursor` of the next page, up to 200 hits. `syncing`: a sync runs and more hits may follow |
| `POST /api/v1/search/sync` | syncs now unless a sync started in the last 10 minutes: 202 |
| `GET /api/v1/search/status` | `{read, empty, waiting, names, syncing, synced_at}`: counts of the user's files with text in the index, read without text (scans, broken files), waiting for a later sync (a file that failed to download or extract waits 10 minutes, doubled after each failure, up to a week), and found by name only (a type the index doesn't read, larger than `RAG_FILE_LIMIT`, or refused by its source until it changes); `synced_at` the start of the last sync in Unix seconds, null before the first; `texts` the user's file, task and book texts for the search by meaning and `embedded` those with a vector already, both null without `EMBED_URL` |
| `GET /api/v1/events` | server-sent events: `search`, each the status above, one at once, then one after each change, at most one a second; a comment every 15 seconds keeps the connection open |

## MCP

`POST /api/mcp`: MCP over streamable HTTP (stateless JSON-RPC) with an OAuth access token; needs `PUBLIC_URL`, else 404. Tools act for the user who connected the app. Without a valid token: 401 with `WWW-Authenticate: Bearer resource_metadata="<PUBLIC_URL>/.well-known/oauth-protected-resource/api/mcp", scope="..."` (plus `error="invalid_token"` for an unknown or expired one). `tools/list` holds only the granted tools; calling another answers a tool error.

OAuth 2.1 for public clients (MCP authorization 2025-11-25): PKCE S256, `resource` `<PUBLIC_URL>/api/mcp`, no client secrets. Behind a login proxy (the Pocket ID gate, personal-infra `apps/school-hub/mcp-route.yaml`), `/api/mcp`, `/oauth/` and `/.well-known/` stay outside it; `/consent` stays behind it.

| Method | Path | Returns |
|---|---|---|
| GET | `/.well-known/oauth-protected-resource[/api/mcp]` | RFC 9728 metadata: `resource`, `authorization_servers` (`PUBLIC_URL`), `scopes_supported` |
| GET | `/.well-known/oauth-authorization-server` | RFC 8414 metadata; `client_id_metadata_document_supported: true` |
| POST | `/oauth/register` | RFC 7591: `{client_name?, redirect_uris}` (1 to 5, https, http loopback or an app's reverse domain name scheme such as `vip.danidev.uschool:/oauth`, no fragment): 201 `{client_id, ...}`; unused clients go after a day, and at 10,000 clients the least recently used one without a grant makes room |
| GET | `/oauth/authorize` | `response_type=code`, `client_id`, `redirect_uri`, `code_challenge`, `code_challenge_method=S256`, `state?`, `scope?`, `resource?`: 303 to `/auth/login` when signed out, else to `/consent?request=`; a bad request (`state` over 1024 bytes too) is `400 bad_request` here, never sent on to the client |
| POST | `/oauth/token` | form: `grant_type=authorization_code` (`code`, `client_id`, `code_verifier`, `redirect_uri?`) or `refresh_token` (`refresh_token`, `client_id`): `{access_token, token_type, expires_in, refresh_token, scope}` |
| GET | `/api/v1/oauth/requests/{id}` | the consent page's request: `{name, site?, redirectHost, scopes: [{scope, write, ticked}]}`; 404 for another user's |
| POST | `/api/v1/oauth/requests/{id}` | `{scopes}` (at least one): `{redirect}` back to the client with `code`, `state`, `iss` |
| DELETE | `/api/v1/oauth/requests/{id}` | `{redirect}` with `error=access_denied` |
| GET | `/api/v1/oauth/grants` | connected apps: `[{id, name, clientId, scopes, createdAt, usedAt}]`, last used first |
| PUT | `/api/v1/oauth/grants/{id}` | `{scopes}` (at least one): the app's tokens get these scopes at once, 204; 404 for another user's |
| DELETE | `/api/v1/oauth/grants/{id}` | ends the grant and its tokens: 204 |

A `client_id` is either an id from `/oauth/register` or the https URL of a client metadata document (public addresses only, no redirects, at most 16 KB, cached 10 minutes); `site` is its host. Loopback redirect URIs match on any port. Codes and consent requests last 10 minutes and work once. Access tokens last an hour; refresh tokens 30 days from their last use and rotate on every use, and a reused one ends the grant. Token errors are `{error, error_description}` (RFC 6749). A user keeps at most 50 grants; the least recently used goes first.

Scopes: one read scope per kind (`tasks`, `courses`, `chats`, `messages`, `files`, `mail`, `people`, `absences`, `choices`, `books`) and one write scope per area for all its write tools: `classwork_write`, `chats_write`, `mail_write`, `absences_write`. `app` grants no tool: it signs the token in to `/api/v1` with `Authorization: Bearer`, like the session cookie (the Android app); such a request has no session id, so `DELETE /api/v1/sessions` signs every session out. The consent page ticks what the client asked for, or every read scope when it asked for none, and offers a client asking for `app` nothing else; the challenge's `scope` names the reads. Chats show their last message only with `messages`.

Tools (written by an AI) answer compact text, one line per item. Items are named by refs `{kind}:{API v1 id}`, which `list` and `read` show as `ref=`:

| Ref | Item |
|---|---|
| `task:teams:{class}:{assignment}`, `task:moodle:{course}:{cmid}` | a task |
| `course:teams:{team}`, `course:moodle:{course}` | a course |
| `channel:{team}:{channel}` | a team channel: messages, files |
| `chat:{chat}`, `message:{chat}:{message}` | a chat, one of the user's own messages |
| `file:{file id}` | a file or Teams folder (`/api/v1/files/{id}` ids) |
| `mail:{id}`, `person:{id}`, `book:{id}`, `choice:{course}:{cmid}` | a mail, a person, a school book, a Moodle choice |
| `publication:{cmid}` | a Moodle publication: own and shared files |

| Tool | Scope | Does |
|---|---|---|
| `list(kind, in?, query?, state?, since?, until?, cursor?, limit?)` | the kind's | `kind` one of `tasks courses chats messages files mail people absences choices books`; `in` a course (tasks, choices), chat or channel (messages), channel or folder (files) or mail folder; `state` `open` (tasks, absences; default) or `unread` (chats, mail); 30 lines, at most 100; a cursor line when there is more |
| `search(query, kind?, in?, limit?, cursor?)` | `files`, `tasks`, `books` | the search above: `kind` `file`, `task` or `book`, without it the granted ones; `in` a course or book ref; 10 hits, at most 50, each with its ref (a book's with `page=`) and the snippet with `**` around the words |
| `read(ref, page?)` | the ref's kind's | details with the refs inside; a chat or channel shows its newest messages; text files (text types, and code and data files by name) as text in 20000-character parts (`page`), other types by name only; a book's contents, or its page `page` |
| `send(to, text)` | `chats_write` | a Teams message to a chat, channel or person (opens the chat) |
| `mail_send(to, subject, text, reply_to?)` | `mail_write` | a plain text mail; `reply_to` a mail ref, which also needs `mail` |
| `edit(message, text)`, `delete(message)` | `chats_write` | one of the user's own messages |
| `upload(target, name, text \| from)` | `classwork_write` | a file into the own work on a task or a publication (`target`), from `text` or copied from a file ref (`from`, which also needs `files`); Moodle replaces a file of the same name |
| `remove_file(target, file)` | `classwork_write` | a file of the own work on a task or publication (the `file=` that `read` shows) |
| `toggle_turn_in(task)` | `classwork_write` | turns in, or undoes a Teams turn in; Moodle can't undo |
| `excuse(day, reason)` | `absences_write` | the reason for an absence day in the excuse letter; stays local |
| `vote(choice, options)` | `classwork_write` | answers a Moodle choice with `option=` ids |

`list` and `read` show with any read scope, `search` with `files`, `tasks` or `books`. `tools/list` stays under 6000 bytes, since clients send it to the model on every turn. Own display names and order apply; hidden items are listed, marked `(hidden)`.
