# Service logins: what is stored, what could replace the password

AI-written, 2026-11-24. Each user signs in to the hub through Pocket ID (OIDC). Every service login below is per
user, in `school.db`. Read from source code, docs and public frontend code; nothing was sent to a school login.

| Service | What the hub stores now | Best way off the password | Needs the school admin |
|---|---|---|---|
| Microsoft (Teams, mail, files, assignments) | refresh token only | already done: device code as the Teams public client | no |
| WebUntis | server, school, user, password | the Untis Mobile secret from the profile's QR code | no |
| Moodle | user and password, web service token | password once, then tokens only; again about once a term | no |
| digi4school | session cookie only | already done: password once, then the cookie | no |

## WebUntis

**Untis Mobile secret (recommended).** In WebUntis, *Profile → Freigaben → Zugriff über Untis Mobile → Anzeigen*
shows a QR code and its text, `untis://setschool?url=…&school=…&user=…&key=SECRET`. The user pastes that text instead of
a password. For each sync, the hub makes a one-time code from the secret (TOTP: SHA1, 6 digits, 30 s) and calls
`getUserData2017` on `/WebUntis/jsonrpc_intern.do` with `{auth: {clientTime, user, otp}}`. The session it returns works
for `jsonrpc.do` and `api/token/new`, the calls the hub makes today.

- The secret reaches as far as the password does, but it can't be reused on other services and the hub never sees the
  password.
- Untis says the QR login still works at schools that use Office 365 sign-in.
- Unconfirmed:
  - how a user revokes the secret, and whether a password change resets it;
  - whether a school can switch off Untis Mobile access;
  - whether failed one-time codes count toward the account lock;
  - that it works at Spengergasse, which needs one real login.

**Password once, then `getAppSharedSecret`.** The call takes the user name and password and returns a secret; the hub
would drop the password afterwards. That this secret equals the QR key is a guess.

**Office 365 sign-in or Untis Platform OIDC** need the school or Untis. No personal API key for students was found.

## Moodle

The site's public config (`tool_mobile_get_public_config`) answers `typeoflogin: 1` (`LOGIN_VIA_APP`) and no
`identityproviders`, so the only way in without the admin is the app's password login.

**Password once (recommended).** `login/token.php` returns a web service token and a `privatetoken`; the hub drops
the password after that.

- The token lasts `tokenduration`, 12 weeks by default, so the user logs in again about once a term.
- Publications need a website session. `tool_mobile_get_autologin_key` with the `privatetoken`, then
  `admin/tool/mobile/autologin.php`, gives one. Its limits:
  - Moodle answers only the app's user agent, so the hub would have to send it; untested on this site.
  - The `privatetoken` must not be in the query string.
  - The key works only from the IP that asked for it.
  - One key per user every 6 minutes by default; keeping the `MoodleSession` cookie limits that to cold starts.

**Ways that need the admin:**

- Browser or Microsoft login type: `admin/tool/mobile/launch.php` then hands out a token through a
  `moodlemobile://token=…` link the user copies from their own browser. With the current type it refuses
  (`pluginnotenabledorconfigured`).
- QR login: a paid Moodle app plan, the app's user agent, and by default the same IP as the phone that shows the code.
- The *Security keys* page: shows tokens only with `moodle/webservice:createtoken`, which only managers have by
  default. A token made there never expires and the user can reset it.

## digi4school

No token, API key or OAuth client exists; the website's own code uses only cookie sessions under `br/xhr/v2/`. Its one
sign-in link is for LMS.at accounts and works only from that platform. The hub keeps the current way: password once,
then the long-lived cookie. `logoutAll` might let a user end every session; unchecked.

## Sources

- WebUntis secret login: [SchoolUtils/WebUntis](https://github.com/SchoolUtils/WebUntis) at `51576aa`,
  `src/base.ts:948-977`, `src/secret.ts`, `src/qr.ts:38-42`, `src/anonymous.ts:22-40`.
- Where students find the QR code: [HTL Steyr](https://htl-steyr.ac.at/Downloads/023_WebUntis-APP%20bei%20Problemen%20mit%20der%20Anmeldung.pdf),
  [Gymnasium Karthause](https://gymkarthause.bildung.koblenz.de/wp-content/uploads/2026/08/Anmeldung-auf-einem-mobilen-Endgeraet-mit-QR-Code.pdf).
- WebUntis Office 365 SSO: [Untis web help](https://webhelp.untis.at/HTML/WebHelp/uk/untis/wu_office_365_integrationseinstellung.htm),
  [Single Sign On](https://help.untis.at/hc/de/articles/4886717535506),
  [SSO and Untis Mobile](https://help.untis.at/hc/en-150/articles/16515466619548-How-do-I-log-into-Untis-Mobile-if-my-school-has-set-up-SSO).
- WebUntis school lookup: `mobile.webuntis.com/ms/schoolquery2` gives `spengergasse.webuntis.com`, login name `spengergasse`.
- Moodle at `7e0fe78`:
  - token lifetime: `lib/external/classes/util.php:423-424`;
  - autologin: `admin/tool/mobile/classes/external.php:316-329`, `classes/api.php:547`;
  - launch: `admin/tool/mobile/launch.php:60-116`;
  - QR login: `admin/tool/mobile/settings.php:262-295`;
  - security keys: `user/managetoken.php:39-41`, `lib/db/access.php:1969-1977`, `webservice/lib.php:336-375`.
- Moodle login types: [api.php](https://github.com/moodle/moodle/blob/main/public/admin/tool/mobile/classes/api.php)
  (`LOGIN_VIA_APP = 1`, `LOGIN_VIA_BROWSER = 2`, `LOGIN_VIA_EMBEDDED_BROWSER = 3`); the site's answer was read on 2026-11-24.
- Copying the Moodle token from a browser: [moodle-dl](https://github.com/C0D3D3V/Moodle-DL) at `d88b234`, `cli/moodle_wizard.py:112-140`.
