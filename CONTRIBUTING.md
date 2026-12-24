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
| `crates/coggg-gl` | WebGL: the compiler for shaders, and the rasterizer |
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

When it has a new version, change the tag in `Cargo.toml` and run
`cargo update -p coggg-js`.

## Before you open a pull request

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
scripts/licenses.py        # after changing dependencies
```

`coggg --screenshot out.png --size 1280x900 page.html` draws a page without a
window, and `coggg --explain ID page.html` says how an element was laid out.
On arm64 Linux, linking is much faster with LLD
(`RUSTFLAGS="-Clink-arg=-fuse-ld=lld"`).

Contributions are under the project's licence, MIT or Apache 2.0.
