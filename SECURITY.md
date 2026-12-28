# Security

## Report a problem

Please don't open a public issue. Use
[Report a vulnerability](https://github.com/theraghavraman/coggg/security/advisories/new)
on GitHub. Say which version and system you use and how to repeat it; a small
page that shows it helps most. You'll get an answer as soon as possible, and
credit in the release notes if you'd like it.

Only the newest release gets fixes.

## What CoGgg protects

- A web page can't read files on the computer or open CoGgg's own pages (such
  as settings), whether by a link, a script, a form or a server's redirect.
- A page on the internet can't load anything from your local network, ask it
  for data or send forms to it. It can link to an address there, as in other
  browsers.
- A form sent from another site doesn't carry your sign-in (cookies follow
  `SameSite`), and the receiving site is told where it comes from.
- Scripts read other sites' answers only with those sites' permission (CORS),
  and third-party cookies are blocked, using the Public Suffix List to tell
  sites apart.
- Pages of different sites that show each other in frames, or open each other in
  tabs, can send each other messages and nothing else. A frame's `sandbox` is
  obeyed, and a site can refuse to be shown in a frame (`X-Frame-Options`,
  `frame-ancestors`). Frames of other sites get no cookies, and keep their data
  apart for each site they are shown in.
- On an `https` page, everything is loaded over `https`. A site whose
  certificate can't be verified is not opened, and there is no button to go on
  anyway.
- **Each site in a process of its own** (since 3.4). The pages of one site
  (`example.com` and its subdomains) run in a process of their own, a room,
  which runs their scripts and draws them. A room has no network, cookies,
  cache, stored site data, fonts or clipboard of its own: it asks the window,
  and the window refuses anything that belongs to another site. Links,
  redirects and forms to another site move the tab to that site's room.
  Pages on this computer share one room; a `data:` page gets one to itself.
  CoGgg's own pages and extensions' pages stay in the window.
- **A frame of another site is in that site's process too** (since 3.5), not in
  that of the page around it. The page around gets its picture, and passes on
  the mouse and the keyboard; what the two say to each other
  (`postMessage`, ports) goes through the window, which checks who says it.
  A room never gets another site's cookies, storage or files, also not by
  saying that it shows a frame of that site.
- **Each room in a sandbox** (since 3.4), set up before the room reads any
  page:
  - Linux: no new privileges, Landlock (no file may be opened, no connection
    made) and a seccomp list of the 46 system calls a room needs; any other
    call fails.
  - macOS: `sandbox_init` with a profile that denies files, the network and
    other programs.
  - Windows: low integrity, a job object that lets the room start no other
    program, and mitigation policies (no win32k calls, no code from the
    network, no extension points, strict handles).

  Each room checks its own walls when it starts, by trying to open a file,
  list a folder, write a file, connect and start a program. `coggg://processes`
  shows every room with what is in place; a part the system doesn't offer
  (an older Linux without Landlock, for example) is named there, and the room
  runs without it.
- **Films and sounds are unpacked in a process of their own** (since 3.6),
  `coggg --media`, one for each site, not in the window or the room. It gets
  the pieces of a file from the page's room and gives back pictures and
  sound. It loads the system's decoders and opens the loudspeaker first, then
  goes into a sandbox:
  - Linux: no new privileges, Landlock, and the room's list of system calls
    with about 30 more that GStreamer and the sound server need (pipes,
    `ioctl`, `sendmsg` and the like on what is already open; no new files or
    connections).
  - macOS: `sandbox_init` with a profile that allows only Apple's decoder
    process and the sound services.
  - Windows: as a room's, but it may use win32k, which Media Foundation
    needs.

  `coggg://processes` shows it with what is in place.
- **The network has a process of its own** (since 5.0), `coggg --network`. It
  looks up names, makes the connections, checks certificates and reads what servers
  answer; the window tells it what to ask for, and adds the cookies itself. It has no
  profile and no files (it loads the system's certificates first), and can't start
  programs: on Linux by Landlock and seccomp, on macOS by `sandbox_init`, on Windows by a job
  and low integrity, which keeps it from writing, not from reading. If it stops, the
  next request starts another.
- **The microphone** (since 5.1) is opened only after the user allows it for a site, in
  a question drawn over the toolbar that takes no answer in its first half second. Only the page in
  front can ask, no frame can, and the window checks that the room asks for its own site. The
  sound goes from a process of its own, `coggg --microphone`, through the window to
  the rooms that were allowed, and to no other. The toolbar says **Mic is on** as long as a room gets it. That
  process has no network and no files: on Linux by Landlock and seccomp once the sound system is
  connected, on macOS by a profile, on Windows by a job.
- **Calls** (since 5.1) are made in `coggg --network`; rooms only say to whom. A page can't
  use them to reach servers in the local network that a page of the internet may not ask,
  and isn't told the computer's addresses there unless it may hear the microphone. Who
  is on the other side is proven by the key's fingerprint that the page was given: a call is
  as private as the site that brought both together.
- **Cookies and passkeys are encrypted on disk** (since 5.0) with AES-256-GCM. The
  system keeps the key (keychain, DPAPI, secret service), or a file in the profile if there
  is no such service or the profile was named with `--profile`; the settings say which. It
  protects a copy of the files, such as a backup. It doesn't protect from a program
  that runs as you: that one can ask for the key too.
- **Passkeys** (since 5.0): the window makes and uses the private key; no page and no
  room ever has it. The signature names the site as the window knows it, so a page
  that looks like another can't use its passkeys. The question is drawn over the toolbar,
  where no page can draw, and takes no answer in its first half second. Eight wrong
  PINs shut the passkeys. Frames can't ask.
- **Warnings** (since 5.0) about names made to look like another site's, and about
  sites on a list, if the user has chosen one. Both are looked up on the computer. The list of
  known names is short, so no warning doesn't mean that a site is good.
- **Updates** (since 5.0), in builds that have a key for them: a new version is taken
  only if a list signed with that key (Ed25519) names the file, its size and its
  SHA-256, and only if it is newer. It is checked again before it is used, and has to
  run once before it takes the old one's place.
- An element fills the screen only after a click or a key in its page, never
  in a frame, and Escape always leaves.
- **Files you choose to upload** (since 3.8): a page shows the system's dialog
  only after a click or a key in it. The window keeps the files' paths; a
  page, and its room, get a number for each file and its name, size, type
  and time, never the path. Reading a file, or sending it with a form,
  goes through the window, which checks that the number was given to that
  page's site. A room's sandbox stays as it is: it can't open the file
  itself.
- **Printing** (since 3.8): a page asks to print only after a click or a key.
  A room writes the PDF; the window saves or opens it only when it asked or
  the page was just clicked, and only if it begins as a PDF does.
- **Screen readers** (since 3.8): what a room tells the window of its page for
  a screen reader is checked like the rest of what it says, and what the
  screen reader asks goes back only to the room of the page shown.
- **A site's own rules** (since 3.9): a page's `Content-Security-Policy` decides
  what it loads and runs. It is checked where the page is, in its room, also
  after redirects. Three limits: a `style` attribute that a script writes is
  not checked, a script written with `document.write()` counts as one that
  the page's own script brought, and nothing is reported to the site.
- **Only `https`** (since 3.9): a site that says so in
  `Strict-Transport-Security` gets nothing in the open any more. Only sites
  the user goes to are remembered, so that others can't use it to know the
  user again.
- **`integrity`** (since 3.9): a script or style sheet that isn't the one the
  page expects isn't used.
- **What a page made itself** and gave a `blob:` address (`URL.createObjectURL`) is
  found only by pages of the same site, in the room it was made in, until the page
  is gone. The addresses can't be guessed, and a policy has to name `blob:`.
- **Servers can't send without end**: CoGgg reads at most 32 MB of a page or a script,
  8 MB of a style sheet and 256 MB of what a script asks for.
- **The clipboard** (since 3.9): a page may put text on it for five seconds
  after a click or a key, and sees what is on it only when the user pastes.
  The window gives a room the text only right after a paste, and a password
  never leaves its field.
  Since 4.1 that goes for HTML, too. What is pasted into a text of the page
  is cleaned first: no scripts, event handlers, style sheets, frames or
  `javascript:` links.
- **AVIF pictures** (since 3.9) are decoded by `re_rav1d`, a Rust version of
  `dav1d` that has unchecked parts, in the page's room.
- **A page that never ends** (since 5.2) can't hold up the window, other sites or
  the closing of its tab, as it runs in its room. A script in a page that you are
  looking at may work for as long as it wants. If you do something there and the page doesn't
  come to it for 8 seconds, the window asks whether you want to wait or stop
  it, in a question drawn over the toolbar. Stopping ends the page's scripts, and
  the room's process if that doesn't help within 5 seconds. Without being asked, scripts are stopped
  4 seconds into an event, or 10 into loading, when their tab is closed or goes
  elsewhere, and 30 seconds later when nobody sees the page. Pages of one site
  share a process and so wait for each other. What runs in the window's own process
  (`--one-process`, the headless tools, pages of extensions and CoGgg's
  own) is always stopped after 4 and 10 seconds.
- A page's scripts are stopped when they use too much memory or
  nest too deeply. A crash while drawing a page stops that page only; a crash
  of a room's process stops only the pages of that room.
- An extension's scripts can use what its manifest says and the user has
  allowed, and nothing else. They see a page but not the page's own objects,
  and the page doesn't see theirs; web pages can't use what extensions can.
- Downloaded files are never opened or run, and are marked as coming from the
  internet so macOS and Windows check them.

## What it doesn't have

Know these before you rely on it:

- **A frame's picture goes through the page around it.** The room of the page
  around draws the frame's picture into its own, so a room that a bug took over
  could see what a frame of another site shows, and press keys in it. It
  can't read the frame's page, cookies or data. Chrome puts the pictures
  together in a process of its own.
- **Pages of one site in frames of different pages** share that site's
  process, as its tabs do.
- **A page of an extension** (what its button opens, a panel) is in the
  window's process, and so are the frames in it.
- **3D pictures are drawn in a process of their own** (since 4.3). It gets checked
  orders, never a page's own text, and has no files, no network and no other
  process: on Linux by Landlock and seccomp, on macOS by a profile (not tried on a
  Mac yet), on Windows by a job and a low level of trust,
  which keep it from writing and from starting programs, but not from reading. It does reach the card's
  driver, so a bug in one could be used to take that process over, and from there
  what the driver lets it do. `--no-gpu` keeps the driver out.
- **The graphics card's driver runs in the window** (since 3.7), when CoGgg
  draws with the card. Rooms never reach it: they send rows of pixels, whose
  size the window checks, and nothing else for the card. A bug in a driver
  could still be reached through what the window sends, which comes from
  pages. `--no-gpu` keeps the driver out.
- **Screen readers see what the page shows**, as in other browsers: text,
  values of fields (not passwords: those are dots), links and the like go to
  the system's screen reader while one asks.
- **Nobody from outside has reviewed it.** What is written here was built and tested
  by the people who make CoGgg. Until others have looked, take it as untested.
- **The window itself has no sandbox.** It holds the profile, so a bug in the window,
  in how it checks what the rooms and the network's process say, or in an
  extension's background script runs with your user account's rights. CoGgg's own pages and extensions' pages run there.
- **The decoders of films are the system's**, not CoGgg's, and are large and
  written in C; most dangerous mistakes in browsers' handling of films were
  found in decoders. On Linux and Windows they run inside `coggg --media`,
  whose sandbox has to allow more than a room's. On macOS VideoToolbox runs
  in a process of Apple's.
- `--one-process` (or `COGGG_ONE_PROCESS=1`) runs every page in the window
  again, without rooms or a sandbox; `--no-sandbox` keeps the rooms but leaves
  out their sandbox. The headless tools (`--screenshot` and the like) always
  run in one process.
- **Machine code** (since 3.1). In every browser the compiler for scripts is
  where most dangerous mistakes were found, because Rust can't check what it
  writes. CoGgg's is tested with the official suite and with random programs,
  but it is new. `coggg --no-jit` runs without it: slower, and with one thing
  less to go wrong.
- **Extensions are not checked by anybody.** There is no shop that looks at
  them first, and one that may "read and change every page you open" can read
  what you type there. Add only those you trust.
- No list of dangerous sites comes with CoGgg, and no list of sites that insist
  on `https` from the start: CoGgg learns it when it has been there once.
- A public name that points at a private address (DNS rebinding) is not
  detected.
- Profile files other than cookies and passkeys (history, bookmarks, what sites
  keep with `localStorage` and the like) are not encrypted.

For banking and other sensitive accounts, use a mainstream browser.
