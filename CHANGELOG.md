# Changelog

## 3.5.0

A score for every change, styles that move, components, Arabic and Hindi,
HTTP/2, and frames of other sites in processes of their own.

- **The public web tests run on every push** (web-platform-tests, 3,428
  files). 3.4.0 passed 61,881 of its checks, 3.5.0 passes 90,548 of 108,584,
  83.4 %. The run's page shows the score and what got better or worse, and the
  run fails when something that passed no longer does. See CONTRIBUTING.md.
- **Styles that move and turn.** CSS animations and transitions, the Web
  Animations interface, `transform` with `rotate`, `scale`, `translate` and
  perspective, `filter` and `backdrop-filter`, `mix-blend-mode` and
  `clip-path`.
- **Layout.** Columns, container queries and subgrid.
- **Components.** Shadow trees with slots, styles of their own, `::part`,
  `::slotted`, `:host`, events that keep their inside to themselves, custom
  elements in all their forms, declarative shadow trees.
- **Arabic, Hebrew, Hindi and other scripts.** Letters join, vowel signs stand
  where they belong, text from right to left (`dir`, bidirectional text) in
  pages, tables, lists and form fields, lines that break as the language
  wants.
- **Faster pages.** HTTP/2, with many requests at a time over one connection,
  and connections that are kept for the next request.
- **Frames of other sites are in processes of their own.** A page can't share a
  process with an advert or a payment form of another site any more. Mouse,
  keyboard, menus, messages and ports go between them through the window,
  and a room gets nothing of another site whatever it says about frames.
- **Referrers.** Servers learn where a request comes from as in other
  browsers, with `Referrer-Policy`, `referrerpolicy` and `rel=noreferrer`.
  Before, CoGgg sent no `Referer`, which some sites need.
- **`location = address` goes there.** It did nothing before, and many pages
  use it.
- Right clicks work in frames, Back and Forward go through the pages of a frame
  whose tab is in a room, and Tab goes through links as well as fields.
- Sizes and addresses that scripts ask for (`link.href` and many others) are as
  the standards say.
- **The JavaScript engine is 0.4.0** and turns WebAssembly and regular
  expressions into machine code, too; programs in WebAssembly run five to
  sixteen times as fast. It is no longer copied into this repository but comes
  from [its own](https://github.com/theraghavraman/coggg-js), at a fixed
  version.
- **`min()`, `max()` and `clamp()` with percentages** work, sums and nested
  functions included: `width: min(1180px, 100% - 40px)`, which many sites
  use for their main column, was ignored, so the page lost its side margins.
  The same goes for the other lengths that take percentages (`max-width`,
  margins, padding, `flex-basis`, grid tracks), and the inspector says what
  the percentage is of.
- `gap`, `row-gap` and `column-gap` take percentages.
- A width or padding that comes out below zero, as `calc(50% - 600px)` does
  in a small window, is zero.

## 3.4.0

Each site in a process of its own, in a sandbox, and a new name.

- **Cognet is now CoGgg**, its rendering engine CoGgg Engine and its
  JavaScript engine CoGgg JS. The program is `coggg`, its own pages are
  `coggg://`, and the first start moves the profile from Cognet's folder to
  CoGgg's (on macOS `~/Library/Application Support/CoGgg`, on Windows
  `%APPDATA%\CoGgg`, elsewhere `~/.local/share/coggg`), with history,
  bookmarks, cookies, settings, extensions and what sites keep.

- **Separate processes.** The pages of each site run in a process of their
  own, a room, which runs their scripts and draws everything below the
  toolbar. The window draws the toolbar, the tabs, the address bar, menus and
  extensions' pages, and sends a room only the parts of the picture that
  changed. A link, redirect or form to another site moves the tab to that
  site's room, and Back and Forward go across rooms. When a room crashes,
  only its own pages are lost; the others go on. `coggg://processes` lists
  the rooms.
- **A room asks the window for everything outside it**: the network,
  cookies, the cache, what sites keep (storage, IndexedDB, the Cache
  interface, service workers), fonts and the clipboard. The window checks
  every request and refuses anything that belongs to another site.
- **A sandbox around each room**: on Linux no new privileges, Landlock and a
  seccomp list of 46 system calls; on macOS `sandbox_init`; on Windows low
  integrity, a job object and mitigation policies. Each room tests its walls
  when it starts and says what is in place.
- Pages of different sites that open each other (`window.open`) send each
  other messages across rooms (`postMessage`, `opener`, `event.source`).
- Extensions work beside pages in rooms: their scripts and styles for pages,
  messages to and from their background scripts, `executeScript`,
  `insertCSS`, scripts they register while running, blocking rules and their
  entries in the right-click menu.
- `--one-process` runs every page in the window as before (the headless tools
  always do); `--no-sandbox` leaves out the sandbox.
- New scripts check pages that try to hang or exhaust the browser
  (`scripts/check-hostile.py`, with 55 such pages), to-do apps
  (`scripts/check-apps.py`) and sample extensions
  (`scripts/check-sample-extensions.py`).
- **Starts on macOS again.** Builds made since 3.1 ended there before the
  window opened: the memory allocator took a lock that needs memory itself.

## 3.3.0

Extensions made for Chrome, 3D graphics, and apps that work offline.

- **Extensions.** Those made for Chrome (manifest version 3) can be added on the
  new page **Extensions**, from a folder or a `.zip` or `.crx` file. Their
  scripts run in the pages they are made for, apart from the page's own; they
  have background scripts, a button with its page, a panel at the side, items
  in the menu of a right click, keyboard shortcuts, a word in the address bar,
  and rules that block and change requests. uBlock Origin Lite works, with its
  settings and its tool for removing parts of a page; of the 103 sample
  extensions that Google publishes, 89 start without an error. The page says what each one may do,
  and one that asks for more has to be allowed it first.
- **3D graphics (WebGL 1 and 2)**, by a compiler for shaders and a rasterizer
  written for Cognet. The processor draws, on all of its cores, not the
  graphics card: models, charts and simple scenes run well, large games
  don't. Three.js, Babylon.js, PixiJS and p5 work.
- **Apps that work offline.** Service workers answer for their pages, and
  `caches` keeps files for them. Clear browsing data removes both.
- **Text in drawings.** Letters in SVG are drawn, in pages and in picture files:
  the labels of charts and the badges on project pages were missing until now.
  Drawings follow more of a page's CSS, and are drawn anew in the size they
  are shown in.
- Style sheets and selectors with escaped quotes or brackets are read
  correctly.
- `console.log` fills in `%s` and the like; `console.time` and
  `console.count` count.
- Very large scripts (up to 32 MB) are read.

## 3.2.0

Bigger web apps: pages that draw, stay connected, work in the background, keep
data and hold other pages.

- **Pages inside pages.** An `<iframe>` holds a whole page, with its own
  scripts, scrolling, links and forms, as deep as eight pages in each other.
  Pages of one site use each other's objects directly; pages of different sites
  can only send each other messages. `sandbox`, `srcdoc`,
  `X-Frame-Options` and `frame-ancestors` are obeyed, and what a frame of
  another site keeps is apart from what that site keeps in a tab of its own.
- **Tabs that scripts open** (`window.open`, links with a `target`) and the page
  that opened them can send each other messages, as sign-in windows do.
- **Canvas.** `<canvas>` with all of its 2D drawing: shapes, gradients,
  patterns, pictures, letters, shadows, blending, clipping, single pixels and
  `Path2D`; `OffscreenCanvas` and `ImageBitmap` too. No WebGL yet.
- **WebSockets**, also encrypted ones.
- **Workers.** Scripts that run beside the page on a thread and with an engine of
  their own; shared workers, `MessageChannel` and `BroadcastChannel`.
- **IndexedDB**, and `localStorage` that is still there the next time. Clear
  browsing data removes both; a private window keeps nothing.
- Scripts follow the moving mouse, its buttons, the wheel and the keyboard as in
  other browsers (`mousemove`, `pointerdown`, `wheel`, `keydown` …), and
  controls answer the click, not the press.
- `document.open`, `document.write` and `document.close` write a page anew.
- **Round corners** cut off what is inside: round pictures, canvases and frames,
  and boxes with `overflow: hidden`.
- **Borders** can be dashed, dotted, double, carved (`groove`, `inset`) and
  raised (`ridge`, `outset`). A page's background covers the whole window.
- **Pages begin sooner.** What every page's scripts need first takes 6
  thousandths of a second instead of 35 and a third of the memory, as it is read
  only once.
- Of the official tests of the language, 82,499 of the 82,500 that are run
  pass; those about several pages in one memory are now among them.

## 3.1.0

Busy scripts become machine code.

- **A compiler to machine code**, written for Cognet like the rest of its
  engine, for Intel and AMD processors and for ARM, Apple's among them. What a
  page's scripts do again and again runs up to eight times faster than in 3.0:
  in the Octane tests, Richards went from 1156 to 8705 points, Crypto from 1737
  to 10,999 and NavierStokes from 2627 to 21,370. Pages open as quickly as
  before; it is work that takes long which gets shorter.
- All official tests that passed before pass with machine code too, on both
  kinds of processors.
- `cognet --no-jit` (or `COGNET_JS_NO_JIT=1`) runs without it.
- Memory is given out and collected more quickly, which helps scripts that make
  many small objects.
- Methods of strings, getters, `super` and functions called by `forEach`,
  `map` and `sort` take less time. Lists that are filled from the end, and the
  `length` of typed arrays, are no longer slow.
- For those who package Cognet: a signed app for macOS now needs the
  entitlement `com.apple.security.cs.allow-jit`, which
  `scripts/package-macos.sh` adds.

## 3.0.0

Cognet has its own JavaScript engine. It was written for Cognet from scratch,
has no dependencies and no unsafe code, and takes the place of Boa. Includes
everything in 2.3.0.

The engine:
- **Two to nine times faster than before**, measured with Octane; pages with
  scripts open sooner, some in half the time, and the program is 5 MB smaller.
- **The whole language** but for `Temporal` and `Intl`: it passes all but one of
  the 82,130 official tests that it runs.
- **WebAssembly**, also with garbage-collected types, exceptions, SIMD and
  64-bit memories. Programs in Rust, Go and C++ run, and Python through Pyodide.
- **TypeScript files run as they are**: `<script type="module" src="app.ts">`.
- Endless and hungry scripts are stopped wherever they are, also inside
  regular expressions and WebAssembly.

Page scripts:
- **Sites made with Next.js, Nuxt, SvelteKit and Astro** come to life and can be
  gone through by their links; so do small apps with the current React, Vue,
  Svelte, Solid, Angular, Lit, Preact, Alpine, htmx and others.
- **Replies are bytes and can be read while they arrive**, so that text a server
  is still writing shows as it comes. `ReadableStream` and its kin, `Request`,
  `EventSource`, `FileReader`, forms with files, `AbortSignal.any`. A reply can
  have 64 MB instead of 8.
- `ResizeObserver` and `IntersectionObserver` follow the page, `matchMedia`
  tells of changes, and `element.animate()` says when it is over.
- **Form fields check themselves**: addresses, patterns, limits, steps and dates,
  not only required ones, with `checkValidity`, `setCustomValidity`, `:invalid`
  and `:valid`. A form is checked before its `submit` event, not after it, and
  the event says which button was pressed.
- **Fields and forms by name** (`form.email`, `document.login`), choices that
  are cleared with `options.length = 0`, all functions of tables, ranges that
  begin and end inside elements, and selections made by scripts.
- `innerText` is what a reader sees, with its line breaks, and without what is
  hidden. `elementFromPoint` finds the element.
- Rules in style sheets can be read and changed (`rule.style`, rules inside
  `@media`), a shorthand such as `margin` also gives `margin-left`, and a sheet
  can be turned off (`disabled`) or removed, for example to change the theme.
- `new Event("x")` can't be cancelled unless it says so. `window.event`,
  `RegExp.$1`, ARIA attributes as properties, `ElementInternals`, `DOMMatrix`.
- Many timers at once are quick.
- `DOMParser` makes whole documents and reads XML. XPath. `URL` follows the
  standard. Templates keep their content to themselves.
- `crypto` gives real random numbers (they came from `Math.random` before),
  digests and HMAC.
- `performance.now()` goes on while a script runs.
- Requests of a page in another tab are no longer lost.
- `getComputedStyle` gives `overflow` without an explanation in words.

Pages:
- **Dialogs and popovers.** A `<dialog>` that isn't open no longer shows. Open
  ones are over the page, with their backdrop; a modal one keeps clicks from the
  page, and Escape closes it. `popover`, `popovertarget` and `commandfor` work
  without scripts.
- `width: fit-content` and its kin also between two given sides, and
  `height: fit-content`.
- What is fixed to the window inside something fixed is placed against the
  window and painted with it.
- **Margins come out of a block at its top and bottom** when nothing is between
  them. Many pages were some pixels longer than in other browsers.
- Floats obey `clear`; boxes taken out of a flex item's flow stand where they
  should; `overflow: clip` and the body's `overflow` don't change the layout.
- Scripts in the head stay in the head, and space and comments around the head
  and body are where the standard puts them.
- `scrollIntoView` scrolls the box around an element, not only the page.

Tools:
- `cjs`, the engine by itself, is in `crates/coggg-js`.
- `COGNET_SCRIPT_SECONDS` sets how long scripts may take. `--wait` goes through
  a page's timers one after the other.

## 2.3.0

Pages that are programs work, and pages look like themselves: their own fonts,
headers that stay in view, and most of what frameworks need. Includes
everything in 2.2.0.

Pages:
- **Web fonts**: `@font-face` with TrueType, OpenType, WOFF and WOFF2 files,
  variable weights, `unicode-range`, and `@import`ed style sheets such as
  Google Fonts'. Text shows at once and changes when the font is there.
- **`position: sticky`**: headers, side bars and table headings stay in view.
- `letter-spacing`, `word-spacing`, `text-indent`, `text-overflow: ellipsis`
  and `pointer-events`.
- **`:has()`**, `:lang()`, `:dir()`, `:scope` and `:defined`. A rule for
  `:root, :host` is no longer dropped as a whole.
- **CSS variables may use others declared after them.** They were lost, which
  took the colours and sizes from many design systems. Variables that double
  in length at each step can no longer use up the memory.
- Boxes on the same layer are above one another in the order of the page, and
  a click goes to the one on top.
- **Absolutely positioned boxes** are centred by `margin: auto`, stay at their
  place in the line when no side is given, and form fields fill the space
  between two given sides.
- Media queries about pixel density (`min-resolution` and the older
  `-webkit-min-device-pixel-ratio`).

Page scripts:
- **JavaScript modules**: `import` and `export`, import maps, `import()`,
  `import.meta.url`.
- **Frameworks**: React, Preact, Vue, Svelte, Angular, Lit, jQuery, Backbone,
  Mithril, Knockout and others run the same to-do app as in Chrome, step for
  step (see `docs/site-checks.md`).
- **The language itself had holes**, which broke scripts in ways that were hard
  to see. `this` was lost in an arrow function inside another; shortening an
  array left its elements in place from the second time on; `{a: {b}, ...rest}`
  left `a` in `rest`; changing a class after it was used could end in a crash
  page; `substr`, `escape` and other old functions were missing; dates such
  as "Jan 5, 2021" couldn't be read.
- **Sizes and styles are right at any time**: a script that changes something
  and then asks how large it is gets the new answer (`offsetWidth`,
  `getBoundingClientRect`, `getComputedStyle`).
- Keys, clicks, double clicks, `focus`, `blur` and `change` come when and in
  the order other browsers send them; `click()` does what a click does; a
  script can set the caret and the selection of a field.
- **Back and Forward work inside a page** that keeps its own addresses
  (`pushState`, `#…`), with `popstate`, `hashchange` and `history.state`.
- `localStorage` lasts from page to page while Cognet is open. It is never
  written to disk, and Clear browsing data empties it.
- `<template>`, `MutationObserver`, `document.write`, `currentScript`, lists
  that follow the page, `TreeWalker`, `Range`, `DOMParser`, `Blob`,
  `TextEncoder`, a small `Intl` (American English), and more.
- A page that stays empty because its script failed says so.

Window:
- Each tab remembers which field you were typing in. A page that finished
  loading in another tab used to take the keyboard away.

Tools:
- `--click-on`, `--double-click-on` and `--hover-on` take a CSS selector;
  `--reload` loads the page again.
- Pages with style-heavy scripts are laid out once for several script steps.

## 2.2.0

The release meant for everyone: safe against hostile pages, usable without
reading a manual, and installable.

Security (please update from 2.1.0):
- A web page could run a `.js` file from your disk as its own script and read
  what it held, with `<script src="file:///…">` or through a server's
  redirect. Web pages can no longer reach files or Cognet's own pages by any
  route, and pages on the internet can no longer load anything from your local
  network or send forms to it. (A public name that points at a private address
  is not detected; see SECURITY.md.)
- Another site could send a form with your sign-in cookies, and Cognet told the
  receiving site that the form was its own. The receiving site now learns which
  site a form comes from (`Origin`), and cookies follow `SameSite`: those that
  don't set it stay out of other sites' forms, as in other browsers.
- Scripts can no longer create or replace `HttpOnly` cookies.
- A page of a few kilobytes with boxes nested in a certain way froze Cognet.
- One page could freeze Cognet for good (loops spread over functions,
  promises, built-in methods or regular expressions) or end it (deeply nested
  `calc()`, scripts or objects; strings and arrays without end). Scripts now
  stop after 10 seconds while a page loads and 4 seconds per event, at 1.5 GB
  of memory, or when nested too deeply; the page stays and the status bar says
  so.
- `https` pages load everything over `https`.
- Requests from scripts to other sites: a preflight is sent when one is
  needed (JSON bodies and extra headers used to be refused or, for headers,
  sent without asking), cookies go along only when the page asks and the
  server agrees, and an `Authorization` header is not passed on by a redirect.
- Sites are told apart with the Public Suffix List, so two `github.io` pages
  no longer share cookies.
- The profile folder and its files can be read only by your account (macOS and
  Linux). Downloads are marked as coming from the internet, so macOS and
  Windows check them before they open.
- The address bar shows a page's address from its start, with the site's name
  standing out and any `user:password@` left out, and says "Not secure" for
  `http`.

New:
- **Search from the address bar.** Words are searched for (DuckDuckGo at
  first); addresses open. Suggestions come from your bookmarks and history.
- **A menu**, and menus on a right click: open or copy a link or picture, copy
  and paste in fields, inspect an element, close other tabs.
- **Zoom** (Ctrl/Cmd with Plus, Minus, 0 or the wheel), per tab.
- **A scroll bar you can drag.**
- **Settings** (`cognet://settings`): search engine, what opens at start,
  JavaScript, zoom, clearing data. Ctrl/Cmd+Shift+Backspace now opens it
  instead of clearing at once.
- **Your last tabs** can come back at start, or from the menu. The window
  keeps its size.
- **Private windows** from the menu, clearly marked.
- **A new tab page** with a search box, bookmarks and recent pages, which is
  also what Cognet now starts with. The demo is the tour linked from it.
- History and bookmarks: remove single entries, clear history, local times.
- Downloads show their progress and stop with Esc; the list can be cleared.
- Typing with an input method (Hindi, Chinese, Japanese, accents) works in the
  address bar, find bar and page fields.
- Full screen (F11), dropping a file on the window, keyboard shortcuts at
  `cognet://help`, licences at `cognet://licenses`.

Pages:
- The bundled fonts are Liberation Sans, Serif and Mono, which have the same
  letter widths as Arial, Times New Roman and Courier New. Pages wrap where
  their authors meant them to; serif text is serif; italics are real italics.
- **Heights work.** Percentage heights, `min-height`, `max-height`, boxes
  stretched to their neighbours' height, and `vw` and `vh` in the size of the
  window. Bars fixed to the bottom of the window show, and what should be
  centred in a tall box is.
- **All CSS colours**: every named colour, `hsl()`, `hwb()`, `lab()`, `lch()`,
  `oklab()`, `oklch()`, `color()`, `color-mix()` and `light-dark()`.
- **Buttons with pictures and formatted text** in them, and **`<details>`**
  that open and close.
- **Pages in any encoding**, not only UTF-8, and forms sent in the page's
  encoding, with `multipart/form-data` and `text/plain`.
- `vertical-align` on a line, `inset`, `margin-inline` and the other properties
  named after the direction of the text, borders that meet at an angle (the
  usual way to draw a triangle), `width: max-content`, `min-content` and
  `fit-content`, `fit-content()` columns, and minimum and maximum sizes of
  pictures.
- Floated menus sit in a row, text is measured with its kerning (labels no
  longer wrap in buttons that fit them), and several boxes in one table without
  rows or cells stay one below the other.
- **Pages that send you on** with `<meta http-equiv="refresh">`; Back skips
  them. Pages that send you in circles are stopped.
- `<noscript>` shows when scripts are off, and only then. Its pictures (often
  trackers) and styles used to load with scripts on.
- A page that stays empty because it is built with JavaScript modules, which
  Cognet can't run yet, says so in the status bar.
- Characters of icon fonts Cognet can't load leave no boxes.
- `clientX` and `clientY` of clicks count from the page, not the window.

Page scripts:
- What a timer asks for (a page, a request, a picture) starts at once. In the
  window it waited until you moved the mouse.
- `addEventListener(…)` works without `window.` in front.
- `scroll` and `resize` events; `load` and `error` for scripts, style sheets
  and pictures; elements reachable by their `id`.
- Style sheets that scripts add, change, turn on or turn off.
- Custom elements (`customElements.define`), without shadow trees.

Fixed:
- `em` and `rem` in grid columns followed a fixed 16 px.
- Dragging a selection out of the window no longer jumps to the top.
- Cookies set by a script's request were lost when Cognet closed.
- Two Cognet windows no longer overwrite each other's bookmarks.
- `cognet --help` names the right version. AltGr characters can be typed on
  Windows.

Packaging:
- Installers: a disk image for macOS, a per-user installer for Windows, a
  `.deb` for Debian and Ubuntu, beside the archives. A sharp app icon on every
  system.
- `THIRD-PARTY-LICENSES.txt` lists everything Cognet includes; it was missing
  from earlier packages.
- The program is about a fifth smaller.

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
