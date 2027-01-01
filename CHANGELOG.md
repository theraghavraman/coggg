# Changelog

## 5.5.0

Faster on pages built from many components, closer to the standards, and JetStream 3 runs to the end.

- **JetStream 3 finishes all 77 tests.** Machine code left a stale copy of a number stored into a growing array, so stanford-crypto-aes never ended. On GitHub's Mac, TodoMVC-Lit-Complex-DOM in Speedometer 3.1 went from 1,287 to 900 ms, and Kraken from 3,438 to 3,071 ms.
- **Faster page changes.** Restyling compares CSS variables and matched rules quickly, an event no longer searches the page for named elements on its way, and how faint each painted part is gets worked out once per frame.
- **Faster JavaScript** (CoGgg JS bbff959): private class fields are read like any property in machine code, and `then()` no longer calls the engine's own species getter.
- **A missing style never ends a page** (a `<body>` inside a shadow tree could crash layout).
- **CSS:** `outline` is drawn; `cursor` shows the pointer the page asks for; lists number in 40 ready-made counter styles (Arabic-Indic, Devanagari, CJK, Greek, Hebrew, Armenian, Georgian and more); text decoration lines take their own style (double, dotted, dashed, wavy), color, thickness and offset; `clip-path` with a box keeps its round corners; selector escapes stand for the characters they name; `color`, `monochrome` and `color-index` media queries take numbers.
- **`@supports` and `CSS.supports()`** only say yes to values CoGgg understands.
- **Forms:** a script's click on a submit button submits at once, and `hasAttribute('value')` answers like `getAttribute`.
- **Measured on GitHub's Mac** (M1, virtual, 3 cores) against 5.4.0: Acid3 58 to 62, CSS features 1,276 to 1,407, public web tests 92,817 to 93,024 of 111,098, a long Wikipedia page left open 43.6% to 37.9% of a core. SunSpider was slower there (335 to 385 ms).

## 5.4.0

CoGgg for AI agents, and a browser that doesn't let trackers follow you.

- **`coggg mcp`** runs CoGgg as a Model Context Protocol server, with no window, so AI agents
  such as Claude can browse with it. Its 19 tools open pages, go back and forward, read the
  page, click, hover, type, press keys, scroll, wait, resize, take screenshots, save PDFs, run
  JavaScript, read the console and read many pages at once. docs/MCP.md says how to add it to
  an agent.
- **A page as an agent reads it.** The snapshot tool gives the page's parts as an outline from
  its accessibility tree, each with a reference (`e12`) that click, type and hover take.
  What is hidden is left out and passwords read as dots. The markdown tool gives the page's
  text as Markdown (headings, paragraphs, links, lists, tables, quotes and code), and the links
  tool its links as full addresses.
- **`coggg scrape`** reads many pages at once, each in a browser of its own (4 at a time unless
  `--at-once` says otherwise, at most 8), and prints each as a line of JSON with its Markdown,
  links or snapshot, or why it could not be read.
- **`coggg cdp`** speaks the Chrome DevTools Protocol, so Puppeteer and Playwright can drive
  CoGgg: `puppeteer.connect`, `puppeteer.launch` with CoGgg as the program, and Playwright's
  `connectOverCDP`. Pages, navigation and its events, script with objects and promises, clicks,
  typing, keys, the view's size, screenshots (also of the whole page) and PDFs work; network
  events and interception, cookies through the protocol and isolated worlds don't yet.
  docs/CDP.md says what works. It listens only on this computer and turns away web pages.
- **Trackers are blocked.** Requests that a page makes to other sites that follow people from
  site to site, measure them or serve ads (Google Analytics, Tag Manager, DoubleClick, the
  Facebook pixel, Hotjar and about 80 more) are not sent. The list is CoGgg's own and is
  judged with the code of extensions' rules. The site you open is never blocked. Settings can
  turn it off ("Block trackers").
- **Screen readers** no longer read "on" in the name of a box to tick that is in its label.

## 5.3.0

A new design, light and bright, and a browser that is quicker to read at a glance.

- **The frame** is a soft lilac-to-blush gradient (mint in a private window), and what you use
  floats on it as white cards: back, forward and reload in one pill, the address bar in
  another, new tab, bookmark, Inspect and the menu in a third.
- **Every site has a badge**, a round letter in its own colour, in the address bar, on its tab
  and on the new tab page, so tabs can be told apart without reading.
- **Buttons have drawn icons** with even lines, not letters: back, forward, reload (a cross
  while loading), new tab, the bookmark star (filled when kept), the menu, and Inspect, now an
  icon of a box with a pointer. Under the pointer a button gets a soft disc, and a label says
  what it does and its keys. New tab glows; Inspect glows while it is on.
- **The address bar** shows the site's name in bold and the rest quieter, a lime "Secure" or
  amber "Not secure" chip, and, when empty, the keys that bring you to it.
- **Tabs** are pills; the one you are on is a white card. The close button shows on that tab
  and the one under the pointer, which leaves the others room for their titles. A tab that
  loads has a pink ring.
- **No status line.** Where a link goes, what loads and what downloads is said in a pill that
  floats over the bottom left of the page, and only when there is something to say; the page
  gets the room. A load also shows as a glowing line under the toolbar.
- **Menus, suggestions, the find bar and questions** are white cards with soft shadows and
  round rows; suggestions have their kind in a little disc. A violet ring shows where the
  keyboard is.
- **The new tab page** says hello for the time of day, has a big search box and the keys
  worth knowing, and shows bookmarks and recent pages as tiles with their badges.
  CoGgg's own pages (Settings, History, Bookmarks, Downloads, Extensions) match.
- **Seven themes**, chosen in Settings: Lilac (the first), Peach, Mint, Ocean, Bubblegum,
  Mono and Midnight, a dark one. A theme colours the toolbar, tabs, menus, labels and
  CoGgg's own pages, and is kept with the other settings.
- Pages keep their own colours.

Eleven of the 19 web test files that did worse since 5.1 pass again:

- A box that does not scroll tells scripts its whole size (`scrollWidth`, `scrollHeight`),
  as one that scrolls does, also with `contain: layout`.
- `scrollIntoViewIfNeeded()` scrolls only when some of the element is out of view.
  `scrollIntoView()` keeps no room at the edge for what is stuck there (`position: sticky`).
  Asking for a smooth scroll to where one is already going lets it go on.
- What a `<select>` holds has no place on the page while it is closed; an `<input>` in a
  `<select>` stays in it, as in Chrome.
- A `<script>` that an HTML fragment cuts off never runs, also once it is put in the page.
- `getComputedStyle()` reads `white-space` back as it was written (`pre`).
- Grid rows that repeat to fill a box keep its `min-height` when that is above its
  `max-height`.
- A line may break between a picture and a no-break space beside it.
- Columns inside columns stop at the longest length browsers keep.
- A page in a frame hears that it was resized, and its media queries change, before the page
  around it draws its next frame, not only between timers.

The other five
passed in 3.5 by chance and need what CoGgg lacks: vertical text, grid lanes,
moving a size container to the next column, and the sizing rule for range sliders.

## 5.2.0

The speed tests that other browsers are measured with run to the end, pages take much
less memory, and a page at rest uses no processor.

- **Speedometer 3.1, JetStream 3, MotionMark 1.3.3 and Octane 2 give a score.** 5.1.0
  finished none of them. Nothing in CoGgg knows of these tests: what they needed was missing for
  every page.
- **A long script is no longer stopped after 4 seconds** in the page you look at. If the page
  doesn't come to what you do for 8 seconds, CoGgg asks whether to wait or stop it. Pages that
  nobody sees are stopped after 30 seconds more, and closing, reloading or leaving a
  busy page always works. Scripts may use up to 3 GB where the computer has 8 GB or more;
  it was 1.5 GB.
- **Pages take far less memory.** A long article with 135 pictures took a quarter of
  what it did. Fonts are read letter by letter, elements that look the same share one style,
  and what was used only for loading goes back to the system (macOS and Linux).
- **A page at rest doesn't use the processor**: its process sleeps until something
  happens. Animations that nobody can see cost nothing, tabs behind another site's aren't drawn,
  and `document.hidden` and `visibilitychange` say so. On macOS a covered
  window is no longer drawn over and over.
- **Frames of one site** can send events to each other's elements and listen to each
  other's windows. Frames that are closed give their memory back.
- **Real `blob:` addresses** from `URL.createObjectURL`, for scripts, workers, modules,
  pictures and requests; before, scripts from them were left out. `CompressionStream` and `DecompressionStream`.
- **Scripts can change drawings by their numbers**: `SVGTransform`, `SVGLength`, points and their
  lists, as in SVG 2.
- **Larger things are read**: pages up to 32 MB, style sheets up to 8 MB and answers to scripts up
  to 256 MB.
- **Faster:** pages with `@media` rules or many custom properties, styles that scripts
  change, large drawings, and shadows.
- Scripts written with `document.write` run in their order; `load` always comes, also
  when modules arrive after the pictures; workers that close themselves make room for others.
- Fixed: a frame with `scrolling=no` had a scroll bar beside it; backgrounds for wide windows were
  looked for as in a narrow one; a damaged font could fill the memory.
- Fixed: sound that scripts make, and the voices of calls, could stop for good after a moment,
  most of all on macOS.
- Fixed: on Windows, films in H.264 (most MP4 files) never showed a picture.
- Built with CoGgg JS 0.6.0, which mends a crash that a page could cause in 5.1.0. Do update.
- Two of the public web tests for drawings (`svg-matrix-060` and `-065`) differ from their pictures
  by a line of pixels since drawings are made in their own size.
- The figures above were measured on Linux only, with a stand-in for a Wikipedia article.
- **Not yet:** a page made from a `blob:` address in a frame doesn't follow the security
  policy (CSP) of the page that made it, and pages without an origin of their own could use each
  other's `blob:` addresses if they knew them.

## 5.1.0

Voice calls. A page can hear you, if you say so, and talk to somebody else's browser.
There is no camera and no video yet.

- **The microphone** (`navigator.mediaDevices.getUserMedia`). The window asks, not the page:
  "Let example.com use the microphone?". While somebody hears it, the toolbar says
  **Mic is on**, and a click there stops it for everybody. A site that was allowed isn't asked about
  again until CoGgg is closed; one that was refused can only ask again after a click.
  Frames can't ask. It is opened by a process of its own, `coggg --microphone`, which runs only
  while it is needed and has no files and no network.
- **Calls** (`RTCPeerConnection`): voices with Opus or the telephone's G.711, in both
  directions, directly or through STUN and TURN servers; changes in the middle of a call,
  new ways after a change of network, and what `getStats` says. The connection is made by the
  process that has the network, encrypted from end to end (DTLS, SRTP).
- **Your address stays yours**: a page that can't hear you gets a made-up name in place of
  your computer's address in the local network. With a proxy, calls go only through a
  TURN server over the proxy.
- **What you hear isn't sent back.** CoGgg takes the loudspeaker's sound and steady noise
  out of the microphone's, evens out how loud you are, and fills in what gets lost on
  the way. Pages can turn these off.
- **Messages between browsers** (`RTCDataChannel`), up to 64 KB each.
- **Try it**: `coggg://demo/call.html` calls itself and plays back what arrived.
- **`MediaStream`** in `<audio>` and `<video>`, and in audio graphs
  (`createMediaStreamSource`, `createMediaStreamDestination`).
- **Fixed: sound made by scripts had gaps.** In 5.0.0 about half of what Web Audio should
  play through a real loudspeaker was silence, because CoGgg made it later than the system
  took it. Tests with a pretend loudspeaker didn't show it.
- Fixed: on Linux the first sound came up to two seconds late.
- **Not yet:** the camera, video and sharing the screen; telephone keys (DTMF);
  `AudioWorklet`; choosing between microphones (the system's own setting counts); names for
  the local network that other browsers can look up, so that two computers in one
  network without the internet may not find each other unless a microphone is allowed.
- **How it was checked.** All 1,064 tests pass, with the network in its own process and
  without. Tones and messages went through calls between two pages, and between CoGgg and
  aiortc, another WebRTC program, whichever of them called; and through coturn, a TURN server.
  With PulseAudio and its pretend sound card, the echo of recorded speech was 25 to 48 dB
  quieter after the first second or two.
- **Not checked for this release:** Windows and macOS (compiled only), a real microphone in a
  real room, other browsers, and the sites that offer calls.

## 5.0.0

Towards daily use: the network behind walls of its own, sign-ins that are kept
encrypted, passkeys, warnings, sound made by scripts, and updates that install
themselves. Calls are not in it.

- **The network has a process of its own**, `coggg --network`. It makes every
  connection and reads what servers answer, and has no files, no profile and no other
  program: on Linux by Landlock and seccomp, on macOS by a profile, on Windows by a job
  and a low level of trust. The window no longer talks to servers.
  `coggg://processes` shows it.
- **Cookies are encrypted** on disk. The system keeps the key: the keychain on macOS,
  data protection on Windows, the secret service on Linux. Where there is none, and in
  a folder named with `--profile`, the key is in a file that only you may read; the
  settings say which. Cookies from earlier versions are taken over, and the old file is
  emptied and removed.
- **Passkeys** (`navigator.credentials`). CoGgg makes them, keeps them encrypted
  behind a PIN, and asks in the window, not in the page. `coggg://passkeys` lists them.
  Keys on USB sticks, in phones and in the system's own store aren't used.
- **Bookmarks from other browsers**: Chrome and its relatives and Firefox directly, any
  browser by the HTML file it exports, with folders.
- **Warnings about dangerous sites.** A name that only looks like a known site's or one of
  yours (`paypa1.com`) shows a page of warning first. A list of dangerous sites can be
  added in the settings; it is off until you choose one. Both are
  looked up on your computer, and nobody is told what you open.
- **Web Audio**: oscillators, samples, filters, reverb, panning, compressors,
  analysers, `OfflineAudioContext`, `decodeAudioData` and `ScriptProcessorNode`.
- **Updates that install themselves**, in builds made with an update key: once a day
  CoGgg looks for a new version, takes only what that key has signed, tries that it
  runs, and uses it at the next start. The settings turn it off. A build without a key
  looks only when you ask, as before. `docs/RELEASING.md` has how to make the key.
- **Fixed:** a click in the top 48 points of a page could press the toolbar's
  invisible twin in the page's process, such as Back or Reload. This was so from 3.4 to
  4.3.
- Fixed: a server that stops in the middle of an answer is reported as one that takes too
  long, not as a broken connection. Names that end in `.localhost` are this
  computer.
- **Not yet:** calls (camera, microphone, WebRTC), `AudioWorklet`, the sound of a
  `<audio>` or `<video>` inside an audio graph, and the outside security review this
  version should have before anybody relies on it.
- **How it was checked.** All tests pass with the network in its own process and without. The
  code for Windows and macOS was compiled and linted from Linux, but not run.
- **Not checked for this release:** running on Windows and macOS, a real keyring, keychain or
  loudspeaker, an update from GitHub, the public web tests, and the sites in
  `docs/sites.txt`.

## 4.3.0

Scripts run faster, dates and numbers are written as people write them where they
live, and 3D pictures are drawn by the graphics card.

- **Scripts** run on [CoGgg JS 0.5](https://github.com/theraghavraman/coggg-js). Small
  functions are done in place instead of being called, and objects that were just
  made are cleaned up apart from the old ones. In Octane scripts are now
  about 5 times slower than Chrome's engine on average; with 4.2 it was 7. The goal
  for this version was 4.
- **`Intl` for 449 languages and regions**, Hindi first: numbers, money, dates, time
  zones, calendars, lists, plurals, sorting, and where words end, in pages and in
  workers. Until 4.2 all of it was American English. `toLocaleString()` and
  `localeCompare()` follow it.
- **`Temporal`**, the new dates and times of the language.
- **WebGL is drawn by the graphics card**, in a process of its own: the one that draws
  has neither the page nor the profile, and on Linux and macOS no files and no network
  either. If there is no card, it draws wrongly in a trial, or it stops, the page
  goes on with CoGgg's own drawing. `coggg://processes` says which it is;
  `--no-gpu` keeps the card out.
- **Pictures of pages get to the window by memory that both share**, not through a
  pipe. On a window of 2560 by 1600 a turn of the wheel is seen after 28 ms instead of
  55.
- Cubes of pictures in WebGL have no seams at their edges, and copying from a
  picture kept as sRGB gives the right brightness.
- A room can't ask the window for a picture of any size any more.
- **How it was checked.** some 35 fixed 3D scenes and 900 random ones were drawn by the
  processor and by Mesa's driver, the only one there is on the machine used: 99% of the
  random ones are the same but for a few pixels, and the others have thin lines, which
  may go through other pixels.
- **Not yet:** pages themselves are drawn by the processor, as before; so are 3D
  scenes that use textures with whole numbers.
- **Not checked for this release:** a real graphics card, Windows and macOS, the
  official tests for `Intl` and `Temporal`, the public web tests, the sites in
  `docs/sites.txt`, and Speedometer.

## 4.2.0

Pages are laid out more like in other browsers: sizes, flexible boxes, grids and
text follow the standards much more closely, and scripts that measure or scroll
get the answers they expect.

- **Sizes.** `min-content`, `max-content`, `fit-content` and `stretch` for widths
  and heights, percentages of heights that are only known later, margins that
  become one, `aspect-ratio`, `align-content` in ordinary blocks, `contain`,
  `content-visibility: hidden` and `contain-intrinsic-size`.
- **Floats** in the middle of a text go beside the line they are on, and text and
  boxes find the room beside them. `<br clear>` works.
- **Flexible boxes.** What an item asks for at least and at most, wrapping,
  baselines (also of the last line), and items that are stretched and then
  measured again.
- **Grids** were written anew: lines before the first one, named lines and areas
  that aren't there, `auto-fit` anywhere, `minmax()` and `fit-content()`,
  `fr` below 1, spanning items, baselines, and absolutely positioned boxes in an
  area. Form fields fill their cell.
- **Text.** Where a line may end is decided as the standard says: at spaces, not by
  the words beside them; beside pictures; in Japanese and Chinese with
  `line-break`, `word-break` and `overflow-wrap`; at soft hyphens (`hyphens`,
  `hyphenate-character`). New: `text-wrap: balance`, `tab-size`,
  `white-space-collapse`, `break-spaces`, `text-align-last`, `justify-all`,
  `text-justify`, `text-indent` with `hanging` and `each-line`,
  `text-transform: full-width` and `full-size-kana`.
- **`-webkit-line-clamp`** cuts a text off after so many lines, with `…`.
- **Measuring from scripts.** Elements with nothing in them, and `<br>`, are
  somewhere; an element in a line is as high as its own text;
  `offsetParent`, `offsetTop` and `offsetLeft` in boxes that are moved or scrolled;
  `elementsFromPoint()` finds all that is there, not only what is around the first;
  `checkVisibility()` with its options, `scrollParent()`, `DOMRectList`.
- **Scrolling from scripts.** `behavior: "smooth"` and `scroll-behavior`, also
  for links to a part of the page; `scrollIntoView()` with `block`, `inline` and
  `container`; `scroll-margin` and `scroll-padding`, so that a heading isn't hidden
  under a bar; `scrollend`. **Boxes that scroll now tell scripts so** (`scroll`),
  which long lists that load as you go rely on. `href="#"` goes to the top.
- **How it was checked.** Random layouts were compared with Taffy, a layout library
  that is tested against Chrome (used beside CoGgg, not in it). Simple ones that
  match, 4.1 and now: blocks 90% and 99.6%, flexible boxes 64% and 89%, grids 51% and
  90%, all of them in each other 72% and 94%. 550 of these are tests now.
- Small changes and whole pages take as long as with 4.1.
- **Not yet:** text from top to bottom (`writing-mode`), `zoom`, `calc-size()`,
  hyphens that the browser finds by itself, `hanging-punctuation`.
- **Not checked for this release:** Chrome itself, the public web tests, the sites
  in `docs/sites.txt`, Speedometer, and anything on macOS or Windows.

## 4.1.0

You can write in the page: in mail, documents, forums and notes that bring
an editor of their own.

- **Editors work.** What a page marks with `contenteditable` (also
  `plaintext-only`) or `designMode` can be clicked into, typed in, marked with
  mouse and keys, and changed. ProseMirror, Quill, Lexical and Trix, which many
  sites build on, were used from start to finish.
- **Keys:** letters, Enter, Shift+Enter, Backspace and Delete, by word with
  Ctrl (Option on a Mac), arrows, Home and End, with Shift to mark, bold, italic
  and underline, undo and redo.
- **Looks:** `document.execCommand()` with bold and its like, colours, fonts,
  headings, lists, indents, alignment, links, pictures, lines and HTML, and
  `queryCommandState()` and its family.
- **Undo** takes back any of it, exactly, and redo does it again.
- **Hindi, Chinese, Japanese and others:** text of an input method is put
  together right in the page, and its list of candidates opens at the caret.
  That is so in tabs with a process of their own too.
- **Copy and paste with looks.** Bold, links and lists go along, between pages and
  to and from other programs. Ctrl+Shift+V pastes only the text. Scripts and
  style sheets never come along.
- **One selection.** `getSelection()` tells scripts what you mark on any page, and
  what they mark is shown. Also new: `selectionchange` for it,
  `getTargetRanges()`, `Range.getClientRects()` of the text itself,
  `caretRangeFromPoint()`, `caretPositionFromPoint()`, `user-select: none`,
  and a press on a button leaves alone what is marked.
- **HTML is read as the standard says**, down to how broken pages are repaired.
  The public parser tests: 98.6% of 1,700 trees and all of 6,800 smaller
  pieces.
- In a text of 3,000 paragraphs a letter takes about 9 ms.
- Fixed on the way: `option.selected` and `input.checked` no longer change
  the `selected` and `checked` attributes; `MutationObserver` says what was
  beside a node that is gone; drawings that use a part of another by the page's whole
  address (`<use href="page#icon">`); floats in buttons are centred;
  the edge of rounded boxes with sides in several colours;
  `createContextualFragment()` reads for the place its range is in.
- **Not yet:** `beforeinput` in ordinary fields, dragging text, spell checking.
- **Not checked for this release:** the public web tests, the sites in
  `docs/sites.txt`, Speedometer, and anything on macOS or Windows.

## 4.0.0

Only what changed is done again. Before, one new word on a page made CoGgg
work out the styles, the layout and the picture of all of it.

- **Styles.** A change is compared with what the style sheets ask about, and
  only the elements it can matter to are looked at again.
- **Layout.** Boxes in which nothing changed are used again as they are, and
  only moved if something above them grew.
- **Drawing.** The page's picture is kept. What is different is drawn into it,
  and scrolling moves what is there and draws the strip that is new.
- On a page of 40,000 parts (`crates/coggg-shell/examples/change.rs`), a new
  word is on the screen in 7 ms; it took 350 ms. A row that pushes down
  everything under it takes 8 ms, and scrolling a bit under 2 ms.
- **Slow pages show up while they arrive.** When a page takes longer than a
  quarter of a second, what there is of it is shown, with its styles, and you
  can read, scroll and fill in fields while the rest and the scripts are still
  coming. What you did stays. If the connection breaks off, so does what came
  until then. Pictures, frames and scripts begin when all of the page's text
  is here, as before.
- Style sheets and scripts are asked for as soon as the page names them, not
  only when it has ended, and each only once.
- Scripts that measure (`offsetTop`, `getBoundingClientRect()`), and
  `getElementById` and its like, only look at what they need.
- **A checking mode** for developers: with `COGGG_CHECK_QUICK=1` everything is
  also done from the start, and CoGgg stops at the first difference. All
  tests pass in it, and so did thousands of random pages with random changes.
- Fixed on the way: rounding at the ends of floats, a few boxes in columns
  and tables, and letters and edges that sat a pixel further on at some zoom
  levels depending on what was drawn around them.
- **Not checked for this release:** the public web tests, the sites in
  `docs/sites.txt`, Speedometer, and anything on macOS or Windows.

## 3.9.0

What ordinary pages need: scrolling sideways, copy buttons, the right
picture, and the rules a site sets for its own pages.

- **Scrolling sideways.** A page that is wider than the window, and boxes with
  `overflow-x`, scroll with a touchpad, Shift and the wheel, the Left and
  Right keys, and a bar at the bottom. `overflow-x` and `overflow-y` are
  told apart now; before, the last one written counted for both. Scripts have
  `scrollLeft`, `scrollWidth`, `scrollX`, and the `left` of `scrollTo()`,
  `scrollBy()` and `scrollIntoView()`; boxes with `overflow: hidden` move for
  scripts only. `position: sticky` holds on to `left` and `right` too.
- **Copy and paste for pages.** `navigator.clipboard.writeText()` and
  `write()` (text only) and `document.execCommand("copy")` and `"cut"` work
  just after a click or a key, never by themselves. Pages hear `copy`, `cut`
  and `paste`, and may put words of their own on the clipboard or take the
  paste over. They can't read the clipboard: `readText()` is refused, and
  a password is never copied out of its field.
- **The right picture.** `srcset` with `x` and `w`, `sizes`, and `<picture>`
  with `media` and `type`: the smallest picture that is sharp enough for the
  window and the screen is loaded, and a sharper one that is there already
  stays. `currentSrc` says which it is.
- **AVIF pictures**, still ones, with transparency, more than 8 bits, tiles
  and turning. Of an animated one the first picture is shown.
- **Content security policies** (`Content-Security-Policy` headers and
  `<meta>`): what the policy doesn't allow isn't loaded or run. That covers
  scripts, styles, pictures, fonts, media, connections, workers, frames,
  forms and `<base>`, with nonces, hashes, `'strict-dynamic'`,
  `'unsafe-eval'` and `upgrade-insecure-requests`. Not yet: reports,
  `sandbox`, trusted types.
- **Sites that insist on https** (`Strict-Transport-Security`) are remembered
  in the profile, and nothing goes to them in the open again.
- **`integrity`** on scripts and style sheets is checked: a file that was
  changed isn't used.
- **One name.** Servers and scripts are told the same: `Mozilla/5.0 (…)
  CoGgg/3.9.0`. Before, servers heard another one than
  `navigator.userAgent` said.
- Keys such as Ctrl+C and Ctrl+A on the page reach its scripts first, as in
  other browsers.
- One new library: `re_rav1d` (BSD), which decodes AV1 in Rust, without its
  assembly, so that no assembler is needed to build CoGgg. 600,000 damaged
  files were tried on it.
- **Not checked for this release:** the public web tests (five folders are
  new in `tests/web/areas.txt`; they run with the next push), the sites in
  `docs/sites.txt`, Speedometer, and anything on macOS or Windows.

## 3.8.0

Uploading files, printing, and screen readers.

- **Uploading files.** `<input type=file>` shows the system's dialog, after
  a click or a key: one file, several (`multiple`), the kinds the page asks
  for (`accept`) or a whole folder (`webkitdirectory`). It shows its button
  and the names chosen. Files dropped on it are its files. `FileList`,
  `File`, `Blob`, `FileReader`, `FormData` and `showPicker()` work, and a
  form sends the files as `multipart/form-data` without reading them whole
  into memory.
- Files dropped on a page reach its drop zones: `dragenter`, `dragover` and
  `drop` with `dataTransfer.files` and `items`.
- The window keeps the files' paths. Pages, and their processes, get a
  number for each file, and read it through the window, which checks the
  site: see SECURITY.md.
- **Printing.** Ctrl+P (Cmd+P on a Mac) or the menu's **Print…** writes the
  page as a PDF and gives it to the system's PDF viewer, to print.
  Ctrl+Shift+P or **Save as PDF…** saves it; that always works.
  `window.print()` does the same after a click or a key, with `beforeprint`
  and `afterprint`.
- Pages are laid out for paper: `@media print` and `<link media=print>`,
  `@page` with `size` and margins, `break-before`, `break-after`,
  `break-inside` (and the `page-break-` names), `orphans` and `widows`. Lines,
  pictures and table rows are not cut in two, and a table's head comes again
  on every sheet it goes on to. Backgrounds are printed only when asked for.
- **The PDF is written by CoGgg itself.** Text stays text, with only the
  letters used from each font, so it can be found, copied and read aloud;
  links work. `coggg --print-to-pdf FILE` prints without a window, with
  `--paper`, `--print-margins`, `--print-scale`, `--pages` and
  `--print-backgrounds`.
- **Screen readers** read the window and the page, through AccessKit (UI
  Automation on Windows, the Accessibility API on macOS, AT-SPI on Linux).
  The page's process works out what each part is from the HTML and its ARIA
  attributes: roles, names, values, states, live regions and where it is.
  Only what changed is sent, and only while a screen reader asks. A click,
  the keyboard or a new value asked for by the screen reader goes to the
  page.
- **The keyboard alone:** F6 goes from the page to the address field and to
  the toolbar, whose buttons Tab and the arrows go through, with a ring that
  shows where the keyboard is. Enter or Space presses.
- **Public web tests:** the files, forms and `FormData` folders run whole
  (`/FileAPI/`, `/html/semantics/forms/the-input-element/`,
  `/html/semantics/forms/form-submission-0/`, `/xhr/formdata/`) pass 2,440
  of 4,210 checks (3.5.0: 2,413). The usual run passes 90,123 of 109,373;
  one file does better and none worse than with 3.5.0 on the same computer.

## 3.7.0

The window on the graphics card.

- **The window is shown with the graphics card** where there is one that
  works, through `wgpu`: Metal on macOS, Direct3D 12 on Windows, Vulkan or
  OpenGL on Linux. The window's own parts and the picture of the page are
  pictures of their own on the card; only the rows that changed are sent,
  and the card puts them together. Pages look as before: the pixels are
  copied as they are.
- Without a card, with a driver that draws with the processor (such as
  Mesa's llvmpipe), or when the card is lost, CoGgg goes on with the
  processor as before. `--no-gpu` asks for that. `coggg://processes` says
  which one draws, and why.
- Pages still draw themselves with the processor in their own process, and
  never touch the card or its driver.
- `COGGG_FRAME_TIMES=FILE` writes how long each picture of the window took,
  for measuring.

## 3.6.0

Films and sounds, and elements that fill the screen.

- **`<video>`, `<audio>` and `new Audio()` play.** CoGgg reads MP4, WebM,
  Ogg, MP3, AAC, FLAC and WAV itself, a part of the file at a time, and asks
  only for the parts it needs (`Range`). The pictures and the sound are
  unpacked by the system's own decoders: VideoToolbox and AudioToolbox on
  macOS, Media Foundation on Windows, GStreamer on Linux. Vorbis is unpacked
  by CoGgg itself. Which formats play depends on the system; `canPlayType()`
  asks it, and a film that can't be played says why on the page.
- **Films in a process of their own.** `coggg --media` unpacks and plays, in a
  sandbox of its own, so a broken file can't take the page or the window with
  it. `coggg://processes` lists it for each site.
- Controls for films, also with scripts off: play, time, sound, captions and
  full screen, by mouse and by keyboard. A page makes no sound before you have
  clicked or typed in it.
- **Media Source Extensions:** a script can put a film together from pieces,
  and change the quality while it plays, as most video sites do.
- **Captions:** `<track>` with WebVTT, and text tracks for scripts.
- **Full screen for elements:** `requestFullscreen()`, `exitFullscreen()`,
  `fullscreenElement`, the events, `:fullscreen` and `::backdrop`, only after
  a click or a key. Escape leaves it; F11 fills the screen with the window as
  before.
- A film can be drawn on a canvas or used in WebGL.
- On Linux, GStreamer is loaded when it is there. Without it, or without the
  plugin a film needs, the film says what is missing; the rest of CoGgg works.
- The `load` event of a page waits for the first picture of its films, and a
  request of a script that went to another site and came back is treated as
  that site's, as the standards say.
- **Public web tests:** the sample of films' tests passes 88 of 142 checks
  (3.5.0: 24 of 130), and `/media-source/` now runs too, with 515 of 773.
  41 files do better, none worse than with 3.5.0 on the same computer.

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
