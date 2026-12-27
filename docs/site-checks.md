# Checking CoGgg on real sites

`docs/sites.txt` lists 21 sites that between them use the layouts the web
is built from: plain documents, old table and float layouts, modern CSS
with variables, flexbox and grid, forms, and image-heavy news pages.
`scripts/site-check.sh` loads each one in CoGgg, takes a screenshot and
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
   into: run `coggg <address>` and try them.

## What is expected not to work yet

- Video calls, and some films (see the README).
- Pages built entirely by a very large script may be stopped after ten
  seconds. A page that is empty because its script failed says so in the
  status bar.

When a page looks wrong, `coggg --explain ELEMENT_ID ADDRESS` (or Inspect
in the window) shows which rule won each property and how the box was
sized, which is usually enough to see which missing feature is to blame.

## Checked for 4.3

On a machine that can't reach these sites, Chrome or a graphics card. 3D scenes, some 35
fixed ones and 900 made at random, were drawn by CoGgg and by Mesa's driver that
draws with the processor; 99% of the random ones are the same, and the others have
lines in them. Numbers and dates in many languages were compared with Node 22:
96% or more of most kinds are the same.
The demo pages look the same as with 4.2, pixel for pixel, the four editors work, and
54 of the 55 pages that try to hang or crash a browser came back; `css-animations` was
left out, as before.

**Still to do:** this list of sites, a real graphics card on each system, and the
official tests for `Intl` and `Temporal` (`cargo run --release --bin test262` in
CoGgg JS runs them now).

## Checked for 4.2

On a machine that can't reach these sites, or Chrome. 12,000 random layouts were
compared with Taffy, a layout library that is tested against Chrome. Of the simple
ones, blocks match in 99.6%, flexible boxes in 89%, grids in 90%, and all of them in
each other in 94%; with every property at once 74%, 62%, 63% and 68%. Most of
what is left was looked at, and is where Taffy strays from the standard. 2,800 random
pages with random changes came out the same as when all is done again. The demo pages
look the same as with 4.1, pixel for pixel. The four editors work, and 54 of the 55
pages that try to hang or crash a browser came back; `css-animations` was left out,
as before. **Still to do:** this list of sites, and the public web tests for sizes,
flexible boxes, grids, text and CSSOM View; the plan asks for 70% of the files in each.

## Checked for 4.1

On a machine that can't reach these sites. ProseMirror 1.45, Quill 2.0.3,
Lexical 0.54 and Trix 2.1 were used from the first letter to the last undo:
typing, marking, bold, lists, Enter, Backspace, Hindi by an input method,
copy, paste and undo (`crates/coggg-shell/tests/editors.rs`;
`scripts/get-editors.sh` fetches them). CoGgg's own editing went through 1,600
rounds of random edits, each undone and redone to the letter. All tests pass
in both modes, and the parser gives the right tree for 1,677 of the 1,700
public tests that apply. **Still to do:** this list of sites, and on those with an
editor (mail, documents, forums) writing something in it.

The demo pages look the same as with 4.0, pixel for pixel, but for
`malformed.html`, which is now repaired the way the standard says. Small
changes, scrolling and whole pages take as long as with 4.0. Of the 55 pages
that try to hang or crash a browser 54 came back; `css-animations` was left out,
as it has run on since 3.8.

## Checked for 4.0

On a machine that can't reach these sites. All tests, and thousands of random
pages with random changes, in the mode that compares each quick result with one
from the start; pages from a server that sends them bit by bit, in one
process and in a room. **Still to do:** this list of sites, best with
`COGGG_CHECK_QUICK=1` once and without it once.

The demo pages look the same as with 3.9.0 but for some letters that sit one pixel
further on (positions that end in a half are rounded the same way everywhere
now). Of the 55 pages that try to hang or crash a browser 54 came back in
the same time as with 3.9.0; `css-animations` still runs on.

## Checked for 3.9

On a machine that can't reach these sites. Wide tables and code boxes, copy
buttons, paste, `srcset`, `<picture>`, AVIF, policies, `integrity` and
`Strict-Transport-Security` were gone through with pages made for it, in one
process and in rooms. They are tests now
(`crates/coggg-shell/tests/ordinary_pages.rs`, `rooms.rs`,
`crates/coggg-browser/tests/https_only.rs`). **Still to do:** this list of
sites, and in each one its copy buttons and what is wider than the window.

The demo pages look the same as with 3.8.0, pixel for pixel, and a page of
4,000 rows lays out no slower. Of the 55 pages that try to hang or crash a
browser 54 came back; `css-animations`, 20,000 animations at once, runs on past
its minute, as it did with 3.8.0.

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
and in CoGgg with the same steps.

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
same answers as in Chrome. They are tests now (`crates/coggg-shell/tests/elements.rs`).

**Python** 3.14 through Pyodide starts in about 20 seconds (2 in Chrome) and
then gives the right answers.

**Places.** 750 pages of nested boxes with random margins, padding and borders
were laid out in both: 98 % are the same to the pixel. With floats among them
it is 66 %; what is left is mostly floats in the middle of a line that don't
fit beside it.

## Checked for 2.3

The list above has not been run for 2.3 yet: the machine it was built on
can't reach most websites. Instead, copies of these sites were opened in
CoGgg and in Chrome side by side: the Rust Blog, Jekyll, PostCSS, Vue 2,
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
themselves in ways CoGgg doesn't follow yet. In 23 of
them a longer list was gone through in CoGgg and in Chrome: add three, tick
one, change one with a double click, show active and completed ones, clear,
delete with the button that shows under the mouse, tick all, Back, Reload.
React (three versions), Vue, Svelte, Angular, Preact, jQuery, Backbone,
Mithril, Knockout, CanJS, Closure and plain JavaScript gave the same at every
step. Riot and Dojo differed in how a changed text is taken over.

**The language.** About 320 small programs gave the same results as in Node,
apart from `RegExp.$1` and the text of functions made with `new Function`.

## Speed

`cargo run --release -p coggg-engine --example bench` times each stage on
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
