# CoGgg

**A small web browser that can show its work.** Open a page, press
**Inspect**, click anything on it, and CoGgg tells you why it looks that way:
which CSS rule won, which ones it beat, what was inherited and from where, and
how the box got its size.

CoGgg has its own rendering engine, CoGgg Engine, and its own JavaScript
engine, CoGgg JS, both written from scratch in Rust. (Until 3.3 the browser
was called Cognet.) It doesn't use Chromium, WebKit or Gecko, nor V8.
[The JavaScript engine](https://github.com/theraghavraman/coggg-js) also runs WebAssembly and
TypeScript, and works without the browser.

![CoGgg explaining how an element was laid out](docs/images/inspect.png)

## Download

Get the newest version from
[Releases](https://github.com/theraghavraman/coggg/releases/latest).

| System | File | Needs |
| --- | --- | --- |
| macOS | `CoGgg-…-macos-universal.dmg` | macOS 11 or later, Apple silicon or Intel |
| Windows | `coggg-…-windows-x64-setup.exe` | Windows 10 or later, 64-bit |
| Debian, Ubuntu | `coggg_…_amd64.deb` | Ubuntu 24.04, Debian 13 or later |
| Other Linux | `coggg-…-linux-x86_64.tar.gz` | glibc 2.39, X11 or Wayland |

Each file has a `.sha256` checksum next to it. If your system warns that it
doesn't know the developer, that release was not signed:

- **macOS:** open CoGgg once, then allow it under System Settings > Privacy &
  Security > Open Anyway. (On macOS 14 and earlier: right-click the app and
  choose Open.)
- **Windows:** choose More info, then Run anyway.

## What it's good at, and what it isn't

CoGgg suits articles, documentation, blogs, forums and other pages made of
text and pictures, web apps made with today's frameworks (React, Vue, Svelte,
Angular, Next.js, Nuxt, SvelteKit, Astro and others) as long as they don't need
what is listed below, and anyone learning or debugging CSS.

It isn't a replacement for your main browser yet. These don't work:

- video calls (the camera; voice calls work since 5.1), `AudioWorklet`, picture in
  picture
- some films: which formats play depends on the decoders of the system. On
  Linux CoGgg needs GStreamer with its `good` and `libav` plugins; VP8 doesn't
  play on macOS and Windows, AV1 only where the system has a decoder for it
- long calculations at Chrome's speed: since 3.1 CoGgg turns busy scripts into
  machine code, but in the Octane tests it is still about 6.6 times slower than
  Chrome 159 (scores 7,743 and 51,143, the middle of three runs each, on the
  same GitHub Actions Mac: Apple M1, virtual, 3 cores, 7 GB, macOS 26.7;
  December 31, 2026)
- sync between computers
- printing goes through a PDF: CoGgg writes the page as a PDF and the
  system's PDF viewer prints it; there is no preview with paper settings in
  the window yet
- screen readers read the window and pages in its own frames, but not yet
  frames of other sites; this was tested with Linux's screen reader interface
  only

Please keep using your usual browser for banking and anything important.

## What it has

- Tabs, bookmarks, history, downloads, find in page, zoom, private windows and
  your last session back
- Extensions made for Chrome, from a file or folder (menu > **Extensions**)
- Search or type an address in one bar, with suggestions from your own history
- Voice calls: a site hears you only after you allow it, and the toolbar shows it
- Passkeys, cookies that are kept encrypted, and warnings about sites that only look
  like ones you know
- Bookmarks from Chrome, Firefox and others
- Third-party cookies always blocked, no tracking, nothing sent to us:
  see [PRIVACY.md](PRIVACY.md)
- A crash or a runaway script stops one page, not the browser
- The window and 3D pictures (WebGL) drawn with the graphics card where there is
  one, otherwise with the processor (`--no-gpu` asks for the processor)
- Dates, numbers and sorting as in 449 languages and regions, Hindi among them
- Uploading files and folders, by the system's dialog or by dropping them
- Printing to PDF (Ctrl+P or Cmd+P), with `@media print` and `@page`
- Screen readers, through AccessKit, and the keyboard alone: Tab, and F6 for
  the address field and the toolbar
- Commands for scripts and tests: `coggg --screenshot page.png ADDRESS`,
  `coggg --print-to-pdf page.pdf ADDRESS`, `coggg --explain ELEMENT_ID
  ADDRESS`, `coggg --help`

Press the menu button and choose **Keyboard shortcuts** for the keys.

## Build it

You need [Rust](https://rustup.rs) 1.91 or later.

```sh
git clone https://github.com/theraghavraman/coggg.git
cd coggg
cargo run --release
```

On Debian or Ubuntu, first:
`sudo apt install libxkbcommon-x11-0 libx11-6 libxcursor1 libxrandr2 libxi6`.
For films and sounds also `gstreamer1.0-plugins-good gstreamer1.0-libav
gstreamer1.0-pulseaudio`; CoGgg builds and runs without them.

`cargo test --workspace` runs the tests.
[CONTRIBUTING.md](CONTRIBUTING.md) has the layout of the code and the house
rules, [docs/ENGINE.md](docs/ENGINE.md) what the engine supports, and
[docs/RELEASING.md](docs/RELEASING.md) how releases are made.

## Help

- Something looks wrong or doesn't work:
  [open an issue](https://github.com/theraghavraman/coggg/issues)
- A security problem: [SECURITY.md](SECURITY.md), please not in public

## Licence

MIT or Apache 2.0, whichever you prefer ([LICENSE-MIT](LICENSE-MIT),
[LICENSE-APACHE](LICENSE-APACHE)). The software and fonts CoGgg includes are
listed with their licences in
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt), also in the browser at
`coggg://licenses`.
