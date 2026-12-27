# Contributing

## The rule that matters most

CoGgg's engines are its own: no WebView, no other browser's engine, no
JavaScript engine of others and no CSS layout library. And no site-specific fixes: when a site looks wrong, find the
CSS or HTML feature behind it and fix that, with a small page in the tests.

## Where things are

| Folder | What it does |
| --- | --- |
| `crates/coggg-engine` | HTML, CSS, layout, the display list, hit testing, the inspector's explanations |
| `crates/coggg-browser` | Network, cookies, cache, images, downloads, settings, CoGgg's own pages |
| `crates/coggg-canvas` | What scripts draw on: shapes, pictures and letters on a `<canvas>` |
| `crates/coggg-gl` | WebGL: the compiler for shaders, the rasterizer, and orders for a graphics card |
| `crates/coggg-script` | What pages' scripts see: the DOM, events, `fetch` and the rest, on that engine |
| `crates/coggg-shell` | The window, menus, tabs, the inspector panel and the command line |
| `demo/` | The built-in tour, `coggg://demo/…` |
| `packaging/`, `scripts/` | Installers and release tools |

The JavaScript engine (language, library, WebAssembly, TypeScript) is in
[a repository of its own](https://github.com/theraghavraman/coggg-js). To try
a change to it here, build with your copy:

```sh
cargo build --config 'patch."https://github.com/theraghavraman/coggg-js".coggg-js.path="../coggg-js"'
```

If your copy has another version number than the one in `Cargo.lock`, run
`cargo update -p coggg-js` with the same `--config` first; otherwise Cargo goes
on using the old one.

When it has a new version, change the tag in `Cargo.toml` and run
`cargo update -p coggg-js`, then `scripts/check-engine.sh`: it fetches the engine
into an empty Cargo folder, with `--locked`, and tries scripts, changes to the
document, `Intl` and `Temporal` in a page. Every push does the same.

## The public web tests

Every push runs a part of [web-platform-tests](https://web-platform-tests.org),
which browser makers share, and shows the score on the run's page: how many
single checks pass, and which files got better or worse than
`tests/web/expected.json` says. The run fails if something got worse.

```sh
cargo build --release
scripts/web-tests.py                          # what tests/web/areas.txt names
scripts/web-tests.py --show /css/css-grid/    # one folder, with what fails
scripts/web-tests.py --update                 # expect these results from now on
```

Films and sounds need codecs. On Debian and Ubuntu they are in these packages,
which `tests/web/codecs.txt` lists for the workflow too:

| Package | What the tests need it for |
| --- | --- |
| `gstreamer1.0-plugins-base` | Opus; turning sound and pictures into other formats |
| `gstreamer1.0-plugins-good` | VP8, VP9, FLAC, MP3 |
| `gstreamer1.0-libav` | H.264, H.265, AAC |
| `gstreamer1.0-plugins-bad` | AV1 |

```sh
sudo apt install $(sed 's/#.*//' tests/web/codecs.txt)
```

Without them some 60 files in `media-source` and `html` fail, and the score of
these areas says nothing about CoGgg.

It needs Python 3 and git, fetches the tests once (at the version in
`tests/web/version.txt`) and uses the ports 8000, 8443 and a few more on your
computer. When a change makes tests pass, write the new results down with
`--update` in the same commit.

Results can differ a little between computers (fonts, codecs, speed), so
`expected.json` belongs to one: its first line names the image of GitHub's runner
it was recorded on (such as `ubuntu24 20261129.29.1`) and the versions of the codec
packages. The table on the run's page has each area beside what was expected
there, and says above it when the image or a package is another one now. For the
whole set, take over the `expected.json` that each run on GitHub keeps among its
files rather than one from your own computer; when GitHub's image has changed, do it
in a commit of its own, so that a change of CoGgg isn't mixed up with one of the image.

## Before you open a pull request

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
COGGG_CHECK_QUICK=1 cargo test --workspace
scripts/licenses.py        # after changing dependencies
```

The oldest Rust that has to do is 1.91 (`rust-version` in `Cargo.toml`); a job of
its own builds with it.

`COGGG_CHECK_QUICK=1` compares every quick result (only what changed is done
again) with one from the start and stops at the first difference. It works for
the browser and `scripts/web-tests.py` too, where it makes everything slow.

`coggg --screenshot out.png --size 1280x900 page.html` draws a page without a
window, and `coggg --explain ID page.html` says how an element was laid out.
On arm64 Linux, linking is much faster with LLD
(`RUSTFLAGS="-Clink-arg=-fuse-ld=lld"`).

Contributions are under the project's licence, MIT or Apache 2.0.
