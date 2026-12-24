# Cognet

**A small web browser that can show its work.** Open a page, press
**Inspect**, click anything on it, and Cognet tells you why it looks that way:
which CSS rule won, which ones it beat, what was inherited and from where, and
how the box got its size.

Cognet has its own rendering engine and its own JavaScript engine, both written
from scratch in Rust. It doesn't use Chromium, WebKit or Gecko, nor V8.
[The JavaScript engine](crates/cognet-js/README.md) also runs WebAssembly and
TypeScript, and works without the browser.

![Cognet explaining how an element was laid out](docs/images/inspect.png)

## Download

Get the newest version from
[Releases](https://github.com/theraghavraman/cognet/releases/latest).

| System | File | Needs |
| --- | --- | --- |
| macOS | `Cognet-…-macos-universal.dmg` | macOS 11 or later, Apple silicon or Intel |
| Windows | `cognet-…-windows-x64-setup.exe` | Windows 10 or later, 64-bit |
| Debian, Ubuntu | `cognet_…_amd64.deb` | Ubuntu 24.04, Debian 13 or later |
| Other Linux | `cognet-…-linux-x86_64.tar.gz` | glibc 2.39, X11 or Wayland |

Each file has a `.sha256` checksum next to it. If your system warns that it
doesn't know the developer, that release was not signed:

- **macOS:** open Cognet once, then allow it under System Settings > Privacy &
  Security > Open Anyway. (On macOS 14 and earlier: right-click the app and
  choose Open.)
- **Windows:** choose More info, then Run anyway.

## What it's good at, and what it isn't

Cognet suits articles, documentation, blogs, forums and other pages made of
text and pictures, web apps made with today's frameworks (React, Vue, Svelte,
Angular, Next.js, Nuxt, SvelteKit, Astro and others) as long as they don't need
what is listed below, and anyone learning or debugging CSS.

It isn't a replacement for your main browser yet. These don't work:

- video, audio and calls
- components with styles of their own (shadow trees), moving styles (CSS
  animations) and turned or scaled boxes; so many of the largest web apps
  (maps, office suites) work only in part
- 3D graphics at the speed of a graphics card: Cognet draws WebGL with the
  processor
- long calculations at Chrome's speed: since 3.1 Cognet turns busy scripts into
  machine code, but in the Octane tests it is still 3 to 20 times slower than
  Chrome's engine; WebAssembly isn't turned into machine code yet
- uploading files, printing
- sync between computers
- screen readers: Cognet doesn't describe its window to them yet

Please keep using your usual browser for banking and anything important.

## What it has

- Tabs, bookmarks, history, downloads, find in page, zoom, private windows and
  your last session back
- Extensions made for Chrome, from a file or folder (menu > **Extensions**)
- Search or type an address in one bar, with suggestions from your own history
- Third-party cookies always blocked, no tracking, nothing sent to us:
  see [PRIVACY.md](PRIVACY.md)
- A crash or a runaway script stops one page, not the browser
- Commands for scripts and tests: `cognet --screenshot page.png ADDRESS`,
  `cognet --explain ELEMENT_ID ADDRESS`, `cognet --help`

Press the menu button and choose **Keyboard shortcuts** for the keys.

## Build it

You need [Rust](https://rustup.rs) 1.91 or later.

```sh
git clone https://github.com/theraghavraman/cognet.git
cd cognet
cargo run --release
```

On Debian or Ubuntu, first:
`sudo apt install libxkbcommon-x11-0 libx11-6 libxcursor1 libxrandr2 libxi6`

`cargo test --workspace` runs the tests.
[CONTRIBUTING.md](CONTRIBUTING.md) has the layout of the code and the house
rules, [docs/ENGINE.md](docs/ENGINE.md) what the engine supports, and
[docs/RELEASING.md](docs/RELEASING.md) how releases are made.

## Help

- Something looks wrong or doesn't work:
  [open an issue](https://github.com/theraghavraman/cognet/issues)
- A security problem: [SECURITY.md](SECURITY.md), please not in public

## Licence

MIT or Apache 2.0, whichever you prefer ([LICENSE-MIT](LICENSE-MIT),
[LICENSE-APACHE](LICENSE-APACHE)). The software and fonts Cognet includes are
listed with their licences in
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt), also in the browser at
`cognet://licenses`.
