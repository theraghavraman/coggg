# How CoGgg renders pages

What the engine supports, feature by feature, in the words of each release
note, followed by the full property table and the layout rules. To download or
use CoGgg, start at the [README](../README.md). Newest changes:
[CHANGELOG](../CHANGELOG.md).

A later release can lift a limit an older section mentions; the changelog is
the authority.

**New in 0.2: responsive layout.** CoGgg evaluates `@media (min-width)` and
`@media (max-width)` against the page viewport and re-runs the cascade and
layout when the window is resized, and it lays out a single-line subset of
Flexbox. The inspector tells you which breakpoint a winning declaration came
from (condition, line and the viewport width it matched at) and, for a flex
item, its flex base size, its share of the free space and its resulting size.
Try it at **`coggg://demo/responsive.html`** (linked from the start page as
"Responsive cards (v0.2)").

**New in 0.3: images.** `<img>` elements load real PNG and JPEG files, from
the bundled demo or over HTTPS, and are laid out, painted, hit-tested and
explained by CoGgg's own engine. Sizing follows the HTML `width`/`height`
attributes, CSS `width`, `height` and `max-width` (CSS wins over the
attributes), and the image's own aspect ratio when one dimension is
automatic. Clicking an image in Inspect mode shows its resolved address, load
status, intrinsic size, rendered size and which inputs decided each
dimension; an image that fails to load keeps a box with its alt text and the
inspector says why. Try it at **`coggg://demo/images.html`** (linked from the
start page as "Images (v0.3)").

**New in 0.4: usability.**
- **Address bar:** Cmd+L (Ctrl+L), Cmd+A/C/X/V (Ctrl on Windows and Linux),
  Shift+arrows to select, Option+arrows (Ctrl elsewhere) to move by word,
  Cmd+arrows to jump to the ends, mouse drag and double-click selection.
  Pasted addresses lose surrounding whitespace and line breaks. Shortcuts act
  only on the focused field, and the system clipboard is touched only on an
  explicit Copy, Cut or Paste.
- **Find in page:** Cmd+F (Ctrl+F) opens a search field. Matches are
  highlighted, the bar shows "3 of 12", Enter and Shift+Enter (or Cmd+G and
  Shift+Cmd+G) move between matches and scroll the active one into view, and
  Esc closes it. Highlights stay aligned after scrolling, resizing and image
  loads, and are recomputed for a new page. Try `coggg://demo/find.html`.
- **Navigation:** links to `#fragments` of the same page scroll without
  reloading; Back/Forward return to the scroll position you left; Esc stops a
  page load or, once the page is shown, the remaining image loads; image
  downloads for a page you've left are abandoned; a mistyped address cancels
  a load still in progress.
- **Reading real pages:** code in a font list such as `"Source Code Pro",
  monospace` now uses the monospace face; screen-reader-only text and skip
  links (`position: absolute` with a 1px box or a large negative `left`/`top`)
  are no longer drawn in the page; inline images inside flex columns are
  painted where their line is. Offline copies: `coggg://demo/reading.html`.

**New in 0.5: select and copy page text.**
- Drag across page text to select it. Selection runs across words, bold,
  emphasis, inline code and links, over wrapped lines and across paragraphs.
  Highlights are placed from CoGgg's own line boxes, so they stay on the
  words after scrolling, resizing and image loads.
- Cmd+C (Ctrl+C) copies the selection when the page has focus. Copied text
  follows document order: wrapped lines are joined with spaces, paragraphs
  and blocks are separated by a blank line, `<br>` gives a line break, and
  `<pre>` code keeps its indentation. Hidden text (`display: none` and
  screen-reader-only labels) is never copied.
- Cmd+A (Ctrl+A) selects the whole page, double-click selects a word, and
  Shift+click extends the selection (or, with nothing selected, selects from
  the last plain click). When the address or find field is
  focused, Cmd+A/C/X/V act on that field exactly as in 0.4.
- A click on a link still follows it (on release). A drag that starts on a
  link selects text instead. In Inspect mode a click still selects the
  element. Going to another page clears the selection.
- Cmd+W or Cmd+Q closes the window.
- Try it at **`coggg://demo/select.html`** (linked from the start page as
  "Select and copy (v0.5)").

**New in 2.0 beta: safer, and closer to real sites.**
- **Crash safety.** A bug in the engine on one page no longer closes the
  browser: that page is replaced by a "CoGgg stopped this page" page (Reload
  tries again) and every other tab keeps working. A short report (the page's
  address without its query, the error, the version) is saved in the
  profile's `crash-reports` folder; private windows and headless runs save
  nothing.
- **Downloads.** A link to something CoGgg doesn't display (a zip, a PDF, an
  installer) or that the server marks as an attachment is streamed to your
  Downloads folder (`COGGG_DOWNLOAD_DIR` or `--download-dir` picks another).
  The page stays and the status bar says what was saved. Names come from the
  server or the address, can't leave the folder, never overwrite a file
  (`report (1).pdf`), and a broken download leaves no half file behind.
  `coggg://downloads` lists them. CoGgg never opens or runs a download.
  An image opened on its own is shown on a page of its own.
- **Interaction styles.** `:hover`, `:active`, `:focus`, `:focus-visible`,
  `:focus-within` and `:target` now match, and the page restyles as you
  move, press, tab and follow `#fragment` links (only pages that use them
  pay for it). `:visited` never matches, so pages can't read your history.
- **`::before` and `::after`** with `content` (strings, `attr()`,
  `open-quote`/`close-quote`): badges, icons made of text, quotes, ticks and
  clearfixes. Generated boxes don't count for `:first-child`, `:empty` or
  sibling selectors, as in other browsers. `counter()` isn't generated yet.
- **Gradients:** `linear-gradient()` (angles and `to` sides), `radial-gradient()`
  (circle or ellipse, `at` position) and their `repeating-` forms, in
  `background` and `background-image`.
- **`box-shadow`**, outer and inset, with blur and spread, several layers.
- **`opacity`, `visibility: hidden` and `text-transform`** (uppercase,
  lowercase, capitalize).
- **`position: fixed`** boxes stay in the window while the page scrolls, and
  clicks reach them where they are drawn.

**New in 2.0 release candidate: JavaScript.**
- **Page scripts run.** Inline and external classic `<script>` elements run
  in order after the page loads (since 3.0 on CoGgg's own engine, before that on
  Boa). Scripts change CoGgg's own document
  tree, so the layout, the painting and the inspector stay CoGgg's own, and
  Inspect still explains every box a script makes.
- **The DOM most pages use:** `document.querySelector`/`All`, `getElementById`,
  creating, inserting, moving and removing elements, `textContent`,
  `innerHTML`/`outerHTML`, `insertAdjacentHTML`, attributes, `classList`,
  `dataset`, `style`, `closest`, `matches`, element sizes and positions.
- **Events:** clicks, key presses, typing (`input`, `change`), form `submit`,
  `DOMContentLoaded` and `load`, with capture and bubbling,
  `preventDefault()` and `stopPropagation()`, and `on…` attributes.
- **Timers and the rest:** `setTimeout`, `setInterval`,
  `requestAnimationFrame`, `localStorage`/`sessionStorage` (for the page's
  session), `location`, `history.pushState`, `document.cookie` (never
  `HttpOnly` cookies), `URL`, `console` (shown with `--eval` and in headless
  runs), `matchMedia`, `alert` (shown in the status bar).
- **Network requests from scripts:** `fetch`, `XMLHttpRequest`, `Headers`,
  `FormData` and `AbortController`. A page can read its own site's replies,
  and another site's only when that site allows it (CORS). Cookies go only
  to the page's own site, `https` pages can't load `http`, and a public page
  can't reach your own computer or local network.
- **Safe by design:** scripts can't read files, can't open windows, and a
  runaway loop or deep recursion is stopped (the page shows the error in its
  console) instead of freezing the browser. `--no-js` (or `COGGG_NO_JS=1`)
  turns scripts off. `--eval CODE` runs a line in the page for testing.
- **Scrolling boxes.** `overflow: auto` and `overflow: scroll` boxes scroll
  with the mouse wheel (the box first, then the page once the box reaches
  its end), show a thin bar, and keep content that is scrolled out of view
  from being clicked. Scripts can read and set `scrollTop`.
- **Padding, margins and borders on inline text** (tags, badges, highlighted
  words) now take room on the line and paint around the text.
- Try it at **`coggg://demo/script.html`** (a counter, tabs, a to-do list,
  form checks, a `fetch` and timers) and the new last section of
  **`coggg://demo/effects.html`**.

**New in 2.1: icons, page grids and pictures as on live sites.**
- **Inline `<svg>`** icons and logos are drawn, in the colours the page's CSS
  gives them (`currentColor`, `fill`, `stroke`, `var()`), with symbols shared
  through `<use>`. Drawings can't run scripts or open other files.
- **`mask-image: url()`** icons take their background colour instead of
  showing as solid squares.
- **Grid rows, named areas and named lines**, `grid-row`, `grid-area`,
  automatic column flow, `dense`, and item and track alignment.
- **`display: contents`, `aspect-ratio`, `object-fit`, `object-position`** and
  `transform: translate()`.
- **Images load six at a time**, so one slow server no longer holds up the
  rest.
- Not yet: SVG text, `subgrid`, rotation
  and scaling, gradient masks.
- Try it at **`coggg://demo/icons.html`**.

**New in 2.2: everyday layouts.**
- **Heights.** A percentage height counts when the box around it has a height
  of its own, is stretched by a flex row, a grid or a table row, or fills the
  window; `min-height` and `max-height` hold for every kind of box. `vw`, `vh`
  and their relatives follow the window, and so do `position: fixed` boxes
  placed from the bottom.
- **Colours.** All of CSS Color 4 and `color-mix()`, `light-dark()` (light),
  and `in oklab` and the like in gradients. Colours outside sRGB are clipped.
- **Lines.** `vertical-align` with all its values; kerning counts when text is
  measured; an inline element makes its line at least as tall as its own
  `line-height`.
- **Borders** are drawn side by side and meet at their corners, so a box
  without a size and with one coloured border is a triangle.
- **`<button>`** is a box like others: icons, bold text and flex rows inside
  it. **`<details>`** opens and closes with its marker, and one of several with
  the same `name` closes the others.
- **Sizes from the content:** `width: max-content`, `min-content`,
  `fit-content` and the same as grid columns, with `fit-content(…)`. Floats
  next to each other count side by side.
- **`inset`** and the properties named after the text's direction
  (`margin-inline`, `padding-block`, `border-inline-start`, `inline-size`, …).
- **Tables:** children of a table that aren't rows or cells share one cell.
- **Pictures:** `min-width`, `min-height` and `max-height` keep the ratio.
- **Text encodings** of the Encoding standard, from the byte order mark, the
  server or `<meta charset>`.
- **`<noscript>`** is content when scripts are off and only text when they are
  on; what is in a `<template>` is never loaded or styled.
- **Scripts:** `load` and `error` events of scripts, style sheets and
  pictures; `scroll` and `resize`; style sheets that scripts add, point to
  another file, or switch with `disabled` or `media`; custom elements with
  their callbacks (no shadow trees, no `is=`); elements by their `id` as
  names; `<meta http-equiv="refresh">`.

**New in 5.1: voice calls.**
- **What scripts see** (`coggg-script/src/webrtc.js`): tracks, streams, `mediaDevices`,
  `RTCPeerConnection`. Offers and answers (SDP) are written and read there: one connection
  for all parts (BUNDLE), sound and messages; parts with video are refused. A
  page's receiver has its track before both sides agree what its packets are called.
- **The connection** (`coggg-browser/src/calls/`), in `coggg --network`: `str0m` does ICE,
  DTLS, SRTP and SCTP; the sockets, STUN, TURN (UDP, TCP, TLS), names ending in `.local` and
  proxies are CoGgg's own. Each connection has a thread.
- **Sound** (`coggg-shell/src/calls/voices.rs`), in the page's process: a thread that every ten
  thousandths of a second packs what goes out and unpacks what is due (`opus-pure`).
  `coggg-media/src/voice/` has the queue that evens out late packets (`jitter.rs`), the echo
  canceller (`echo.rs`, a filter of 213 thousandths of a second in the frequencies) and
  the rest of the cleaning (`clean.rs`).
- **Echo** needs to know what is heard when. Each audio graph says when its next piece will be
  heard; `Place` turns that, and the arrival of the microphone's sound, into places on one line
  of time without jumps.
- **The microphone** (`coggg-shell/src/calls/microphone.rs`): `coggg --microphone`, started by the
  window for the rooms the user allowed. `COGGG_FAKE_MICROPHONE=tone:440`, or a file of 32-bit
  values at 48 kHz, takes its place in tests.
- **The mixer** (`coggg-media/src/system/mixer.rs`) waits a little for a sound that comes piece by
  piece instead of playing silence in between.

**New in 5.0: for daily use.**
- **The network's process** (`coggg-browser/src/http/far.rs`, `coggg-shell/src/network.rs`).
  `http::Client` sends a request the same way whether the connection is here or in
  `coggg --network`. The window puts in the cookies and decides what may be asked for; the
  process has the names, the connections and the certificates. A body comes in pieces, and only
  as fast as it is read. If the process stops, what was under way fails and the next request
  starts another. The headless tools and `--one-process` connect themselves.
  `COGGG_NETWORK_PROGRAM=PROGRAM` makes tests go through it.
- **What is sealed** (`seal.rs`): AES-256-GCM, with the file's purpose as the part that is only
  checked, so that one file can't be put in place of another. If the key can't be had,
  nothing is written over what it would open.
- **Passkeys** (`passkeys.rs`, `credentials.js`, `app/asking.rs`): ES256, the "none"
  statement. The sheet in the window is made for other questions too.
- **Dangerous sites** (`safety.rs`): a name is brought to its bare looks (letters that look alike
  are made the same) and compared with known names, the bookmarks and often visited
  sites. A list, if one is chosen, may be of names or in the way of a hosts file.
- **Sound by scripts** (`coggg-media/src/synth/`): a graph of nodes worked out in blocks of 128
  moments, in the page's process; a thread keeps it 50 ms ahead of the loudspeaker, which
  `coggg --media` has. 200 nodes take about a tenth of one processor.
- **Updates** (`updates.rs`, `coggg-shell/src/update.rs`): the signed list, the way to the
  profile's `updates` folder, and the change of programs at the next start. Every
  window holds `running.lock`; only when nobody else does is the program replaced.
- **In a room the toolbar isn't there** for presses, menus and the mouse, not only for the
  eye.

**New in 4.3: 3D pictures by the graphics card, and shared memory.**
- **Who does what.** `coggg-gl::Context` keeps everything a page can ask about, and
  checks every call. If it was given a `Card` (`card.rs`), drawing, wiping, copying
  and reading become `Order`s for that (`carded.rs`). Each picture has a mark that says
  whether the card, the processor or both have it as it is now. What a card can't do
  (textures with whole numbers, points by a list of numbers) makes the context fetch
  everything back and go on with the processor, for good.
- **Shaders** are compiled as before, by `coggg-gl`, to its own simple code. From that
  comes WGSL (`wgsl.rs`), with every loop counted, every index kept inside, and what
  a division by zero gives said. No text of a page's gets to the card's driver.
- **The process** (`coggg-shell/src/graphics/`): `coggg --graphics`, one for each
  room, started by the window when the room has its first 3D picture. It is given
  orders by the room, through the window, which only passes them on. `drawer.rs`
  checks each and does it with `wgpu`. Before and after it goes into its sandbox it
  draws a small picture whose right pixels are known; if they are wrong it isn't used.
  `COGGG_GPU_ERRORS=1` prints what a card complains about.
- **When it stops** in the middle, the drawing it was at is lost; the room goes on with
  the processor and what it still has.
- **Shared memory** (`room/shared.rs`): two pieces of 128 MB for each room, without a
  name, handed on when a process is started. One is for the room's pictures of its
  page, the other for the 3D pictures. Who writes says which part, and doesn't use it
  again until it was told that it has been read. What is read is copied before it is
  looked at, so that a room can't change it in between. Without it (another system, or
  `COGGG_NO_SHARED_MEMORY=1`) pictures go through the pipe.
- **How fast** (1280 by 720, Mesa's driver that draws with the processor): 25 balls with
  light and reflections take 71 ms a picture instead of 299; an empty scene 16 ms both
  ways, which is the time between two pictures.
- **Drawing the page itself with the card** was looked at and left: a changed word or a
  turn of the wheel takes the processor about 2 ms, less than bringing the page's
  letters and pictures to the card would.

**New in 4.2: layout as in other browsers.**
- **Sizes** (`coggg-engine/src/layout/size.rs`): how wide a box is, at least, at
  most and by its content, and its height once the height around it is known.
  A box whose content waits for that height is measured, then fitted
  (`fit_height`).
- **Flexible boxes** (`flex.rs`), **grids** (`grid.rs` places the items,
  `tracks.rs` sizes rows and columns), and what they share (`align.rs`).
- **Lines** (`inline.rs`): the text of a block becomes words, spaces, tabs, edges
  and places where a line may end; `Breaker` makes lines of them, beside floats if
  there are any. `shape.rs` knows where a line may end within a word (`Rules`).
  Balanced lines are made by trying narrower and narrower ones.
- **`-webkit-line-clamp`** is applied to a block that is finished otherwise
  (`inline::clamp`).
- **Inline boxes** have the height of their own font and are found even when there is
  nothing in them (`ItemKind::Here`, `LayoutTree::empty_rect`).
- **Measuring and scrolling** (`coggg-script/src/measure.js`): everything in
  CSSOM View that scripts call. Boxes on their way somewhere are moved with each
  frame; whoever scrolls meanwhile takes over. `hit::hit_all` finds everything at a
  point.
- Tests: `coggg-engine/tests/layouts.rs` (written by hand, and 550 random layouts
  in `tests/layouts/`), `lines.rs`, `coggg-shell/tests/measuring.rs`.

**New in 4.1: typing into the page.**
- **Where a caret can stand** (`coggg-engine/src/caret.rs`): `Rows` puts the
  letters of the layout next to the places in the document they come from, in
  UTF-16 units as scripts count, and moves a caret by letters, words and
  lines or to a point. In a long text only the paragraph around the caret
  is looked at, as long as that is enough.
- **What a key does** (`coggg-script/src/edit.js`): inserting, deleting,
  joining and splitting paragraphs, lists, looks, `execCommand` and the
  `queryCommand…` family. Each change goes through four small steps (a node
  comes, a node goes, a text or an attribute changes), and each step knows how to take
  itself back: that is all there is to undo. The page hears `beforeinput`
  first, with the ranges it is about, and may do it its own way.
- **One selection** (`dom.js`, `carets.rs`, `coggg-shell/src/app/editing.rs`):
  scripts and the window share it. What the mouse marks, `getSelection()`
  says; what a script marks is drawn, and can be copied. Marking something that
  can be edited gives it the keyboard, as in Chrome.
- **Input methods:** unfinished text stands in the page, underlined, with
  `compositionstart`, `compositionupdate` and `compositionend`. Backspace
  takes one sign of a Hindi letter, and a whole emoji.
- **HTML on the clipboard**, both ways (`clipboard.rs`). What is pasted keeps
  its bold, lists and links; scripts, event handlers, style sheets and
  `javascript:` links stay behind.
- **The parser** (`html/`): see "The HTML parser".
- Tests: `coggg-engine/tests/caret.rs`, `html5lib.rs`,
  `coggg-shell/tests/editing.rs` (`EDIT_ROUNDS` says how many rounds of random
  edits), `editors.rs` with editors that others wrote.

**New in 4.0: only what changed is done again.**
- **What changed** (`coggg-engine/src/changes.rs`): the document writes down
  each change (an attribute, a text, children come or gone).
  `Document::index()` keeps lists of elements by tag and `id`.
- **Styles** (`style/reach.rs`, `style/quick.rs`): from its selectors a style
  sheet knows how far a class, an attribute, an `id` or a state can reach:
  the element itself, what is in it, what follows it, or (for `:has()`)
  what is around it. Only those are matched again, and an element's
  children only when something they inherit is different.
- **Layout** (`layout/memo.rs`, `layout/kids.rs`): each block remembers its
  finished box and what it was laid out for (the space, the floats beside it,
  the margins above). Boxes are shared, and a box that only moved is put in its
  place when somebody looks at it.
- **The display list** (`display.rs`): small boxes keep their paint commands.
- **The picture** (`coggg-shell/src/app/keep.rs`): the display lists of the last
  drawing and of this one are compared; the parts that differ, and everything
  that shadows, blurs or filters over them, are drawn again. A page in a
  frame is still drawn as a whole.
- **Early pages** (`coggg-browser/src/early.rs`): after a quarter of a second
  a thread builds a page of the text that has come so far, and again now and
  then. It waits for the style sheets the text names, runs no scripts, and gives way
  to the whole page. In a room the window passes the bytes on as they come.
- **The checking mode:** `COGGG_CHECK_QUICK=1`, for the tests or the browser.
  `tests/quick.rs` and `coggg-shell/tests/keep.rs` make random pages and
  changes; `QUICK_COUNT` and `KEEP_COUNT` say how many.

**New in 3.9: what ordinary pages need.**
- **Sideways** (`layout/mod.rs`, `coggg-shell/src/app/view.rs`): each axis has
  its own `overflow`. `LayoutTree::width` is how far the page reaches to the
  right; every scroller has both offsets. Where one axis scrolls or hides,
  `visible` on the other counts as `auto`, as the standard says; on `<html>`
  and `<body>` it is the page's. Boxes in text that runs from right to left
  start at their right end, and `scrollLeft` is 0 or less there. A wheel
  that a box can't use goes on to the page.
- **The right picture** (`coggg-engine/src/choice.rs`): `srcset`, `sizes`
  (with `calc()` and viewport units), `<picture>` with `media` and `type`.
  The choice is made for the width of the page and the screen's density, and
  again when the window changes; a picture that is sharp enough stays. Media
  conditions are those of style sheets, so `orientation` and `resolution`
  don't match.
- **AVIF** (`coggg-browser/src/avif.rs`): the container is read by CoGgg
  (items, `iloc`, `ipma`, grids, alpha, `irot`, `imir`), the frames by
  `re_rav1d`. Colours by the matrix the file names; wide colours and HDR are
  shown as if they were ordinary ones.
- **Copy and paste** (`prelude.js`, `scripting.rs`): `navigator.clipboard`,
  `ClipboardItem`, `execCommand("copy" | "cut")` and the clipboard events.
- **Policies** (`coggg-browser/src/csp.rs`): the page's fetcher carries them,
  so everything it loads passes one check, each redirect too. What is
  written into the page (scripts, handlers, `<style>`) is asked of
  `dom::Guard`. `style` attributes go when the page is read. `integrity` is
  in the same file, `Strict-Transport-Security` in `hsts.rs`.
- **One name** (`coggg-engine/src/identity.rs`) for servers and scripts.

**New in 3.8: uploading files, printing and screen readers.**
- **Uploading** (`coggg-shell/src/app/uploads.rs`, `coggg-browser/src/uploads.rs`):
  `<input type=file>` with `multiple`, `accept` and `webkitdirectory` asks
  the window for the system's dialog (`rfd`), only after a click or a key.
  The window keeps the paths; the page gets a number for each file, its
  name, size, type and time. `FileList`, `File`, `Blob`, `FileReader`,
  `FormData` and `showPicker()` read the files through the window, which
  checks that the page's site was given them. A form sends them as
  `multipart/form-data`: the room writes where each file goes, and the
  window puts the file in as it sends, from a mapped file, without reading
  it whole. Files dropped on a file input are its files; dropped elsewhere,
  the page hears `dragenter`, `dragover` and `drop` with
  `dataTransfer.files`.
- **Printing** (`coggg-engine/src/paper.rs`, `coggg-shell/src/print.rs`): the
  page is laid out again at the paper's width with `@media print`, and
  `@page` sets the size and margins. It is cut where a sheet is full: not
  through a line, a picture or a row, keeping `orphans` and `widows`, with
  `break-before`, `break-after` and `break-inside` (and the `page-break-`
  names). A table cut in two gets its `<thead>` again on the next sheet.
  Backgrounds are left out unless asked for, as other browsers do.
- **The PDF writer** is CoGgg's own: each face in use becomes a Type 3 font
  with only the letters used, drawn from the face's outlines, and a table of
  the characters each letter stands for, so text can be found and copied.
  Links stay links; pictures keep what can be seen through them; gradients
  are shadings. Shadows, filters, films, frames of other pages and WebGL are
  left out. Streams are packed with Deflate.
- Ctrl+P (Cmd+P) writes the PDF and gives it to the system's PDF viewer to
  print; Ctrl+Shift+P, or the menu's **Save as PDF**, saves it.
  `window.print()` does the same after a click or a key, with
  `beforeprint` and `afterprint`. A page in a room writes its PDF there; the
  window saves it only when it asked or the page was just clicked.
- **Screen readers** (`coggg-engine/src/access.rs`,
  `coggg-shell/src/app/access.rs`): the room works out the page's parts
  from its HTML and ARIA: roles, names (`aria-labelledby`, `aria-label`,
  labels, `alt`, content, `title`), values, states, `aria-live`, places on
  the page; what isn't shown, `aria-hidden` and what is behind a modal
  dialog are left out, and elements that only group others go. Frames of
  the same process are read in their place. Only while the system asks, and
  only what changed, goes to the window, which adds its own parts and tells
  AccessKit. Clicks, the keyboard, new values and showing go back to the
  page. F6 goes from the page to the address field and the toolbar, whose
  buttons Tab goes through with a ring to show where the keyboard is.

**New in 3.7: the window on the graphics card.**
- **Showing the window** (`coggg-shell/src/gpu.rs`): `wgpu` with Metal,
  Direct3D 12, Vulkan or OpenGL. Two pictures go to the card: the window's
  own parts, with the page's part left clear, and the picture a room sent of
  its page. The window sends only the rows that differ from the last
  picture, the room's rows as they arrive. The card copies pixels without
  filtering and puts the window's parts over the page as tiny-skia does, so
  both ways give the same picture; only soft edges over the page (shadows of
  menus) can differ by a step or two.
- A driver that draws with the processor (llvmpipe, WARP) is not used: on
  llvmpipe a picture of the window took 16 ms against 2.4 ms by CoGgg's own
  drawing. `COGGG_GPU_SOFTWARE=1` uses it anyway, for tests.
- The page itself, transforms, filters, blending, frames and films (and until 4.2
  WebGL) are still drawn with the processor, in the room. Scrolling and animations of
  `transform` and `opacity` draw the page again in the room.
- The headless tools never use the card.

**New in 3.6: films and sounds, and full screen.**
- **Files** (`coggg-media`): MP4, WebM, Ogg, MP3, AAC, FLAC and WAV are read
  by CoGgg's own code, from a file of which only parts are loaded; it says
  which bytes it needs next. Requests for films go the way scripts' requests
  go, with `Range`. More than 512 MB from a server without `Range` is
  refused.
- **Decoders** (`coggg-media/src/system/`): the system's own. macOS:
  VideoToolbox, AudioToolbox, AudioQueue. Windows: Media Foundation and
  WASAPI. Linux: GStreamer, loaded with `dlopen` when it is there, and sound
  through PulseAudio, PipeWire or ALSA. Vorbis is CoGgg's own (`vorbis.rs`).
  VP8 plays only on Linux, AV1 where the system has a decoder.
- **`coggg --media`** (`coggg-shell/src/media/`) unpacks and plays; the sound
  is the clock. A page's process feeds it through the window when the page is
  in a room. It has a sandbox of its own: see SECURITY.md.
- **What scripts see** (`media.js`, `captions.js`, `pieces.js`):
  `HTMLMediaElement` with its events and the rule that a page makes no sound
  before a click or a key, `canPlayType()` from what the system can decode,
  `MediaSource` and `SourceBuffer`, `<track>` with WebVTT and text tracks.
  Not there: `audioTracks`, `videoTracks`, `ManagedMediaSource`,
  `MediaSource` in workers, `MediaStream`, `controlsList`, picture in picture,
  `AudioContext`. Times are whole millionths of a second.
- **Controls** (`app/films.rs`) by mouse and keyboard, also with scripts off;
  `object-fit` and the poster (`film.rs`, `layout/replaced.rs`).
- **Full screen** (`top.rs`, `dom.js`, `app/full.rs`): `requestFullscreen()`
  after a click or a key, `exitFullscreen()`, `fullscreenElement`,
  `fullscreenchange` and `fullscreenerror`, `:fullscreen`, `::backdrop`, the
  `webkit` names. The element is drawn in the top layer and the window hides
  its toolbar and tabs. Elements in frames can't fill the screen yet.

**New in 3.5: moving styles, components, other scripts and HTTP/2.**
- **Network** (`coggg-browser/src/http/`): HTTP/2 and HTTP/1.1 by CoGgg's own
  code over `rustls`; up to six connections to a server with 1.1, one with 2.
  No HTTP/3 yet. A page is shown once its style sheets, scripts and pictures
  at the start are there, or after eight seconds.
- **Animations and transitions** (`motion.js`, `style/`), from CSS and from
  scripts; no scroll-driven ones.
- **Transforms, filters, blending and clipping** are painted on canvases of
  their own and put together (`compose.rs`). `clip-path` has no `shape()`,
  `filter` no `url()`.
- **Columns, container queries, subgrid.** A column spanner inside another box
  than the columns' own is laid out in its column.
- **Shadow trees and custom elements**; no scoped registries.
- **Writing systems** (`text/`, `layout/`): joining and marks from the fonts'
  own tables, the bidirectional algorithm, `writing-mode`. The caret and the
  selection in fields go from right to left where the text does.

**New in 3.3: extensions, 3D graphics and apps that work offline.**
- **Extensions** (`coggg-browser/src/extensions/`, `coggg-shell/src/extensions.rs`,
  `coggg-script/src/extension.js`). Manifest version 3 only. Content scripts have
  a world of their own: a second global object on the page's memory, with the
  page's document lent to it (`worlds.rs`), so nodes are shared and objects are
  not. Events, `postMessage` and records of changes cross as plain values.
  There are `runtime`, `tabs`, `windows`, `storage`, `scripting`, `action`,
  `sidePanel`, `offscreen`, `declarativeNetRequest`, `contextMenus`, `commands`,
  `omnibox`, `alarms`, `cookies`, `permissions`, `webNavigation`, `history`,
  `bookmarks`, `notifications`, `identity.launchWebAuthFlow` and `i18n`. Not there:
  events of `webRequest`, `debugger`, `devtools`, `userScripts`, `tabCapture`,
  other programs (`nativeMessaging`), and manifest version 2.
  `COGGG_EXTENSION_LOG=1` prints what their scripts write to the terminal, `calls`
  what they ask for too; `--extension FOLDER` adds one on the command line.
- **WebGL 1 and 2** (`crates/coggg-gl`): the whole of the shader language, instances,
  uniform blocks, float and depth textures, several targets, antialiasing.
  Not there: transform feedback, compressed textures. A drawing that takes
  longer than ten seconds is given up, and the context with it.
- **Service workers** and `caches`: install, activate, `fetch`, `clients`,
  `skipWaiting` and streams. No push and no background sync.
- **Drawings** (`svg_text.rs`): text is written into them as shapes, with
  `text-anchor`, `dominant-baseline`, `textLength` and places for single letters;
  not along a path. Fill rules, line caps and joins, dashes and opacities may
  come from the page's CSS.

**New in 3.2: pages that draw, stay connected and hold other pages.**
- **Frames.** A page in a page (`<iframe>`) has
  an app of its own (`app/frames.rs`), drawn straight into the page around it.
  At most 100 in a page, 200 in a tab, 8 deep. `loading="lazy"` waits until it is
  near. Pages of one site in one tab share the memory of their scripts
  (`agent.rs`, `app/family.rs`), so that `parent.f()` and
  `frame.contentDocument` work as they do elsewhere; to a page of another site
  there are only `postMessage`, `location =`, `close` and `focus`.
- **Frames of other sites** (since 3.5, `app/guests.rs`) are in the room of
  their own site. In the page around, the frame's app has only the last
  picture of the page and passes the mouse, the wheel, keys, focus and menus
  on; the window finds the room, checks what is said and keeps track of which
  page is around which. A frame that goes to another site moves to that site's
  room, one that goes to the site around moves back in. Of a very high frame
  only the part near what can be seen is drawn. Such a page doesn't see the
  frames beside it (`parent.frames[0]`), and `chrome.scripting` reaches only
  the frames of the tab's own site.
- **Windows.** `window.open`, `opener`, names and `target`. A page that a script
  opened in a tab has an engine of its own, so even one of the same site can
  only be sent messages.
- **What frames may.** `sandbox` with its `allow-…` words, `X-Frame-Options`,
  `frame-ancestors`; since 3.9 `frame-src` too. Storage,
  cookies and channels are kept apart for each site around a frame
  (`framed.rs`).
- **Canvas** (`crates/coggg-canvas`): the whole of `CanvasRenderingContext2D`
  but `filter`, `OffscreenCanvas`, `ImageBitmap`, `ImageData`. Up to 16,384 pixels
  a side. Pictures come out as PNG, whatever kind was asked for. The processor
  draws, not the graphics card.
- **WebSockets** (`socket.rs`), messages up to 64 MB, without compression.
- **Workers**, dedicated and shared, classic and modules, on threads of their
  own; `MessageChannel`, `BroadcastChannel`, `structuredClone` with transfers. No
  memory shared between them, no worklets.
- **IndexedDB** (`databases.rs`): all of it; 512 MB for a site. `localStorage`
  is on disk too, 5 million characters for a site.
- **Mouse, pointer, wheel and key events** come as the standards say, also
  `setPointerCapture`. No dragging and dropping, no touch.
- **Round corners** (`Clip` and `Round` in `display.rs`) clip pictures, frames,
  background pictures and what `overflow` keeps inside. Clicks still count in
  the corners.
- **Borders** in all styles (`borders.rs`). The background of `<html>` or
  `<body>` covers the canvas.
- Find in page, the Tab key and Select all stay in the page they were begun in
  and don't go into frames.

**New in 3.0: a JavaScript engine of its own.**
- **The language** is run by [CoGgg JS](https://github.com/theraghavraman/coggg-js),
  which has a repository of its own; its README says what it passes and how
  fast it is, its DESIGN how it works. Since 4.3 `Temporal`, and `Intl` for 449
  languages and regions.
- **Machine code** (3.1) for functions that run often; `--no-jit` turns it off.
  Since 3.5 WebAssembly and regular expressions become machine code, too.
- **WebAssembly** with everything in version 3.0 of its standard, and
  `compileStreaming` and `instantiateStreaming`. It may work 20 seconds longer
  than the ten other scripts have while a page loads.
- **TypeScript**: modules whose address ends in `.ts` or `.mts` run as they are.
  Other browsers don't do that.
- **Limits.** `COGGG_SCRIPT_SECONDS=60` gives scripts another time limit than
  10 seconds for loading and 4 for an event. Since 5.2 those are for pages in the
  window's own process, and in rooms for pages that the user leaves; see
  `room/watch.rs` for who may go on.
- **Requests** carry bytes both ways and can be read while they arrive
  (`response.body`), up to 256 MB. `EventSource`, `Request`, `Blob`, `File`,
  `URL.createObjectURL` (`objects.rs`: the bytes stay in the page's process, 512 MB
  for a page),
  `FileReader`, multipart forms, `AbortSignal.any` and `timeout`.
- **Streams**: `ReadableStream`, `WritableStream`, `TransformStream` and the
  text streams, `CompressionStream` and `DecompressionStream`.
- `crypto.getRandomValues` from the system's random numbers, `randomUUID`,
  `subtle.digest` and HMAC; not the rest of `subtle`.
- **Documents apart from the page** (`DOMParser`, `createHTMLDocument`) are whole
  documents, also from XML. What is in a `<template>` is out of the page.
  XPath 1.0 (`document.evaluate`).
- `ResizeObserver` and `IntersectionObserver` follow the page, `matchMedia`
  tells of changes, and `element.animate()` keeps time and sends its events,
  though nothing moves: the end is shown at once.
- **Forms**: all checks of the HTML standard but those on typing (`tooLong`,
  `tooShort`, `badInput`), in the engine (`validity.rs`), so that scripts, `:invalid`
  and submitting agree.
- **Dialogs and popovers** are in a layer over the page (`top.rs`), in the order
  they were opened. `::backdrop` takes a colour and opacity.
- **Ranges** don't follow later changes of the page. What a person marks with
  the mouse isn't in `getSelection()`.
- **Margins** of a block and its first and last child come together
  (CSS 2.2, 8.3.1), and floats obey `clear`.
- Known gaps: shadow trees (see 2.3), and keeping the place on the screen when
  something above it grows (scroll anchoring).

**New in 2.3: fonts, modules and frameworks.**
- **Web fonts.** `@font-face` with `src` lists, `format()`, `unicode-range`,
  weights (also a range, for variable fonts) and italics; TrueType and CFF
  outlines, WOFF and WOFF2. Kerning comes from the
  font. Bold and slanted cuts a family lacks are made from the nearest one. A
  font is fetched only when text on the page uses it. `@import` with layers,
  media queries and `supports()`.
- **`position: sticky`** against the window or the nearest box that scrolls,
  from any side, kept inside its parent; also table headings.
- **Text:** `letter-spacing`, `word-spacing`, `text-indent`,
  `text-overflow: ellipsis`; `pointer-events: none`.
- **Selectors:** `:has()`, `:lang()`, `:dir()`, `:scope`, `:defined`. `:host`
  and `::slotted()` are understood and match nothing.
- **Custom properties** are worked out after the cascade, in the order they
  depend on each other. Those in a circle are not set; a value longer than
  200,000 characters is not used.
- **Painting order** on one layer is the document's.
- **Modules:** `<script type="module">`, import maps with scopes, `import()`,
  `import.meta.url`, top-level `await`, `nomodule`. Files are fetched like
  other scripts, from other sites only with their permission (CORS).
- **Measuring.** A script that changes the page and asks for a size gets a new
  layout. After a fifth of its time limit has gone into layouts it gets the
  last known sizes instead.
- **History.** Entries a page adds with `pushState` or `#…` belong to the
  page; Back and Forward between them tell it (`popstate`, `hashchange`)
  instead of loading it again. A page can add up to 1,000.
- **Storage** is per site, in memory, 5 MB each and 50 MB together;
  `sessionStorage` is per tab.
- **The page's API** covers what React, Preact, Vue, Svelte, Angular, Lit,
  jQuery, Backbone, Mithril, Knockout, Riot and others use. What a component
  puts in its shadow tree is shown as its ordinary content, without slots or
  styles of its own.

**Fixed in 2.0.1.**
- **Pages built with modern CSS hold together.** Rules inside `@layer` and
  `@supports` blocks were dropped, `em`-based and range media queries
  (`(width >= 768px)`) never matched, `media="print"` style sheets applied
  on screen, and elements marked `hidden` were drawn. Navigation bars came
  out as bulleted lists, collapsed menus filled narrow windows and hidden
  notices showed. Fixtures: `fixtures/rendering/`.
- **Slow pages show up sooner, and can be stopped or retried** (since 4.0
  also while they arrive, see above). A page's
  style sheets and scripts are fetched six at a time instead of one after
  another; after 8 seconds the page is shown without any still loading, and
  the status bar says so (Reload tries again; Esc stops a load). With
  JavaScript off, scripts are no longer downloaded. A page that keeps
  arriving is no longer cut off 30 seconds after it started; a connection
  is given up only after 30 seconds of silence (2 minutes at most for a
  page). Timeout pages say whether the server never answered or stopped
  midway, and that it was a network delay; a page CoGgg failed to build
  says it was CoGgg's problem.
- `coggg --timing --screenshot out.png ADDRESS` prints where a load's time
  went: page request, parsing, each style sheet and script, style, layout,
  paint and images. Addresses are printed without their query.

**New in 2.0: ready to hand out.**
- **Update check.** `coggg://update` (linked from the
  start page as "Check for updates") shows your version; **Check now** asks
  the project's GitHub Releases once whether a newer version is out and
  links to it. Since 5.0 a build made with an update key also does this by itself.
- **Signed builds when you add the keys.** The GitHub Actions build signs
  the Windows `.exe`, and signs and notarizes the Mac app, when the signing
  secrets are set in the repository; without them it builds unsigned as
  before. Your own app identifier goes in the `COGGG_BUNDLE_ID` repository
  variable. Steps: [docs/RELEASING.md](RELEASING.md).
- Try it at **`coggg://demo/effects.html`** (linked from the start page as
  "Effects and interaction (v2.0)").

**Fixed in 1.0.1.**
- In a table with `border-collapse: collapse`, a wide or coloured border on
  an edge cell no longer runs down the table's whole edge; each edge cell
  draws its own outer border.
- Copying part of a table keeps its rows: a tab between cells, a new line
  between rows, so it pastes into a spreadsheet as a table.
- The start page shows the right version (it said v0.8.0), and a test now
  keeps it in step with `Cargo.toml`.
- Code words in the dark page headers of the demos are readable.

**New in 1.0: the CSS real sites use, and a site check.**
- **Custom properties and `var()`**, with fallbacks, inherited like any
  inherited property, in shorthands too (`padding: var(--pad)`). A
  variable that isn't set makes its declaration unset, as CSS says.
- **`calc()`, `min()`, `max()` and `clamp()`** in any length, also inside
  each other. One that mixes a percentage with lengths (`calc(100% - 40px)`,
  `min(600px, 100% - 40px)`) is resolved by layout against the containing
  block.
- **Viewport units:** `vw`, `vh`, `vmin`, `vmax` (and `svh`, `lvh`, `dvh`).
  Styles are worked out per window width, so `vh` uses an 800px tall
  viewport.
- **`box-sizing: border-box`**, including the common `* { box-sizing:
  border-box }`.
- **`display: inline-block`, `inline-flex` and `inline-table`**: laid out as
  their own box, as wide as their content needs, and placed on the line
  with their last line of text on the line's baseline (navigation bars,
  buttons, badges).
- **CSS grid, the common subset:** `grid-template-columns` with lengths,
  percentages, `fr`, `auto`, `minmax()` and `repeat()` (including
  `auto-fill` and `auto-fit`), `grid-column: span N` and `a / b`, `gap`, and
  rows as tall as their tallest item with items stretched to fill them.
  Rows, named areas and `grid-row` came in 2.1.
- **Faster styling:** rules are indexed by the ID, class or tag of their
  last selector part, so the cascade on a 40,000-element page went from
  about 720 ms to 220 ms. `cargo run --release -p coggg-engine --example
  bench` times each stage.
- **Site check:** `scripts/site-check.sh` loads the 22 sites in
  `docs/sites.txt` and writes a report with a screenshot of each;
  `docs/site-checks.md` says what to look for and what isn't expected to
  work yet (JavaScript, web fonts and the rest listed below).
- Try it at **`coggg://demo/modern.html`** (linked from the start page as
  "Modern CSS (v1.0)").

**New in 0.9: forms.**
- **Controls drawn by CoGgg:** text, search, email and password fields,
  text areas, tick boxes, radio buttons, drop-downs and list boxes
  (`<select multiple>`), buttons (`<button>`, submit, reset, image),
  sliders, colour wells and file pickers. Each is sized from its font and
  its `size`, `cols` and `rows`, and CSS `width`, `height`, padding,
  borders, rounded corners and colours style it. Turn on Inspect and click
  one to see how its size was decided.
- **Using them:** click a field and type (the usual caret, selection,
  Cmd+A/C/X/V and word moves work; passwords can't be copied out). Tab and
  Shift+Tab move between controls. Space ticks a box; arrows move between
  radio buttons, step a slider or change a drop-down's choice; Enter or
  Space opens a drop-down's list. Clicking a `<label>` acts on its control.
  Reset buttons put the form back as the page had it.
- **Submitting:** a submit button, or Enter in a field, sends the form.
  GET puts the fields in the address; POST sends them
  `application/x-www-form-urlencoded` (or `text/plain`), never from the
  cache, and a 301, 302 or 303 after a POST is followed with a GET, as
  browsers do. `formaction`, `formmethod`, `formtarget=_blank` and the
  `form` attribute work. Required fields that are empty stop the submit
  and the status bar says which one, unless the form has `novalidate`.
  Files can't be chosen yet, and `multipart/form-data` forms are sent
  url-encoded without files.
- **More selectors:** attribute selectors (`[type=email]`, `^=`, `$=`,
  `*=`, `~=`, `|=`, with the `i` flag), the `+` and `~` combinators,
  `:first-child`, `:last-child`, `:nth-child()`, `:nth-of-type()` and their
  relatives, `:root`, `:empty`, `:not()`, `:is()`, `:where()`, `:link`,
  and the form states `:checked`, `:disabled`, `:enabled`, `:required`,
  `:optional`, `:placeholder-shown`, `:read-only` and `:read-write`, which
  follow what you type and tick. Rules with `:hover`, `:focus` and other
  states CoGgg doesn't track now load but never match; rules with
  pseudo-elements (`::before`) load and match nothing.
- Try it at **`coggg://demo/forms.html`** (linked from the start page as
  "Forms (v0.9)"); it sends to a bundled page that shows what was sent.

**New in 0.8: GIF, WebP, SVG and text in more scripts.**
- **GIF**, including animation: frames are composited with their
  disposal rules and play in the window (screenshots show the first
  frame). Up to 400 frames are kept per image.
- **WebP**, lossy and lossless, still and animated, with transparency.
- **SVG**, drawn with `resvg` at 2× so it stays sharp when scaled, as an
  `<img>` or a background image. SVG files never load scripts, other
  files or embedded pictures, and SVG text is not drawn yet.
- **`data:` URLs** for images (base64 or percent-encoded), as sites use for
  icons.
- **Font fallback.** Characters the bundled DejaVu fonts don't have
  (Chinese, Japanese, Korean and many symbols) are drawn with a system
  font that has them. CoGgg looks in the usual font folders the first
  time such a character appears, tries well-known families first (Noto,
  PingFang, Hiragino, Microsoft YaHei, …), and remembers each file's
  coverage. `COGGG_FONT_DIRS` picks other folders and
  `COGGG_NO_SYSTEM_FONTS=1` turns the search off. Scripts that need
  shaping (Arabic, Devanagari and others) show their letters unjoined.
- Try it at **`coggg://demo/media.html`** (linked from the start page as
  "GIF, WebP, SVG and other scripts (v0.8)").

**New in 0.7: tabs, history, bookmarks, cookies and a cache.**
- **Tabs.** Cmd+T opens a new tab (with CoGgg's new-tab page of
  bookmarks and recent pages), Cmd+W closes one, Cmd+Shift+T reopens the
  last closed tab, Ctrl+Tab / Ctrl+Shift+Tab, Cmd+Shift+] / [ and
  Cmd+1…9 switch between them. Cmd+click or middle-click opens a link in
  a new tab behind the current one, where it loads (images included) in
  the background. Each tab keeps its own Back/Forward history, scroll
  positions, find bar and inspector selection. With two or more tabs a tab
  strip appears under the toolbar; middle-click a tab to close it.
- **History.** Every page you visit is recorded with its title and time.
  Cmd+Y (Ctrl+H on Windows and Linux) opens `coggg://history`, newest
  first.
- **Bookmarks.** The ☆ button or Cmd+D bookmarks the page (★ when it is
  bookmarked; press again to remove it). Cmd+Shift+B opens
  `coggg://bookmarks`.
- **Cookies.** CoGgg keeps cookies the way RFC 6265 describes
  (`Expires`, `Max-Age`, `Domain`, `Path`, `Secure`, `HttpOnly`, and the
  `__Secure-` / `__Host-` prefixes) and sends them back to the sites that
  set them. Third-party cookies are blocked: a style sheet or image from
  another site never sends or receives cookies.
- **HTTP cache.** Pages, style sheets and images are cached following
  `Cache-Control`, `Expires` and `Pragma`; stale entries are revalidated
  with `ETag` / `Last-Modified` and reused on `304 Not Modified`. Reload
  revalidates everything on the page.
- **A profile folder.** History, bookmarks, persistent cookies and the
  cache are kept in `~/Library/Application Support/CoGgg` (macOS),
  `%APPDATA%\CoGgg` (Windows) or `~/.local/share/coggg` (Linux), as plain
  text files. `coggg --private` keeps nothing on disk and `--profile DIR`
  uses another folder. Cmd+Shift+Backspace clears history, cookies and
  the cache (bookmarks stay). The headless tools use no profile unless
  `--profile` is given.

**New in 0.6.2: full flexbox.**
- **Wrapping.** `flex-wrap: wrap` and `wrap-reverse` break items onto new
  lines (rows or columns) when the line is full; `align-content` spreads
  the lines (`stretch` by default, `flex-start`, `flex-end`, `center`,
  `space-between`, `space-around`, `space-evenly`).
- **Shrinking.** Items that don't fit shrink in proportion to
  `flex-shrink` × flex base size. Grow and shrink use the standard
  freeze-and-repeat loop, so an item that hits its `min-*` or `max-*` size
  stops and the others take the rest. Items can't shrink below their
  content's minimum width (or content height in a column) unless
  `min-width: 0` or `overflow` says so, as in other browsers.
- **Alignment.** `justify-content` (all six values), `align-items` and
  `align-self` (`stretch`, `flex-start`, `flex-end`, `center`,
  `baseline`), and auto margins, which take free space before
  `justify-content` does (`margin-left: auto` pushes an item to the end,
  `margin: auto` centres it both ways).
- **Order and direction.** `order`, `row-reverse` and `column-reverse`,
  plus the `flex-flow`, `place-content`, `place-items` and `place-self`
  shorthands. The `flex` shorthand now sets `flex-shrink` too.
- **Min and max sizes.** `min-width`, `min-height` and `max-height` now
  work on all blocks, not only flex items.
- **Absolutely positioned children** of a flex container are no longer
  flex items: they are placed against their containing block.
- **Inspector.** A flex item shows its base size, its hypothetical size
  after min/max, the free space on its line, how much it grew or shrank and
  why, any min/max size that stopped it, and how it was aligned.
- Try it at **`coggg://demo/flexbox.html`** (linked from the start page as
  "Flexbox (v0.6.2)").

**New in 0.6.1: floats, positioning, rounded corners and background
images.**
- **Floats.** `float: left` and `right` (and `align="left|right"` on images
  and tables) take a box out of the flow and put it at the edge; line boxes
  beside it are shortened to the space between the floats, floats stack
  beside each other and move down when there's no room, and `clear` puts a
  box below them. Floats without a width shrink to fit their content.
- **Block formatting contexts.** The root, floats, absolutely positioned
  boxes, table cells, flex items and boxes with `overflow` other than
  `visible` keep their own floats, grow to contain them, and (for blocks in
  the flow) sit beside earlier floats instead of under them.
- **Positioning.** `position: relative` moves a box by `left`/`top`/
  `right`/`bottom` without changing the space it takes. `absolute` takes it
  out of the flow and places it against its nearest positioned ancestor's
  padding box, at its static position when no offsets are given; `left` and
  `right` together stretch it. Positioned boxes paint above normal content
  in `z-index` order (negative ones below it). `fixed` is placed like
  `absolute` against the page and `sticky` like `relative` without offsets.
- **Overflow.** `overflow: hidden` (and `scroll`, `auto`, `clip`) clips the
  content to the padding box. Boxes with `scroll` and `auto` scroll down since
  2.0 and sideways since 3.9.
- **Rounded corners.** `border-radius` (and its longhands) rounds
  backgrounds and borders.
- **Background images.** `background-image: url(...)` (PNG and JPEG),
  `background-repeat`, `background-position` and `background-size`
  (lengths, `cover`, `contain`), also through the `background` shorthand.
  Relative URLs resolve against the style sheet they were written in, and
  the images load with the page's other images.
- **Inspector.** Floats say where they were placed and whether they had to
  move down, cleared boxes how far `clear` moved them, positioned boxes
  which containing block they were placed against.
- Try it at **`coggg://demo/layout.html`** (linked from the start page as
  "Floats and positioning (v0.6.1)").

**New in 0.6: tables and italic text.**
- **Tables are laid out as tables.** The HTML parser follows the standard's
  table rules (implied `tbody` and `tr`, cells and rows closed by the next
  one, content that can't sit in a table moved in front of it), and layout
  builds a real grid: `colspan` and `rowspan`, `<col>`/`<colgroup>` widths,
  captions, header groups first and footer groups last. Column widths come
  from each cell's min-content and max-content widths (CSS 2.1 automatic
  table layout), or from the first row with `table-layout: fixed`. Rows are
  as tall as their tallest cell, and cells are stretched to their rows with
  their content placed by `vertical-align` (`top`, `middle`, `bottom`,
  `baseline`).
- **Both border models.** `border-spacing` for separated borders, and
  `border-collapse: collapse` with the CSS 2.1 conflict rules (hidden wins,
  wider wins, then the stronger style, then cell over row over group over
  table).
- **HTML attributes as styles.** `border`, `cellpadding`, `cellspacing`,
  `bgcolor`, `width`, `height`, `align`, `valign`, `nowrap` on tables and
  cells, `<body bgcolor text>`, `<font color size face>` and `align` on
  `div`, `p` and headings become CSS, ranked below every author rule. The
  inspector names the attribute behind each value, for example
  `HTML attribute cellpadding="4" on <table>`.
- **Quirks mode.** Pages without a standards doctype get the standard's
  quirks rule that tables don't inherit fonts or `text-align` from outside,
  which old table layouts such as Hacker News depend on.
- **Cells without a table.** Elements with `display: table-cell` (or
  `table-row`) and no table around them get an anonymous table, as CSS
  requires.
- **Inspector.** Click a cell to see its row and column, its column's
  min-content and max-content widths (and which cell set them), the used
  width, how the row height was reached and how far `vertical-align` moved
  the content; the table explains the column widths and how spare width was
  shared; collapsed borders say which border won and why.
- **Italic text.** `font-style: italic` and `oblique` (and `<em>`, `<i>`,
  `<cite>`, `<var>`, `<dfn>`, `<address>`) draw the regular face slanted by
  14°, CSS's synthesized oblique, since the bundled fonts have no italic
  faces. Measurements don't change, so line breaks are the same.
- Try it at **`coggg://demo/tables.html`** (linked from the start page as
  "Tables and italic (v0.6)").

No Chromium, Gecko, WebKit, Electron, WebView or third-party HTML/CSS renderer
is involved. CoGgg uses established libraries only for the window (`winit`),
pixel buffer (`softbuffer`), the system clipboard (`arboard`), 2D fills (`tiny-skia`), font metrics and glyph
rasterization (`tiny-skia`, on outlines read by `ttf-parser`), URLs (`url`), TLS (`rustls`,
certificates verified against the operating system's trust store), and
decoding PNG (`png`) and JPEG (`jpeg-decoder`) bytes into pixels. Everything
else about images (fetching, limits, sizing, placement, scaling and blending
the pixels, hit testing and the inspector) is CoGgg's own code; no platform
image decoder is used.

## Setup

You need a Rust toolchain (1.91 or newer; tested with 1.97):

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # if you don't have Rust
```

On Linux the window needs the usual X11/Wayland client libraries at run time.
Desktop installs have them; on a minimal Debian or Ubuntu system install:

```sh
sudo apt install libxkbcommon-x11-0 libx11-6 libxcursor1 libxrandr2 libxi6
```

macOS and Windows need nothing extra.

## Build, test and launch

From the repository root:

```sh
cargo build --release
cargo run --release -p coggg-shell            # opens the window on the bundled demo
cargo run --release -p coggg-shell -- https://example.org/
./target/release/coggg                        # the same binary, run directly
```

On a Mac, `scripts/package-macos.sh` wraps the release binary in an ad-hoc
signed `dist/CoGgg.app`.

Checks that CI or a reviewer would run:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The tests are deterministic and offline: they use the bundled demo, fixed
fixtures, and an HTTP server that the tests start on `127.0.0.1`.

### Headless tools

The same binary can render without a window, which is handy for checking the
renderer and inspector on a machine with no display:

```sh
# PNG of the window as it would look, with Inspect on and an element clicked
./target/release/coggg --screenshot out.png --size 1280x800 --inspect --click 300,400

# Follow a link, go back, type an address (actions run in order)
./target/release/coggg --screenshot out.png --click 190,162 --back --address coggg://demo/guide/next.html

# The inspector report for an element (by id, or the first element with a tag)
./target/release/coggg --explain winner coggg://demo/index.html

# The parsed document tree
./target/release/coggg --dump-tree coggg://demo/malformed.html

# v0.2: inspect a card at a given window size, then resize the window
./target/release/coggg --screenshot wide.png --size 1280x860 --select card-b coggg://demo/responsive.html
./target/release/coggg --screenshot narrow.png --size 1280x860 --select card-b --resize 1000x860 coggg://demo/responsive.html

# v0.3: the image demo at two widths, an image's report, and the inspector on a photo
./target/release/coggg --screenshot images-600.png --size 600x1900 coggg://demo/images.html
./target/release/coggg --screenshot images-900.png --size 900x1750 coggg://demo/images.html
./target/release/coggg --explain photo-b --width 600 coggg://demo/images.html
./target/release/coggg --screenshot inspect.png --size 1300x900 --inspect --select photo-b coggg://demo/images.html

# v0.9: click a field, type, press Enter (the form is sent; the screenshot shows the answer)
./target/release/coggg --screenshot sent.png --click 260,327 --type "rust browsers" --key Enter coggg://demo/forms.html

# 3.8: the tour as a PDF on Letter paper, turned, with its backgrounds
./target/release/coggg --print-to-pdf tour.pdf --paper letter-landscape --print-backgrounds
pdftotext tour.pdf - | head
```

Headless runs load a page's images before rendering, so screenshots and
`--explain` always show the loaded (or failed) state.

## Demo walkthrough

CoGgg opens `coggg://demo/index.html`, which is compiled into the binary, so
everything below works offline.

1. **Wrapping.** Resize the window. The first card's paragraph re-flows; the
   yellow box keeps `max-width: 260px`; the long word is split only because it
   can't fit on an empty line.
2. **Inspect.** Press **Inspect** (or F12) and click the green line in
   "Who wins?". The page shows the box model overlay (margin orange, border
   yellow, padding green, content blue) and the panel explains it:
   `color: #15803d` won from `#winner` in `<style> block #1, line 5` with
   specificity (1,0,0); `.rule-demo p` and `p` are listed as overridden.
   Click the last line of that card to see an overridden `style.css` rule, an
   invalid declaration reported as ignored, and the winner from the page's
   `<style>` block. Click the teal line to see a `style` attribute win.
3. **Inheritance and defaults.** In the last card, click the plain span: its
   color and font size are listed as inherited from `div.inherit-demo` with the
   declaration and line that set them; its margins are listed as defaults.
   Use "Select parent" or a highlighted "from …" line to walk up the tree.
4. **Nested boxes and lists.** Click the inner, middle and outer boxes to see
   their padding, borders and margins, and the layout notes (auto width,
   collapsed margins, centring with `margin: 0 auto`). List items show where
   their marker was placed.
5. **Navigation.** Leave Inspect mode (F12) and click "Old guide link
   (redirects)". `coggg://demo/old-guide` redirects to
   `coggg://demo/guide/about.html`; the status bar reports the redirect, and the
   page's relative links resolve against the final address. Use Back, Forward
   and Reload in the toolbar, or Alt+Left, Alt+Right and F5.
6. **Errors.** "A broken address" opens a readable error page. "Malformed HTML
   test" renders a page full of broken markup and CSS without crashing.
7. **HTTPS.** Click the address bar (or Ctrl+L), type an address such as
   `example.org`, and press Enter. A bare host name becomes `https://…`. A
   green "TLS" badge marks a page loaded over a verified connection; a site
   whose certificate fails verification gets an error page instead.

8. **Responsive cards (v0.2).** Open "Responsive cards (v0.2)" from the start
   page, or `coggg://demo/responsive.html`. With the page wider than 720px
   (the green banner says so) the three cards sit in a row; narrow the window
   until the page is below 720px and they stack (amber banner and accent
   borders). Turn on Inspect and click card B: in the row layout the panel's
   "Flex item" section shows `flex-basis: 120px`, the free space, B's share
   (twice A's, because `flex-grow: 2`) and the resulting width; "Declared"
   shows `flex-basis: 120px` from `@media (min-width: 720px)` with its line
   and the viewport width it matched at. Resize the window and the selection,
   overlay and panel follow the new layout; below the breakpoint the row rules
   are listed as "not applied". The Inspect panel itself takes width from the
   page, so opening it can move the page across the breakpoint — the panel
   shows the viewport width it used.

9. **Images (v0.3).** Open "Images (v0.3)" from the start page, or
   `coggg://demo/images.html`. The page shows the window first and fills in
   each picture as it is fetched and decoded in the background.
   - *Inline image:* the CoGgg icon sits in a sentence on the text baseline;
     inspect it to see `Width from: HTML width attribute (24px)` and the
     height derived from the PNG's 64:64 ratio.
   - *Card photos:* the 480×240 JPEG in each card has `max-width: 100%;
     height: auto`. Resize across 720px of page width: the cards switch
     between a row and a stack and the photos shrink or grow with them,
     keeping 2:1. Inspect card B's photo to see the clamp (for example
     `max-width 100% (229px), clamped from 480px` at 900px) and that the CSS
     `height: auto` overrides `height="240"`. Resizing reuses the decoded
     pixels; nothing is fetched again.
   - *Linked image:* hover the "Open the guide" badge (the status bar shows
     the link) and click it to open the guide. Its address redirects, and its
     width attribute scales the 320×96 PNG to 240×72.
   - *Transparency:* the same PNG on a light and a dark panel; its corners
     and half-transparent bar show each panel through.
   - *Broken images:* a missing file, a corrupted PNG and a PNG that claims
     30000×30000 pixels each keep a box with their alt text. Inspect them to
     read why (`not found`, `data is damaged`, `up to 8192 px on a side`).

### Controls

| Action | Mouse | Keyboard |
| --- | --- | --- |
In this table "Cmd" means Cmd on macOS and Ctrl on Windows and Linux (both
work everywhere); "Option" means Option on macOS and Ctrl elsewhere.

| Action | Mouse | Keyboard |
| --- | --- | --- |
| Back / Forward | ← / → buttons, mouse side buttons | Cmd+[ / Cmd+], Option+Left / Option+Right or Cmd+Left / Cmd+Right (when no field is focused), Backspace / Shift+Backspace |
| Reload / Stop | ↻ button (✕ while loading) | F5, Cmd+R / Esc (also stops image loads) |
| Address bar | click it (again to place the caret, drag or double-click to select) | Cmd+L, then Enter to go, Esc to cancel |
| Edit the address | | Cmd+A, Cmd+C, Cmd+X, Cmd+V; Shift+arrows; Option+arrows by word; Cmd+arrows, Home/End, Up/Down to the ends; Option+Backspace (word), Cmd+Backspace (to start) |
| Select page text | drag; double-click a word; Shift+click to extend | Cmd+A selects the page, Cmd+C copies (when no field is focused) |
| New tab / close tab / reopen closed tab | + button in the toolbar or tab strip; × on a tab, middle-click a tab | Cmd+T / Cmd+W (closes the window on the last tab) / Cmd+Shift+T |
| Switch tabs | click a tab | Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+Page Down/Up, Cmd+Shift+] / [, Cmd+1…8, Cmd+9 (last tab) |
| Open a link in a new tab | Cmd+click or middle-click the link | |
| Bookmark the page | ☆ button | Cmd+D; Cmd+Shift+B opens the bookmarks |
| History | | Cmd+Y (Ctrl+H on Windows and Linux) |
| Clear history, cookies and cache | | Cmd+Shift+Backspace |
| Quit | | Cmd+Q |
| Find in page | ▲ ▼ ✕ in the find bar | Cmd+F; Enter / Shift+Enter or Cmd+G / Shift+Cmd+G; Esc closes |
| Inspect mode | Inspect button | F12, Cmd+Shift+I or Cmd+Option+I; Esc clears the selection |
| Scroll | wheel (over the panel, scrolls the panel) | arrows, Page Up/Down, Space, Home, End |

## Architecture

```
crates/
  coggg-engine/   rendering engine, no window or network code, runs headless
  coggg-canvas/   2D drawing for scripts
  coggg-gl/       WebGL: shaders and triangles, by the processor or as orders for a card
  coggg-script/   the page as scripts see it, on that engine
  coggg-browser/  networking, bundled demo, page loading, history
  coggg-shell/    the window, custom-drawn controls and the inspector panel (binary: coggg)
demo/            the bundled demo pages (compiled into the binary)
assets/fonts/    DejaVu Sans, Sans Bold and Sans Mono (license included)
```

The JavaScript engine, `coggg-js`, is in
[a repository of its own](https://github.com/theraghavraman/coggg-js): no page,
no network, no dependencies. `Cargo.toml` says which version is used.

The engine's pipeline keeps each stage in its own module with its own output
type, and every stage keys its output by the same `NodeId`:

```
HTML text ─ html::parse ─────────────▶ dom::Document        (tokenizer + tree builder)
          ─ style::compute_styles ───▶ style::Styles        (cascade, computed values, why)
          ─ layout::layout_document ─▶ layout::LayoutTree   (block boxes, line boxes, fragments)
          ─ display::build_display_list ▶ display::DisplayList (paint commands)
```

When something changes, each stage starts from its last result (see "New in
4.0"); what comes out has to be the same as from the start.

`hit::hit_test` maps a point to a `NodeId` using the layout tree;
`inspect::explain` reads `Styles` (each property's `Source`: the winning
declaration, the ancestor it was inherited from, or the initial value, plus
every matched declaration), the layout box (with its sizing notes) and the
display list, and builds the report the panel shows. The shell only rasterizes
the display list and never looks at the DOM to paint.

Images (v0.3) enter the pipeline as data, not code: `coggg-browser`'s
`images` module resolves each `<img>`'s `src`, fetches it with the page
fetcher and decodes it into an `image::ImageSet` keyed by `NodeId`.
`StyledDocument::render_with_images` passes that set to layout, which sizes
each image (`layout::replaced`), records an `ImageLayoutInfo` for the
inspector, and places it like any other box or inline fragment; the display
list gets an `Image` paint command holding a shared reference to the decoded
pixels, so a resize re-lays out and repaints without decoding again.

## Smoke test (v0.5, about five minutes, on an Apple-silicon Mac)

Install Rust from https://rustup.rs if needed, then clone and run:

```sh
git clone https://github.com/theraghavraman/coggg.git
cd coggg
cargo build --release
./target/release/coggg coggg://demo/select.html
```

1. **Select and copy.** Drag from the middle of the first paragraph to the
   end of the second. The highlight covers bold, code and the link. Press
   Cmd+C and paste into TextEdit: one line for the first paragraph, a blank
   line, then the second.
2. **Whole page.** Press Cmd+A, Cmd+C and paste: the narrow paragraph is one
   line, the code block keeps its indentation, and the hidden section reads
   "Visible start, then visible end." with nothing in between.
3. **Links and Inspect.** Click "a link to the guide": the guide opens. Press
   Cmd+[: back on the demo with no selection. Drag starting on the link: it
   gets selected and nothing opens. Press F12 and click a card: the
   inspector selects it. F12 again to leave Inspect.
4. **Highlights.** Select a few lines, then resize the window narrow and
   wide and scroll: the highlight stays on the same words.
5. **Fields keep their clipboard.** Select page text, press Cmd+L, Cmd+C:
   the clipboard has the address, not the page text. Press Cmd+F, type a
   word, Cmd+A, Cmd+C: the clipboard has that word.
6. **0.4 checks on macOS.** Cmd+L then Cmd+V a pasted address with spaces
   around it; Cmd+F and Cmd+G on `coggg://demo/find.html`; scroll the start
   page, open a link, Cmd+[ returns to the same scroll position; in Inspect,
   resize the window and check the outline follows the element.

## Verifying v0.5

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release

# Drag-select headless and print what Cmd+C would copy
./target/release/coggg --screenshot select.png --size 1280x900 --drag 380,329,600,400 coggg://demo/select.html
# Select the whole page and print it
./target/release/coggg --screenshot select-all.png --size 1280x900 --select-all coggg://demo/select.html
```

The new tests: `crates/coggg-engine/tests/textmap.rs` (formatted text,
wrapped lines and resize, words split across lines, paragraph and list
separators, `<br>` and `<pre>` indentation, hidden text, word and position
lookup, image reflow, the bundled demo) and
`crates/coggg-shell/tests/selection.rs` (drag and Cmd+C, select all,
clipboard focus for the address and find fields, link click on release,
drag from a link, Inspect clicks, double-click and Shift+click, highlight
pixels after image reflow, resize and scroll, navigation clearing the
selection, Cmd+W).

## Smoke test (v0.4, about five minutes)

Build and open the start page:

```sh
cargo build --release
./target/release/coggg
```

1. **Address bar.** Press Cmd+L (Ctrl+L): the address is selected. Press
   Cmd+C, then Cmd+V somewhere else (a text editor) to see the address.
   Copy `   coggg://demo/find.html   ` with spaces or a line break from your
   editor, press Cmd+L, Cmd+V, Enter: the find demo opens. Press Cmd+L,
   Option+Left twice, Shift+Option+Right: a word is selected. Esc restores
   the address.
2. **Find.** On the find demo press Cmd+F and type `lantern`: "1 of 8", with
   all matches highlighted. Press Enter until "8 of 8" (the page scrolls to the
   last one), Shift+Enter to go back. Make the window narrow: highlights stay
   on the words. Esc closes the bar and the arrow keys scroll the page again.
3. **Navigation.** Go back to the start page (Cmd+[). Click "Jump to lists":
   the page scrolls without reloading; Cmd+[ returns to the top. Scroll down,
   open "Images (v0.3)", press Cmd+[: you're back where you were. Open "A
   broken address": a readable error page. Open "Old guide link
   (redirects)": the status bar reports the redirect. Press Cmd+R to reload.
4. **Images and Stop.** Open "Images (v0.3)" and press Esc while pictures are
   still arriving (on a slow connection): remaining images show their alt text
   and the status bar says loading was stopped.
5. **Reading.** Open "Reading fixes (v0.4)": the code is monospace, there is
   no "Skip to main content" or "Search the docs" text, and the badges sit
   under the heading. Turn on Inspect and click the button to see the hidden
   label reported as "visually hidden".

## Verifying v0.4

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release

# Find, headless: open the find bar, type a query, step to the next match
./target/release/coggg --screenshot find.png --size 1100x800 --find lantern --find-next coggg://demo/find.html
# prints: find: "lantern" 2 of 8

# The reading fixes, and the inspector on a visually hidden label
./target/release/coggg --screenshot reading.png --size 1100x1250 coggg://demo/reading.html
./target/release/coggg --explain search-label coggg://demo/reading.html
```

The new tests: `crates/coggg-shell/src/textfield.rs` (selection, words,
paste trimming, cut), `crates/coggg-shell/tests/usability.rs` (Cmd and Ctrl
shortcuts, clipboard only on explicit actions, keys scoped to the focused
field, mouse selection, find counts, wrap-around, scroll into view, Esc,
highlight pixels, results after resize, image reflow and a new document,
find-bar buttons, same-page fragment links, scroll restore, superseded loads
and late image results, Stop, a bad address replacing a load),
`crates/coggg-engine/tests/find.rs` (matching across formatting and line
wraps, hidden text, new layouts) and `crates/coggg-engine/tests/reading.rs`
(the three reading fixes, each from a few lines of HTML).

## Verifying v0.3

Run from the repository root:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release

# Image reports for card B's photo and the oversized image at 600px and 900px
./target/release/coggg --explain photo-b --width 600 coggg://demo/images.html
./target/release/coggg --explain photo-b --width 900 coggg://demo/images.html
./target/release/coggg --explain huge --width 600 coggg://demo/images.html

# Screenshots of both layouts
./target/release/coggg --screenshot images-600.png --size 600x1900 coggg://demo/images.html
./target/release/coggg --screenshot images-900.png --size 900x1750 coggg://demo/images.html

# The window
./target/release/coggg coggg://demo/images.html
```

At 600px card B's photo reports `Rendered content size: 474px × 237px` and
`Width from: max-width 100% (474px), clamped from 480px`; at 900px the cards
are in a row and it reports `229px × 114.5px`. `huge` reports `failed: the
image is 30000×30000 px; CoGgg decodes images up to 8192 px on a side` and a
fallback box sized to its alt text. The 25 image tests cover `src`
resolution (relative paths, `../`, root paths, scheme-relative, `<base
href>`, `data:` refused), images over HTTP from a local test server
(redirects, 404, wrong content, shared URLs fetched once), one-dimension
sizing from either side, CSS beating the attributes, `max-width` clamping
(px and %), malformed, truncated and oversized PNG/JPEG data, byte, count and
pixel budgets, alt-text fallbacks, inline and block image hit testing,
linked images, the demo photos below, at and above 720px with the same
decoded pixels, asynchronous loading with stale results dropped, and pixel
checks of the screenshot (JPEG colours and PNG transparency).

## Verifying v0.2

Run from the repository root:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release

# The inspector report for card B below and above the 720px breakpoint
./target/release/coggg --explain card-b --width 600 coggg://demo/responsive.html
./target/release/coggg --explain card-b --width 900 coggg://demo/responsive.html
```

At 600px the report says `flex: Flex item 2 of 3 in a column container` and
lists `#card-b { flex-basis: 120px }` as `media not matching`; at 900px it
says `Flex base size 120px`, `Free space 178px`, `Share 89px … (50%)`,
`Resulting width 209px`, and `flex-basis: 120px ← … @media (min-width: 720px)
(line 23): matches at viewport width 900px`. The tests cover widths below, at
and above the breakpoint (719, 720, 721px), cascade order with media rules,
flex sizing, a window resize across the breakpoint (selection, overlays and
hit testing), and that resizing does not refetch style sheets. To check the
window itself, run `./target/release/coggg coggg://demo/responsive.html` and
resize it across about 730px wide (Inspect closed) or 1150px (Inspect open).

## Supported HTML and CSS (v0.6)

**HTML.** The tokenizer and the tree builder follow the HTML standard: all
named characters, all insertion modes, misplaced end tags (`<b><i></b></i>`),
content that doesn't fit in a table, `<template>`, framesets, SVG and MathML
inside a page, and reading HTML as the content of a given element
(`innerHTML`). `crates/coggg-engine/tests/html5lib.rs` runs the public
html5lib tests and lists the few where the standard has changed since they
were written. Nesting is capped at 200 levels: deeper elements become
siblings. Any input produces a tree. Rendered elements: headings, paragraphs, `div` and the sectioning
elements, links, `ul`/`ol`/`li` (with `ol start`), `dl`/`dt`/`dd`, `pre`,
`blockquote`, `br`, `hr`, inline formatting (`strong`, `b`, `em`, `code`,
`span`, `small`, `mark`, `u`, `s`, …). `<img>` is rendered as an image (see
below); `<input>` shows a text placeholder. `<base href>` is honored for links. Tables follow the
HTML table insertion modes and are laid out as tables (see below).

**Selectors.** Type, class, ID and universal selectors, compounds
(`p.note#x`), attribute selectors, the descendant (`a b`), child
(`a > b`), next-sibling (`a + b`) and subsequent-sibling (`a ~ b`)
combinators, structural, logical (`:not`, `:is`, `:where`) and form
pseudo-classes (see 0.9 above), selector lists. Specificity, source order
across sheets, origin and `!important` follow CSS rules; `style`
attributes rank above all selectors. A rule with a selector CoGgg can't
parse is dropped, as CSS requires.

**Media queries.** `@media` blocks with comma-separated queries made of an
optional `not` or `only`, an optional media type (`all`, `screen` match;
`print` and other types don't) and features joined by `and`:
`(min-width: N)` / `(max-width: N)` / `(width: N)` and the range forms
`(width >= N)`, `(width < N)`, `(400px <= width <= 700px)`, with `px`, `em`
or `rem` lengths (`em` and `rem` are 16px in media queries). Features that
don't depend on the width are answered for a desktop window: light colour
scheme, no reduced motion, a mouse that can hover (`(hover: hover)`,
`(pointer: fine)`). Nested `@media` blocks combine their conditions. The
viewport is the page area's width in CSS px (window width minus the
scrollbar and, when open, the Inspect panel). A query using anything else
(`orientation`, `height`, `resolution`, …) is unsupported: its block is
parsed but never applies, and the rules around it are unaffected. Rules
inside `@media` keep their source order, sheet and line. The `media`
attribute of `<link>` and `<style>` works the same way, so a
`media="print"` sheet doesn't change the screen.

**`@supports` and `@layer` (2.0.1).** `@supports` blocks apply when their
condition holds: `(property: value)` for properties CoGgg knows (and, for
`display`, values it lays out), `selector(...)`, `not`, `and`, `or`.
`@layer` blocks and `@layer a, b;` statements follow CSS cascade layers:
unlayered rules beat layered ones, later layers beat earlier ones,
`!important` reverses that, and the inspector names a winning rule's layer.
Other at-rules (`@font-face`, `@import`, `@keyframes`, `@container`, …) are
skipped with their blocks. Elements with the `hidden` attribute are not
drawn unless the page gives them a `display` of its own.

**Sources.** The user-agent sheet, `<style>` elements, `<link
rel="stylesheet">` (fetched, 8 MB limit), and `style` attributes. The
inspector names the source and line of every declaration.

**Properties.**

| Property | Values | Inherited |
| --- | --- | --- |
| `display` | `block`, `inline`, `list-item`, `flex`, `table`, `table-row-group`, `table-header-group`, `table-footer-group`, `table-row`, `table-cell`, `table-caption`, `table-column`, `table-column-group`, `none` `grid`, `contents`, `inline-block`, `inline-flex`, `inline-grid`, `inline-table` | no |
| `font-style` | `normal`, `italic`, `oblique` (drawn as synthesized oblique) | yes |
| `border-collapse` | `separate`, `collapse` | yes |
| `border-spacing` | one or two lengths | yes |
| `caption-side` | `top`, `bottom` | yes |
| `vertical-align` | `baseline`, `top`, `middle`, `bottom`, `sub`, `super`, `text-top`, `text-bottom`, length, %; in table cells `baseline`, `top`, `middle`, `bottom` | no |
| `table-layout` | `auto`, `fixed` | no |
| `flex-direction` | `row`, `column`, `row-reverse`, `column-reverse` | no |
| `flex-wrap` | `nowrap`, `wrap`, `wrap-reverse` | no |
| `flex-flow` | shorthand: direction and wrap | no |
| `flex-grow`, `flex-shrink` | non-negative number | no |
| `flex-basis` | `auto`, `content` (as auto), length, % of the container's main size | no |
| `flex` | shorthand: `none`, `auto`, `initial`, `<grow>`, `<grow> <shrink>`, `<grow> <basis>`, `<grow> <shrink> <basis>` | no |
| `order` | integer | no |
| `justify-content` | `flex-start`/`start`/`left`, `flex-end`/`end`/`right`, `center`, `space-between`, `space-around`, `space-evenly`, `normal` | no |
| `align-items`, `align-self` | `stretch`/`normal`, `flex-start`/`start`, `flex-end`/`end`, `center`, `baseline`; `align-self` also `auto` | no |
| `align-content` | as `justify-content`, plus `stretch` (the default) | no |
| `place-content`, `place-items`, `place-self` | shorthands (the `justify-*` half of `place-items`/`place-self` applies in grids) | no |
| `gap`, `row-gap`, `column-gap` | length, % of the container's content box (of a height that isn't known: 0), `normal` | no |
| `color` | named colors, `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `hsl()`, `hwb()`, `lab()`, `lch()`, `oklab()`, `oklch()`, `color()`, `color-mix()`, `light-dark()`, `transparent`, `currentcolor` | yes |
| `background-color`, `background` (color, first image, repeat, position, size) | colors | no |
| `font-size` | px, em, rem, %, pt, keywords, `smaller`, `larger` | yes |
| `font-weight` | `normal`, `bold`, `bolder`, `lighter`, 1–1000 (≥ 600 renders bold) | yes |
| `font-family` | the first family CoGgg can classify wins: generic families (`monospace`, `serif`, `sans-serif`, `system-ui`), and names that say what they are (`… Mono`, `… Code`, Courier, Consolas, Menlo → mono; Times, Georgia → serif; Helvetica, Arial, `… Sans` → sans). Other named fonts are skipped, so `"Source Code Pro", monospace` is mono; a list of only unknown names renders in sans | yes |
| `font` | shorthand: weight, size/line-height, family | yes |
| `line-height` | `normal`, number, length, % | yes |
| `text-align` | `left`, `right`, `center` (`justify` renders as left) | yes |
| `text-decoration` | `none`, `underline`, `line-through`, `overline` (drawn on descendants' text) | no |
| `white-space` | `normal`, `nowrap`, `pre`, `pre-wrap`, `pre-line` | yes |
| `list-style-type`, `list-style` | disc, circle, square, decimal, alpha, roman, none | yes |
| `width`, `height` | length, %, `auto`; `width` also `min-content`, `max-content`, `fit-content` | no |
| `min-width`, `max-width`, `min-height`, `max-height` | length, %, `auto` / `none` (percentage heights need a container whose height is known) | no |
| `position`, `left`, `top`, `right`, `bottom` | `static`, `relative`, `absolute`, `fixed` (placed like absolute, scrolls with the page), `sticky` (stays in view while the page or its box scrolls); lengths, %, `auto`. An `absolute`/`fixed` element with a box of 1px or less, or with `left`/`top` at −999px or less, is treated as visually hidden (screen-reader text) and not drawn; the inspector says so | no |
| `z-index` | integer, `auto` | no |
| `float` | `none`, `left`, `right` | no |
| `clear` | `none`, `left`, `right`, `both` | no |
| `overflow`, `overflow-x`, `overflow-y` | `visible`, `hidden`, `clip`, `scroll`, `auto`; each axis by itself (3.9) | no |
| `border-radius` and its longhands | lengths, % (the first value of an elliptical radius) | no |
| `background-image` | `none`, `url(...)` (PNG, JPEG) | no |
| `background-repeat` | `repeat`, `repeat-x`, `repeat-y`, `no-repeat` | no |
| `background-position` | keywords, lengths, % | no |
| `background-size` | `auto`, `cover`, `contain`, lengths, % | no |
| `margin` and longhands | length, %, `auto` (horizontal centring) | no |
| `padding` and longhands | length, % | no |
| `border`, `border-{side}`, `border-{width,style,color}` and longhands | widths, all styles, colors | no |

Every property accepts `inherit`, `initial` and `unset`. Lengths: px, em, rem,
%, pt, pc, in, cm, mm, vw, vh, vmin, vmax. Invalid declarations are ignored and the next valid
one wins (the inspector lists them as "invalid value, ignored").

**Layout.** Block formatting with auto widths, explicit and percentage widths,
`max-width`, auto-margin centring, collapsing margins (between siblings, and
with the first and last child),
anonymous blocks for mixed inline and block content, list markers outside the
content box. Inline formatting with whitespace collapsing, greedy line
breaking at spaces, emergency breaking of words wider than the line,
baseline alignment, `text-align`, `<br>`, inline backgrounds. The root's or
body's background fills the canvas.

**Flex layout.** A `display: flex` container lays out its in-flow children
as flex items, following CSS Flexbox's algorithm. Inline-level child
elements are blockified; runs of text become anonymous items; absolutely
positioned children are placed against their containing block instead.
Items are sorted by `order`. Each item's flex base size comes from
`flex-basis` (a length, or a percentage of the container's inner main
size), or for `auto` from `width`/`height`, or from the content
(max-content width in a row, content height in a column); clamping it by
the min and max sizes gives the hypothetical size. With `flex-wrap` the
items are broken into lines that fit the main size. On each line, positive
free space is shared by `flex-grow` (with a total below 1 only that
fraction is shared) and negative free space is taken back by `flex-shrink`
× base size, freezing items at their min/max sizes and repeating. An item's
automatic minimum (`min-width: auto` with `overflow: visible`) is its
content's min-content width in a row and its content height in a column.
Auto margins then take the line's remaining space, or `justify-content`
places the items. Lines are as tall as their tallest item (or as the
container, for one line in a fixed-size container) and are spread by
`align-content`; items are placed in their line by `align-self` /
`align-items`, with `stretch` growing items whose cross size is `auto`.
The inside of each item is laid out by the normal block and inline code.

Not supported in flex layout: `last baseline` and `safe`/`unsafe` overflow
alignment (both are accepted and treated as the plain keyword).

## Tables (v0.6)

**Structure.** A `display: table` element (or an anonymous table around
stray rows and cells) is turned into a grid. Captions sit above the table,
or below with `caption-side: bottom`, inside a wrapper box that carries the
table's margins. `<col>` and `<colgroup>` (with `span`) give columns a
width. Header groups are placed first and footer groups last, whatever
their order in the source. Rows and cells that sit directly in a table, and
text or blocks directly in a row, get anonymous row groups, rows and cells.
`colspan` (up to 1000) and `rowspan` (up to the end of the row group;
`rowspan="0"` means all the way) place cells on the grid, skipping slots
taken by cells from rows above.

**Widths.** Each cell's min-content width (its longest word, widest image,
or a whole line where `white-space` doesn't wrap) and max-content width
(nothing wrapped) plus its padding and borders give each column a minimum
and a maximum; a cell `width` in px fixes its column, a percentage reserves
that share of the table. Cells spanning several columns widen them in
proportion to their max widths. With `width: auto` the table is as wide as
its columns' maximums but no wider than its containing block and no
narrower than their minimums; a `width` (border box, as in HTML) is
honoured unless the columns can't fit. Spare width goes to columns without
a fixed width in proportion to their maximums; when there isn't room for
every maximum, each column gets its minimum plus the same fraction of the
difference. With `table-layout: fixed` and a table width, column widths come
from `<col>` elements and the first row only, and the rest is shared evenly.
`margin: auto` (and `align="center"`) centres the table.

**Heights.** A row is as tall as its tallest single-row cell (taking
baseline alignment into account) and at least its `height`; a cell spanning
rows grows the last row it spans if it doesn't fit. A table `height` larger
than its rows is shared out over the rows. Each cell box is stretched to the
rows it spans and its content is moved by `vertical-align`: `top`,
`middle`, `bottom`, or `baseline` (the first lines of baseline-aligned cells
in a row share a baseline). A cell `height` is a minimum.

**Borders.** In the separated model, `border-spacing` (and `cellspacing`)
puts gaps between cells and around the edge. In the collapsed model each
edge's border is chosen by the CSS 2.1 rules among the cells on both sides,
the rows, the row groups and the table: `hidden` wins, `none` loses, then
the wider border, then the style order double, solid, dashed, dotted, the
3D styles, then the cell's border over the row's, group's and table's. Each
cell draws its half of the winning border in the winner's colour, and the
table draws the outer halves. `border-spacing` and the table's padding are
ignored in this model.

**Attribute hints.** Old table markup is styled from its attributes as the
HTML standard describes: `border` (table outset border, and a 1px inset
border on the cells), `cellpadding`, `cellspacing`, `bgcolor`,
`bordercolor`, `width`, `height`, `align` (`center` centres a table; on rows
and cells it sets `text-align`), `valign`, `nowrap` and `<caption
align="bottom">`.

## Images (v0.3)

**Formats.** PNG (all colour types and bit depths, palette and
transparency, interlaced; the first frame of an animated PNG) and baseline
and progressive JPEG (grayscale, RGB, CMYK). Files are recognised by their
first bytes, not by their name or content type. GIF, WebP and SVG came with
0.8, AVIF with 3.9. Anything else (BMP, ICO, TIFF) fails, with a reason.

**Loading.** `src` is resolved against the page's base URL (`<base href>`
when present), exactly like links. `http:`, `https:`, `file:` and the bundled
`coggg:` scheme are fetched with the page fetcher: the same redirect policy
(up to 10), the same TLS verification, the same proxy settings. `data:` URLs
and other schemes are refused with a reason. An `<img>` with no `src` fails.
`<img>` elements that use the same URL share one fetch and one decoded
image. In the window, page loads never wait for images: one background
thread per page fetches and decodes them in document order and hands each
result to the window, which re-lays out the page (styles are kept). Results
for a page you've left are dropped. Headless runs load images before
rendering.

**Limits.** Per image: 10 MB of encoded data, 8192 px on a side and 16.7
million pixels (checked from the file header before any pixel memory is
allocated). Per page: 100 images, 40 MB of encoded data and 50 million
decoded pixels. An image over a limit fails with a message naming it.

**Sizing.** For each dimension, in order: a width imposed by a flex
container; the CSS `width`/`height` (px, or % of the containing block for
width, and of its height when that is known); the HTML `width`/`height` attributes (`120`, `120px`,
`50%`), which are presentational hints, so any author CSS value, including
`auto`, overrides them. If one dimension is still missing, it follows the
image's aspect ratio; before an image has loaded, the ratio of the two
attributes reserves space. With neither, the intrinsic size is used. Then
`max-width`, `max-height`, `min-width` and `min-height` clamp the size, and a
side that isn't set follows the ratio; one that is set stays. When both dimensions are set the image is
stretched to them. Images default to `display: inline`: they sit in the line
with their bottom margin edge on the baseline, can wrap like a word, and can
carry margins, borders and padding. With `display: block` they are block
boxes (and `margin: 0 auto` centres them). In a flex container an image is a
flex item whose content size is its sized width.

**Painting.** Each image is one `Image` command in the display list,
scaled into its content box with bilinear filtering and blended over what is
already drawn, so transparent pixels show the page behind. The window and
headless screenshots draw from the same display list. Images are clipped to
the page area and scroll with it. A failed image draws a thin gray border
and its alt text clipped to its box; `alt=""` marks it decorative and it
takes no space. Without an `alt` attribute the box says "image".

**Inspector.** The panel's Image section and `--explain` (lines starting
`image:`) both read the engine's `ImageLayoutInfo`: the `src` as written, the
resolved address, the load status (format, pixel size, file size,
transparency; or the failure reason), intrinsic size, the HTML attributes,
the rendered content size, where the width and height came from, each
sizing step (overrides, ratio, clamps) and the alt-text fallback.

**Not supported:** `loading`, `decoding`, `crossorigin`, `usemap`, image maps,
EXIF orientation, colour profiles and gamma, and progressive display while
downloading.

## Not in this release

WebGPU, `beforeinput` in form fields, dragging text about, spell checking,
moving through text of mixed directions in the order it is seen in, CSS nesting inside unusual rules, sync between devices,
image formats beyond PNG, JPEG, GIF, WebP, AVIF and SVG (and the image features listed above),
the few flexbox details listed above as unsupported, table column
backgrounds, `empty-cells`, `counter()` in generated content,
media features other than min-/max-width, complex text shaping
and right-to-left text (characters outside the bundled fonts need a system
font that has them), selecting image alt text or list markers, find across separate blocks or
in image alt text, text shadows, transforms other than `translate()`, animations, and broad website
compatibility. CoGgg stores only its own profile folder (see 0.7 above)
(another
browser's bookmarks are read when you ask to import them), and never moves or changes
any other browser's data.

## License

CoGgg is MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`). The bundled DejaVu fonts are under their own
permissive license, included in `assets/fonts/DEJAVU-LICENSE.txt`.
