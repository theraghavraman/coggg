# Checking Cognet on real sites

`docs/sites.txt` lists 22 sites that between them use the layouts the web
is built from: plain documents, old table and float layouts, modern CSS
with variables, flexbox and grid, forms, and image-heavy news pages.
`scripts/site-check.sh` loads each one in Cognet, takes a screenshot and
writes `site-check/report.html` with all of them on one page.

```sh
cargo build --release
scripts/site-check.sh            # about 5 minutes with a normal connection
open site-check/report.html      # or xdg-open on Linux
```

## What to look for

For each screenshot, compare with the same page in your usual browser:

1. **Main text is readable**: in the right order, not overlapping, not cut
   off at the right edge.
2. **Navigation bars and buttons** sit in a row (inline-blocks, flexbox),
   not stacked one per line.
3. **Columns and card grids** have the right number of columns (grid,
   flexbox, floats, tables).
4. **Images** appear at a sensible size and don't push the text off the
   page.
5. **Forms** (search boxes, buttons) are drawn as controls and can be typed
   into: run `cognet <address>` and try them.

## What is expected not to work yet

- **Web apps**: JavaScript runs, but without modules, `<canvas>`, workers,
  WebSockets or `<iframe>`; pages built entirely by a large script may stay
  empty or be stopped after ten seconds. A page that is empty because it needs
  modules says so in the status bar.
- **Web fonts** are not downloaded; pages use the bundled fonts, and
  characters of icon fonts are left out.
- `position: sticky` scrolls with the page.
- `subgrid`, transitions, animations, and transforms other than
  `translate()`.
- Video and audio.

When a page looks wrong, `cognet --explain ELEMENT_ID ADDRESS` (or Inspect
in the window) shows which rule won each property and how the box was
sized, which is usually enough to see which missing feature is to blame.

## Checked for 2.2

The list above has not been run for 2.2 yet: the machine it was built on
can't reach most websites. Instead, copies of these sites were opened in
Cognet and in Chrome side by side: the Rust Blog, Jekyll, PostCSS, Vue 2,
Bevy, Normalize.css, PyPI (one project page), mdBook, Python's list of PEPs,
Tacit, Underscore, Tufte CSS, and Bootstrap 2.1 and 5.3. Apart from
typefaces, layout, colours and spacing agree closely. Differences seen:

- Vue's header buttons: letters are not spaced apart (`letter-spacing`).
- Bootstrap's dashboard: the empty chart area takes no room (`<canvas>`).
- PEPs: the search box is missing (a JavaScript module makes it).
- Jekyll: the title bar of the quick-start box has no gradient (one drawn as
  an SVG picture). Rust Blog: the name in the logo is in a plain typeface (text
  inside an SVG picture).
- Underscore: the page's content starts a few pixels lower.
- Pages without any style of their own use a sans-serif typeface.

## Speed

`cargo run --release -p cognet-engine --example bench` times each stage on
a generated page with 40,000 nodes and 2,400 style rules (or pass a saved
`.html` file). On the build machine for 1.0:

| Stage | Before the rule index | 1.0 |
|---|---|---|
| Parse | 14 ms | 14 ms |
| Style (cascade) | 720 ms | 220 ms |
| Layout and paint | 120 ms | 130 ms |

The cascade is faster because rules are now indexed by the ID, class or
tag of their last compound selector, so each element is only tested
against rules that could match it, and declarations are grouped by
property once per element instead of searched per property.
