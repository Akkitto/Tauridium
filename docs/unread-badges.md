# Service unread badges

Sidebar badges represent the unread state reported by a service. They are separate
from Windows notification popups and are never cleared just by selecting a service.
An open chat can still contain unread messages; other chats can still be unread.

## Signals and settings

- The standard browser `navigator.setAppBadge(count)` and `clearAppBadge()` APIs
  update Tauridium's per-service badge. Zero explicitly clears it. A call without
  a count shows an activity indicator (represented as 1). Once a page uses this
  explicit API, that signal takes precedence over recipe DOM estimates until the
  next page navigation. Sites must keep their reported state current.
- Otherwise the immutable service recipe supplies direct and indirect counts.
  Recipe initialization waits for the document to be parsed. After that, the
  native poller samples the latest state at the effective Performance setting
  cadence. An unchanged sample keeps the last accepted count.
- **Unread badge** controls whether the service appears in the sidebar/dock count.
  **Indirect message badge** additionally includes group/channel activity when the
  service reports it separately; off by default. Standard browser APIs provide a
  single total, so Tauridium cannot split that total into message categories.
- Muted badges keep the existing global **Unread badges for muted services**
  preference. Notification popup settings remain independent of badge counts.

## Badge-only recipe callbacks

Keep using `Ferdium.loop` for callbacks with side effects or with inputs that
require every scheduled check. It calls the callback at registration and on each
existing host polling round, including for background services.

For a badge derived from a small DOM container, Tauridium also supports
`Ferdium.watchBadge(callback, options)`. It runs the callback immediately and
returns a cleanup function. Pass a function that resolves the current element
and list the attributes that affect the badge. Keep the callback limited to
reading counts and calling `Ferdium.setBadge`.

```js
if (typeof Ferdium.watchBadge === "function") {
  Ferdium.watchBadge(updateBadge, {
    target: () => document.querySelector(".unread-indicator"),
    attributes: ["data-count"],
  });
} else {
  Ferdium.loop(updateBadge);
}
```

Tauridium coalesces changes within the selected element until the next host
round. A periodic check catches changes outside the observer, up to four host
rounds apart and within 30 seconds when the host cadence permits it. If the
scope is missing or unavailable, Tauridium uses every host round while the service
is selected and visible or badge or notification delivery is enabled. For a
background service with both delivery paths disabled, the interval grows after
unchanged samples. The effective Performance settings still govern polling.
When the callback cannot tolerate skipped checks, use `Ferdium.loop`.

## Telegram and Discord

Hosted Telegram Web A now runs its browser badge path. It previously detected the
embedding Tauri marker and sent counts to Telegram's unrelated desktop commands.
Only `web.telegram.org` gets this compatibility correction; remote native-command
permissions remain closed. Web K keeps its pinned recipe and can read its version
metadata after document parsing. No account data or cache migration is needed.

Discord distinguishes direct mentions from an unread-channel activity indicator.
Reading mentions clears the badge with indirect activity disabled, even if another
channel is still unread. With indirect activity enabled, its indicator remains
until Discord reports that activity read. GitHub continues using its pinned recipe,
with a small reviewed adapter for its header indicator: use it as a direct unread
fallback when no numeric notification count is available, without double-counting
it alongside a numeric count. This preserves the default GitHub badge on other
pages even when indirect/group badges are off. Raw pinned cache files and personal
GitHub recipes are not rewritten.

## Verification and limits

`just test` executes the production injected scripts with unmodified public
GitHub/Discord/Telegram recipes and synthetic unread/read transitions, plus native
count parsing, explicit-zero and settings-boundary regressions. Tests use no real
accounts or messages. Browser API support is generic and needs no recipe for sites
that use it; arbitrary sites still need a maintained recipe or explicit badge API.

Website DOM/API changes, disconnected clients and hibernated services cannot be
made universally reliable by a desktop wrapper. If a badge disagrees with the
service, first check other unread chats/channels and the indirect preference, then
reload that service. Report the service, Web A/K where relevant, Tauridium version,
platform and whether all chats were marked read. Do not include private messages,
sessions, credentials or a personal profile export.

Run `nix run .#unread-badges-smoke` for the account-free production-window tests.
Both Nix architecture CI jobs require these rendered badge assertions, including
stock GitHub cache loading and its indicator-only fallback, Discord direct/channel
preferences, Telegram K metadata detection and explicit browser API clears.
Synthetic screenshots/logs stay in ignored `release/evidence/unread-badges/`;
they are not uploaded or included in release artifacts.
