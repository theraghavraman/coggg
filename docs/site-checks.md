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

- **Web apps**: JavaScript and its modules run, but without `<canvas>`,
  workers, WebSockets, IndexedDB, shadow trees or `<iframe>`; pages built
  entirely by a very large script may be stopped after ten seconds. A page that is empty
  because its script failed says so in the status bar.
- Container queries, `subgrid`, transitions, animations, and transforms other than
  `translate()`.
- Video and audio.

When a page looks wrong, `cognet --explain ELEMENT_ID ADDRESS` (or Inspect
in the window) shows which rule won each property and how the box was
sized, which is usually enough to see which missing feature is to blame.

## Checked for 3.1

Only the engine changed, so it was the engine that was tested: the official
JavaScript suite with machine code made at once, on x86-64 and in an emulator
on ARM, with the same result as without (82,129 right, 1 wrong); some 4,000
random programs against Node and against the interpreter; Octane and the
engine's own tests also on Windows, under Wine. Then once more the 13
frameworks and the 45 to-do apps below, with the same results as for 3.0, and 54
pages that try to hang or crash a browser. Nothing ran on a real Mac.

Pages open as fast as with 3.0: opening a page runs most code once or twice,
which is too seldom for machine code.

## Checked for 3.0

The JavaScript engine is new, so the scripts were looked at most. All of this
was done on a machine that can't reach most websites, in Chrome 159
and in Cognet with the same steps.

**The same small app in 13 frameworks**, each in the version current in
December 2026: React 19.3, Vue 3.5 (built, and compiled in the page), Svelte
5.63, Solid 2.0, Preact 11.3, Angular 22.3, Lit 3.3, Mithril 2.3, Alpine 3.17,
petite-vue 0.4, Stimulus 3.2 and htmx 2.0. It counts, keeps a list that is
typed into and deleted from, shows and hides a part and loads data. At each of
eight points all of them showed the same text as in Chrome.

**Sites made by the big builders**: Next.js 16.5 (server components, actions,
transitions, links), Nuxt, SvelteKit and Astro with React, Svelte and Vue parts
and its client router. Made on the server, brought to life in the page, then
gone through by its links and Back: the same as in Chrome at every step.

**TodoMVC**: 30 of 45, as in 2.3; most of the others lack their files.

**Elements and their functions**: about 180 questions about fields, forms,
tables, ranges, style sheets, dialogs, popovers, events and `innerText` have the
same answers as in Chrome. They are tests now (`crates/cognet-shell/tests/elements.rs`).

**Python** 3.14 through Pyodide starts in about 20 seconds (2 in Chrome) and
then gives the right answers.

**Places.** 750 pages of nested boxes with random margins, padding and borders
were laid out in both: 98 % are the same to the pixel. With floats among them
it is 66 %; what is left is mostly floats in the middle of a line that don't
fit beside it.

## Checked for 2.3

The list above has not been run for 2.3 yet: the machine it was built on
can't reach most websites. Instead, copies of these sites were opened in
Cognet and in Chrome side by side: the Rust Blog, Jekyll, PostCSS, Vue 2,
Bevy, Normalize.css, PyPI (one project page), mdBook, Python's list of PEPs,
Tacit, Underscore, Tufte CSS, water.css, al-folio, and Bootstrap 2.1, 5.3 and
6.0. Layout, colours, spacing and, with web fonts, line breaks agree closely.
Differences seen:

- Bootstrap 6: the coloured background at the top is missing, and the bar with
  the links takes two lines.
- Bootstrap's dashboard: the empty chart area takes no room (`<canvas>`).
- Jekyll: the title bar of the quick-start box has no gradient (one drawn as
  an SVG picture). Text inside SVG pictures is in a plain typeface.
- Pages without any style of their own use a sans-serif typeface.

**Frameworks.** The TodoMVC project has the same to-do app written with many
frameworks. In each one that comes with all its files, a to-do was added by
clicking and typing: 30 of 32 work. The two others, GWT and Enyo, load
themselves in ways Cognet doesn't follow yet. In 23 of
them a longer list was gone through in Cognet and in Chrome: add three, tick
one, change one with a double click, show active and completed ones, clear,
delete with the button that shows under the mouse, tick all, Back, Reload.
React (three versions), Vue, Svelte, Angular, Preact, jQuery, Backbone,
Mithril, Knockout, CanJS, Closure and plain JavaScript gave the same at every
step. Riot and Dojo differed in how a changed text is taken over.

**The language.** About 320 small programs gave the same results as in Node,
apart from `RegExp.$1` and the text of functions made with `new Function`.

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
