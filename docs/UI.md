# Website spec

What the website must do. It replaces `frontend/web/`, which stays as the feature reference: read its code to learn a
behavior or an edge case, never as a design to copy. The server and its API (docs/API.md, docs/openapi.json) stay as
they are; the website is built against them alone.

Requirement IDs (`N1`, `CH3`) are the checklist a finished website is measured against.

## Ground rules

- **Static.** The build writes plain files: `index.html`, hashed files under `assets/`, and a `.br` and `.gz` copy of
  every text file next to it (the server sends those, see `src/web.rs`). No server rendering, no meta-framework, no
  runtime fetch of code or fonts from another host. Every route is one `index.html` that the server sends for any
  unknown path.
- **Under the page CSP** in `src/web.rs`: scripts only from the site, no inline scripts, no `eval`.
- **Untrusted HTML.** Teams messages, Moodle descriptions and pages are sanitized with DOMPurify before they touch the
  DOM. Mail bodies only render in a sandboxed frame as docs/MAIL.md describes (sanitize, darken, blocked remote images,
  quote split). Links in untrusted HTML open in a new tab.
- **Snappy.** Measured on the deployed build, not dev mode:
  - First load of any page: under 1 s to usable on a warm server cache over LAN; the initial JS under 60 kB brotli.
    Code for rarely used pages (book reader, mail editor, Moodle hand-in) loads on demand.
  - Switching pages paints the new page in the same frame or the next one: lists come from an in-memory cache first,
    then refresh in the background (the server's `Age`/`max-age`/`ETag` rules in docs/API.md).
  - Hovering or focusing a link starts fetching what it opens.
  - Long lists (chats, mail, search hits, book pages) stay smooth at 2000 rows; a book renders only the pages near the
    viewport.
  - No layout shift when data arrives: placeholders have the final size. No spinner for anything under 300 ms.
  - Typing in a search field never waits for the network to show the field's text.
- **Works offline-tolerant.** A failed refresh keeps what is on screen and says so quietly; it never blanks a page.
- **Desktop and phone.** One layout that adapts from 360 px to 2560 px wide. On the phone a detail page covers the list
  with a back gesture/button; touch targets are at least 40 px; long press does what right click does.
- **Keyboard.** Every action reachable without the mouse. See the shortcuts section.
- **Accessible.** Real buttons and links, labels on icon buttons, visible focus, `prefers-reduced-motion` honored,
  contrast WCAG AA. The main navigation is a `<nav aria-label="Main">` whose links are named by their page (Search,
  Timetable, Chats, Mail, Courses, Assignments, Absences, Settings), so tools can find them.
- **Color scheme.** Follows the system: a designed dark and a designed light theme, not one inverted.
- **One way per action.** No two buttons on screen that do the same thing. No feature shown twice in different places
  unless it is the same component. Every list of one kind (tasks, files, people, courses) is one component that
  behaves the same everywhere it appears, including its right-click menu.

## What good means here

This is a tool a student opens twenty times a day. Design for that:

- Information first. The screen shows the user's data, not chrome. No hero headers, no cards around everything, no
  decorative gradients, no emoji, no illustrations, no "Welcome back!". Empty states say in one line what is missing
  and offer the one action that fixes it.
- Density like a good mail client or IDE: compact rows, aligned columns, tabular numbers for times and counts.
- Hierarchy by type size, weight and spacing before borders and boxes. One accent color, used for what needs
  attention (unread, due today, the current lesson, the primary action), not for decoration.
- Plain words. Labels say what happens ("Turn in", "Hand in 2 files"), never "Submit action" or "Manage". Dates
  relative when near ("in 40 min", "tomorrow 08:00"), absolute otherwise, in the school's locale (German formats:
  `dd.mm.`, 24 h).
- Errors say what failed and what to do, in the place where it failed; a service that isn't connected shows one line
  with a link to connect it, not an error page.
- Confirm only what cannot be undone (send, turn in, vote, delete); everything else just happens and can be undone.
- No modal where a panel or an inline edit works.
- Motion only to show where something went, under 150 ms.

## Navigation and shell

- **N1** Pages: Search, Timetable, Chats, Mail, Courses, Assignments, Absences, Settings. Subjects and Books open from
  where they belong (Courses, a lesson, Settings) and from the command palette.
- **N2** Unread chats and unread inbox mails show as counts on their pages' entries and in the tab title.
- **N3** Every view has its own URL; reload and back/forward restore it, including scroll position of lists, the open
  item, the selected tab and filters. Links from the current website's routes (`/chats/{id}`, `/teams/{id}`,
  `/moodle/{id}`, `/mail/{id}`, `/assignments/{class}/{id}`, `/books/{id}?p=&q=`, `/search?q=&course=`,
  `/timetable?kind=&id=&week=`, `/absences?...`, `/subjects/{id}`, `/settings`, `/connect`, `/consent?request=`,
  `/login`) keep working, by the same path or a redirect.
- **N4** A command palette (Ctrl+K and a visible entry for touch) finds pages, subjects, courses, chats, people, books
  and actions by name, with fuzzy matching, and shows each action's shortcut.
- **N5** One reload action refreshes what is on screen from the school services (`Cache-Control: no-cache`).
- **N6** `/api/v1/events` keeps the search status live; the indexing state is visible where search is.
- **N7** 401 goes to `/auth/login?redirect=<current path>`; a service answering `409 not_connected` shows a connect
  link to Settings in place.
- **N8** Desktop notifications for new messages in unhidden chats while the tab is in the background, opt-in in
  Settings; clicking one opens the chat.

## Subjects (the thread through everything)

A subject (`/api/v1/subjects`) groups WebUntis codes, Moodle courses, Teams classes and books under a name and a color.

- **SU1** The subject's color marks it everywhere it appears: lessons, courses, tasks, a chat with its teacher, files,
  search hits.
- **SU2** Setup: create, rename, recolor, reorder, delete subjects; assign codes, courses and books with a search
  field; a code, course or book belongs to one subject at most and moving it is visible. Prefill suggestions by name
  matching for what is not assigned yet, accepted in one action.
- **SU3** A subject page: next lessons and exams, open work (Teams, Moodle, WebUntis homework in one list),
  materials (its courses' files, Teams files, books), grades where Moodle has them, absence rate, and its teachers
  (from `/api/v1/teachers`) with a way to chat with them.
- **SU4** From the current or next lesson, one shortcut opens its subject page.

## Timetable

- **T1** The own week from `/api/v1/untis/week`; any other week by arrows, keys and a date picker; today marked; the
  current lesson and the time till the next one visible.
- **T2** Other timetables: a search field over classes, teachers and rooms (`/api/v1/untis/elements`).
- **T3** Lessons in their subject's color; cancelled, changed, exam and event states readable without color alone;
  substitutions show whom they replace.
- **T4** A lesson opens details in a side panel: times, rooms, teachers (full names), classes, note, the exam and
  homework of that lesson (`/api/v1/untis/agenda`), links to the room's, teacher's and class's timetables and to the
  subject.
- **T5** Exams and homework of the coming days visible from the timetable without opening each lesson.

## Chats and channels

- **CH1** One list of chats, meeting chats and channels with activity (`/api/v1/microsoft/chats`): unread state, last
  message preview, time; filter field; own order first.
- **CH2** A conversation: messages oldest first, opened at the newest, older pages load on scroll up without the view
  jumping; day dividers; consecutive messages of one sender grouped; own messages distinct.
- **CH3** Message content: sanitized HTML, mentions, links, pasted images through `/api/v1/microsoft/media` (full
  screen on click, Esc closes), files open through the files route, meeting recordings as a link with title.
- **CH4** Send (Enter sends, Shift+Enter breaks the line), edit and delete own messages, the text kept per chat while
  switching.
- **CH5** Opening a chat sets its read horizon; the unread count updates without waiting for a refetch.
- **CH6** New chat: a people search (`/api/v1/microsoft/people`), one person opens the existing 1:1, several start a
  group.
- **CH7** A Teams channel shows its posts and, as a second view, its files (folders, size, date; Office files open as
  PDF, a link to open in Office); the team's assignments are one step away.

## Mail

Behavior as docs/MAIL.md describes. In short:

- **M1** Inbox, Sent, Archive; search; unread-only filter; 50 per page, more on scroll; unread dot, attachment mark.
- **M2** A mail opens its whole conversation (`/thread`) like a chat, oldest first, opened at the newest; recipients
  shown only where they differ from the mail before; earlier quotes collapsed except in forwards.
- **M3** MailFrame rendering: sandboxed frame, darkened in dark mode with a per-mail switch to the original look,
  remote images only after "Show images", attachments with size and image thumbnails.
- **M4** Reply, reply all, forward and new mail in one editor: recipients as removable chips with people search,
  bold/italic/underline/lists/links, attachments by button, drop and paste (25 MB total, uploads through
  `/api/v1/uploads`), Ctrl+Enter sends, leaving a written mail asks first.
- **M5** Opening marks the conversation read; the list dots and the count update at once.

## Courses

- **C1** One list of Teams teams and Moodle courses (`/api/v1/courses`), subject color, filter field, own order,
  hidden ones folded at the end. A service in `failed` says so above the list.
- **C2** A team opens at its default channel, the first shown one (General unless another is made default with *Make default*); its channels are listed in own order, hidden folded.
- **C3** A Moodle course opens shaped like Moodle: sections that fold, modules with their type, dates, done state,
  restrictions; files open in one click; descriptions sanitized; page activities inline (`/api/v1/moodle/page`).
- **C4** Moodle grades view: course total and graded items with feedback.
- **C5** Moodle choices: options with counts and limits, voting, who voted where shown.
- **C6** Moodle publications: own files with state, everyone's files, upload and remove own files, download all as
  zip.
- **C7** Search within a course (the search route with `course=`).

## Assignments

- **A1** One list of Teams and Moodle tasks (`/api/v1/tasks`) by due date: open ones first, grouped by overdue, today,
  this week, later, no date; done ones (`submitted`, `returned`, `graded`) behind one toggle; subject color and
  course; due and close times relative when near; a service in `failed` says so.
- **A2** One assignment view for both sources (the same component): instructions (sanitized), material, due and
  close, points, the own work with its files and text, the state, feedback and grade.
- **A3** Hand-in: add files (button, drop, paste), remove own files, Moodle online text, turn in / submit, undo turn in
  (Teams), each with the limits the API gives (`maxFiles`, `maxBytes`, `canEdit`, `closes`).

## Absences

Behavior as docs/ABSENCES.md describes.

- **AB1** Days with their absences (times, lessons, late minutes), status excused, partial, open; the sync state and
  when it last pulled; a manual sync (never retried after a rejected login, which shows as such).
- **AB2** An own reason per day, edited inline, saved without a button press.
- **AB3** Pick days and download the Entschuldigung PDF; days without a reason are named before it is requested; days
  already exported marked.
- **AB4** Attendance per subject for semester 1, semester 2, the year or a custom range: held, present, excused,
  unexcused, percent; grouped by the user's subjects.

## Books

Behavior as docs/BOOKS.md describes.

- **B1** The shelf (`/api/v1/books`) with covers, download state and progress, own order, hidden folded.
- **B2** The reader: one long scroll of SVG pages with a selectable text layer (`/text/{n}`), printed page labels,
  contents, go to page, zoom to width; opens at `?p=` and marks `?q=` words.
- **B3** Search inside a book and over all books, results with snippets jump to the page.
- **B4** Remove a downloaded book's files.

## Search

- **S1** One search over files, tasks and books (`/api/v1/search`), best first, results as the user types (debounced,
  stale answers dropped); filter by kind and by course or book; more on scroll.
- **S2** A hit shows title, where (course or book, `at`), the snippet with marked words, date; it opens the file at
  its page, the task, or the book page.
- **S3** Index status (`/api/v1/search/status`, live via events): files read, waiting, by name only, texts embedded;
  a sync button.

## Own names, hiding, order

- **P1** Courses, channels, chats, books, people and tasks: rename, hide/show and reorder through one context menu
  (right click, long press, and a keyboard key on the focused row) that is the same everywhere the item appears.
  Reorder by drag and by Alt+Up/Down.
- **P2** Changes show at once (optimistic) and roll back with a message if the server refuses.

## Settings and account

- **ST1** Connections: Microsoft (device code flow on `/connect`), WebUntis (with the school search
  `/api/v1/untis/schools`), Moodle, digi4school; each shows connected/blocked and lets the user reconnect or
  disconnect. A rejected login is never retried automatically.
- **ST2** Sessions: list, sign out one, sign out all others; sign out this one.
- **ST3** Connected apps (MCP grants): list, change scopes, remove. `/consent` page for new grants.
- **ST4** Search index status and subject setup entry.
- **ST5** Notifications on/off, theme override (system, light, dark).
- **ST6** Delete the account, confirmed by typing.
- **ST7** `/login` and `/connect` work before any service is connected, and the first visit leads through connecting.

## Keyboard shortcuts

- **K1** One registry of actions drives the command palette, a `?` overlay and the key hints shown on buttons, so a
  shortcut cannot exist without being shown.
- **K2** Pages on Alt+1 … Alt+8 (physical keys, so Option on a Mac works); `g` sequences (`g c` chats and so on);
  `/` focuses the page's search; `j`/`k` or arrows move through lists, Enter opens, Esc goes back or closes;
  `r`/`a`/`f` reply, reply all, forward in mail; `e` edits, `h` hides the focused row.
- **K3** Shortcuts never fire while typing in a field, except Esc and Ctrl+Enter.

## Safety while building and testing

The local instance at `http://127.0.0.1:8788` holds the user's real school accounts.

- Never let a request other than GET reach it from a test: intercept every POST, PUT, PATCH and DELETE (Playwright
  `page.route`) and answer it with a mock. That covers sending, turning in, voting, uploads, prefs, subjects,
  reasons, syncs and book downloads.
- `GET /api/v1/microsoft/mail/{id}` and `/thread` mark mails read: open only mails the list already shows as read.
- Don't hammer the school services: prefer cached reads, reload explicitly only to test the reload.
