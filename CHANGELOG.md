# Changelog

## 2.0.0

First public release.

- `cognet://update`: checks GitHub Releases for a newer version only when you
  press Check now; never in the background, never downloads or installs.
- GitHub Actions: optional signing of the Windows build and signing plus
  notarization of the Mac app from repository secrets; app identifier from
  the `COGNET_BUNDLE_ID` repository variable; update check points at the
  repository that builds it.
- `scripts/package-macos.sh` signs with `COGNET_SIGN_IDENTITY` (hardened
  runtime, secure timestamp) when it is set.
- docs/RELEASING.md: how to publish a release.

## 2.0.0-rc.1

Release candidate: JavaScript.

- Page scripts run through the Boa script engine on Cognet's own document
  tree: DOM, events (click, keys, input, change, submit, load), timers,
  storage, location and history, cookies (not HttpOnly), console.
- `fetch` and `XMLHttpRequest` with same-origin and CORS rules, cookies only
  to the page's own site, no mixed content, no access from public pages to
  the local network.
- Runaway scripts are stopped; `--no-js` / `COGNET_NO_JS=1` turns scripts off;
  `--eval` and `--wait` for headless testing.
- `overflow: auto` / `scroll` boxes scroll with the wheel and from scripts
  (`scrollTop`), with a scroll bar; scrolled-out content can't be clicked.
- Horizontal padding, margins and borders on inline elements.
- New demo: `cognet://demo/script.html`.
- Building needs Rust 1.91 or newer.

## 2.0.0-beta.1

Beta: the first release meant for people outside development to try.

- Crash safety: an engine bug stops one page, shows "Cognet stopped this page",
  and saves a short report (address without query, error, version) to the
  profile's `crash-reports` folder. Other tabs keep working.
- Downloads to the Downloads folder (`--download-dir`, `COGNET_DOWNLOAD_DIR`),
  safe file names, no overwriting, no half files, `cognet://downloads`.
- Images opened directly are shown on their own page.
- `:hover`, `:active`, `:focus`, `:focus-visible`, `:focus-within`, `:target`.
- `::before` / `::after` with `content` (strings, `attr()`, quotes).
- `linear-gradient()`, `radial-gradient()` and `repeating-` forms.
- `box-shadow` (outer, inset, blur, spread, several layers).
- `opacity`, `visibility`, `text-transform`.
- `position: fixed` stays in the window while scrolling.
- New demo: `cognet://demo/effects.html`.

## 1.0.1 and earlier

See the "New in …" sections of README.md.
