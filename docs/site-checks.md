# Checking Cognet on real sites (1.0)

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

- Pages that build their content with **JavaScript** (most web apps, many
  news front pages) show what the HTML holds, which may be little or
  nothing. Cognet does not run scripts.
- **Web fonts** are not downloaded; pages use the bundled fonts.
- `position: fixed` and `sticky` scroll with the page; there is no
  scrolling inside boxes with `overflow: auto`.
- Grid supports column templates and spans; named areas, row templates and
  `grid-row` are ignored (items fill rows in order).
- `:hover` and `:focus` styles never apply.
- Gradients, shadows, transforms, transitions and animations are not drawn.

When a page looks wrong, `cognet --explain ELEMENT_ID ADDRESS` (or Inspect
in the window) shows which rule won each property and how the box was
sized, which is usually enough to see which missing feature is to blame.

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
