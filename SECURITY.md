# Security

## Report a problem

Please don't open a public issue. Use
[Report a vulnerability](https://github.com/theraghavraman/cognet/security/advisories/new)
on GitHub. Say which version and system you use and how to repeat it; a small
page that shows it helps most. You'll get an answer as soon as possible, and
credit in the release notes if you'd like it.

Only the newest release gets fixes.

## What Cognet protects

- A web page can't read files on the computer or open Cognet's own pages (such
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
  Cognet's own pages and extensions' pages stay in the window.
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
  list a folder, write a file, connect and start a program. `cognet://processes`
  shows every room with what is in place; a part the system doesn't offer
  (an older Linux without Landlock, for example) is named there, and the room
  runs without it.
- A page's scripts are stopped when they take too long, use too much memory or
  nest too deeply. A crash while drawing a page stops that page only; a crash
  of a room's process stops only the pages of that room.
- An extension's scripts can use what its manifest says and the user has
  allowed, and nothing else. They see a page but not the page's own objects,
  and the page doesn't see theirs; web pages can't use what extensions can.
- Downloaded files are never opened or run, and are marked as coming from the
  internet so macOS and Windows check them.

## What it doesn't have

Know these before you rely on it:

- **Frames of another site stay in the page's room.** Chrome puts each such
  frame in its site's process; Cognet keeps it in the process of the page
  around it, so a room can hold another site's frame. Its cookies and data
  stay apart as before, but a room that a bug took over could read that
  frame's page.
- **The window itself has no sandbox.** It holds the profile and talks to the
  network for the rooms, so a bug in the window, in how it checks the rooms'
  requests or in an extension's background script runs with your user
  account's rights. Cognet's own pages and extensions' pages run there.
- `--one-process` (or `COGNET_ONE_PROCESS=1`) runs every page in the window
  again, without rooms or a sandbox; `--no-sandbox` keeps the rooms but leaves
  out their sandbox. The headless tools (`--screenshot` and the like) always
  run in one process.
- **Machine code** (since 3.1). In every browser the compiler for scripts is
  where most dangerous mistakes were found, because Rust can't check what it
  writes. Cognet's is tested with the official suite and with random programs,
  but it is new. `cognet --no-jit` runs without it: slower, and with one thing
  less to go wrong.
- **Extensions are not checked by anybody.** There is no shop that looks at
  them first, and one that may "read and change every page you open" can read
  what you type there. Add only those you trust.
- No warnings about known dangerous sites, and no memory of which sites
  insist on `https` (HSTS).
- A public name that points at a private address (DNS rebinding) is not
  detected.
- Profile files, cookies included, are not encrypted.

For banking and other sensitive accounts, use a mainstream browser.
