# Contributing

## The rule that matters most

Cognet's engines are its own: no WebView, no other browser's engine, no
JavaScript engine of others and no CSS layout library. And no site-specific fixes: when a site looks wrong, find the
CSS or HTML feature behind it and fix that, with a small page in the tests.

## Where things are

| Folder | What it does |
| --- | --- |
| `crates/cognet-engine` | HTML, CSS, layout, the display list, hit testing, the inspector's explanations |
| `crates/cognet-browser` | Network, cookies, cache, images, downloads, settings, Cognet's own pages |
| `crates/cognet-js` | The JavaScript engine: language, library, WebAssembly, TypeScript; see its README and DESIGN. It is also a project of its own: copy it over whole after changing it there |
| `crates/cognet-canvas` | What scripts draw on: shapes, pictures and letters on a `<canvas>` |
| `crates/cognet-gl` | WebGL: the compiler for shaders, and the rasterizer |
| `crates/cognet-script` | What pages' scripts see: the DOM, events, `fetch` and the rest, on that engine |
| `crates/cognet-shell` | The window, menus, tabs, the inspector panel and the command line |
| `demo/` | The built-in tour, `cognet://demo/…` |
| `packaging/`, `scripts/` | Installers and release tools |

## Before you open a pull request

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
scripts/licenses.py        # after changing dependencies
```

`cognet --screenshot out.png --size 1280x900 page.html` draws a page without a
window, and `cognet --explain ID page.html` says how an element was laid out.
On arm64 Linux, linking is much faster with LLD
(`RUSTFLAGS="-Clink-arg=-fuse-ld=lld"`).

Contributions are under the project's licence, MIT or Apache 2.0.
