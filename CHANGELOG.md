# Changelog

## 2.1.0

What live sites needed beyond 2.0.1, found by loading GitHub, The Guardian,
BBC News, Wikipedia, MDN and others and comparing before and after. No
site-specific rules.

Rendering:
- Inline `<svg>` is drawn (icons, logos): `currentColor`, `fill`, `stroke`,
  `stroke-width` and `color` from the page's CSS, `var()` in SVG attributes, and symbols and
  gradients shared through `<use href="#id">` and `url(#id)`. Scripts, event
  handlers, links to files and embedded pictures in a drawing are left out.
- `mask` and `mask-image: url()` (also with `-webkit-`): the background
  colour shows through the picture. These icons were solid squares.
- CSS grid: `grid-template-rows`, `grid-template-areas`, `grid-template` and
  `grid`; named lines; `grid-row`, `grid-area` and the four line properties;
  `grid-auto-rows`, `-columns` and `-flow` (`column`, `dense`); `order`;
  `justify-items`, `justify-self`, `align-*`, auto margins and
  `justify-content`/`align-content` for the tracks. Absolutely positioned
  children of a grid are drawn (they were lost).
- `display: contents`, `aspect-ratio`, `object-fit`, `object-position`, and
  the `translate()` part of `transform`.
- Positioned boxes are cut off by an `overflow: hidden` ancestor that
  contains them, and what is cut off can no longer be clicked.
- `data:` addresses work for background images.

Loading:
- Images load up to six at a time; a slow server delays only its own images.
  The page's image limits are unchanged.
- On Windows, a server that never answers is reported as a network delay, as
  on Linux and macOS (it was shown as an unnamed network error).

Security:
- An SVG file can no longer make the SVG library open a picture from the
  local disk.

Packaging:
- The Linux build is made on Ubuntu 24.04, so it runs there and on Debian 13
  or newer systems (glibc 2.39 or later).

## 2.0.1

Follow-up to 2.0.0: modern CSS on real pages, slow pages, packaging.
Walkthrough: docs/RELEASE-2.0.1.md.

Rendering (Cognet's own engine; no site-specific rules):
- `[hidden]` elements are not drawn (user-agent rule from the HTML
  standard; a page's own `display` still wins, as in other browsers).
- `@layer` blocks and `@layer a, b;` statements: rules inside are applied
  with cascade-layer precedence (unlayered > later layers > earlier layers
  for normal declarations, reversed for `!important`, nested layers below
  their parent). 2.0.0 skipped the blocks entirely.
- `@supports` blocks are evaluated (`(prop: value)`, `selector()`, `not`,
  `and`, `or`) instead of skipped.
- Media queries: `em`/`rem` lengths, range syntax (`(width >= 768px)`,
  `(400px <= width < 700px)`), `not`, `(width: N)`, and width-independent
  features answered for a desktop window (`prefers-color-scheme: light`,
  `hover: hover`, `pointer: fine`, no reduced motion).
- The `media` attribute of `<link rel="stylesheet">` and `<style>` is
  honoured; alternate and disabled style sheets are not applied.
- The inspector shows the `@layer` of a winning declaration.

Loading:
- Style sheets and scripts are fetched up to six at a time; the page is
  shown after at most 8 seconds without the ones still loading, with a
  status-bar note. Late files still land in the cache for Reload.
- With JavaScript off (`--no-js`, `COGNET_NO_JS=1`), scripts are not
  downloaded.
- No more 30-second cap on a whole response: connections time out after 30
  seconds without data; a page may take up to 2 minutes while it keeps
  arriving, a style sheet, script or image 30 seconds. Downloads are no
  longer cut off at 30 seconds.
- Timeout errors say what happened (could not connect, no answer, stopped
  after N KB, still arriving at the limit) and that it was a network delay;
  the page shown when Cognet fails while building a page says the problem is
  Cognet's, not the connection.
- `--timing` prints a load's stages to standard error (addresses without
  query, fragment or credentials; nothing is saved).

First run and packaging:
- Linux: a missing X11/Wayland client library no longer ends in a panic;
  Cognet says which packages to install and that the headless tools work
  without them.
- `scripts/smoke-test.sh BINARY`: version, visible text selection, find,
  JavaScript on and off, a download to a temporary folder and the update
  page against a local stand-in for GitHub Releases, in a throwaway home and
  profile; on Linux also the window under Xvfb.
- `scripts/package-linux.sh` packages the Linux archive as the workflow
  does. `scripts/verify-macos.sh ZIP` unpacks a Mac download and checks
  architectures, version, Developer ID signature, hardened runtime,
  timestamp, stapled ticket and Gatekeeper's verdict.
- `scripts/package-macos.sh` refuses to sign for release with the
  placeholder app identifier, can require a universal binary
  (`COGNET_REQUIRE_UNIVERSAL=1`, set by the workflow) and verifies the
  signature deeply.
- The workflow tests each final archive after unpacking it: the Linux
  smoke test, the Windows version and (when signed) `signtool verify`, the
  Mac architectures and signature, or the full check when notarized.

Tests: `cognet-engine/tests/modern_cascade.rs`,
`cognet-browser/tests/slow_pages.rs`; `media_queries.rs` updated for the
newly supported query forms. Fixtures in `fixtures/rendering/` and a local
slow server in `fixtures/network/`.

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
