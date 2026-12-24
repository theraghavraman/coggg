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
- A page's scripts are stopped when they take too long, use too much memory or
  nest too deeply. A crash while drawing a page stops that page only.
- An extension's scripts can use what its manifest says and the user has
  allowed, and nothing else. They see a page but not the page's own objects,
  and the page doesn't see theirs; web pages can't use what extensions can.
- Downloaded files are never opened or run, and are marked as coming from the
  internet so macOS and Windows check them.

## What it doesn't have

Know these before you rely on it:

- **No sandbox around the program and no separate processes.** All tabs, and all
  frames in them, share one process with your user account's rights. The engine is memory-safe Rust apart from small
  parts of its dependencies, the allocator and the compiler to machine code,
  but the big browsers have a second wall and Cognet doesn't.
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
