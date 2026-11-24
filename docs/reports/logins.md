# Service logins: what is stored, what could be integrated

AI-written, 2026-11-24. Each user signs in to the hub through Pocket ID (OIDC). Every service login below is per
user, in `school.db`.

| Service | What the hub stores | Integrated sign-in available | Status |
|---|---|---|---|
| Microsoft (Teams, mail, files, assignments) | refresh token only | device code as the Teams public client | integrated, no password |
| digi4school | session cookie only; a rejected password is remembered as a hash in memory | none found | password is used once and dropped |
| Moodle | user and password, web service token | site allows only the in-app password login | password kept, could go (below) |
| WebUntis | server, school, user, password | Office 365 SSO if the school enables it; OIDC for registered apps | password kept |

## Moodle

The site's public config (`tool_mobile_get_public_config`) answers `typeoflogin: 1` and no `identityproviders`.
`1` is `LOGIN_VIA_APP` in Moodle's `tool_mobile` API, so there is no SSO to use.

The password is kept for two jobs: renewing the web service token and the website session that publications need.
The token from `login/token.php` is long-lived. The website session could come from
`tool_mobile_get_autologin_key` with the `privatetoken` the same login returns. Then the hub would store only tokens.
This is unverified against this site: Moodle limits how often an autologin key can be requested, and whether that limit
suits on-demand publication reads needs a test with a real account.

## WebUntis

Every pull is one login and one logout, so the password has to stay unless WebUntis offers a longer-lived credential.
WebUntis supports Office 365 SSO when the school turns it on and maps every user, and an OIDC authorization-code flow
for apps whose client comes from the Untis platform application manager. A self-hosted hub gets no such client without
the school or Untis. Whether Spengergasse has Office 365 sign-in turned on is not checked: its login page would show an
Office 365 button.

## digi4school

No SSO found. The hub logs in once, keeps the session cookie and asks for the password again when the session ends.

## Sources

- Moodle `tool_mobile` login types: [api.php](https://github.com/moodle/moodle/blob/main/public/admin/tool/mobile/classes/api.php)
  (`LOGIN_VIA_APP = 1`, `LOGIN_VIA_BROWSER = 2`, `LOGIN_VIA_EMBEDDED_BROWSER = 3`); the site's answer was read on 2026-11-24.
- WebUntis Office 365 SSO: [Untis web help](https://webhelp.untis.at/HTML/WebHelp/uk/untis/wu_office_365_integrationseinstellung.htm),
  [Single Sign On](https://help.untis.at/hc/de/articles/4886717535506),
  [SSO and Untis Mobile](https://help.untis.at/hc/en-150/articles/16515466619548-How-do-I-log-into-Untis-Mobile-if-my-school-has-set-up-SSO).
- WebUntis school lookup: `mobile.webuntis.com/ms/schoolquery2` gives `spengergasse.webuntis.com`, login name `spengergasse`.
