# Changelog

## 2.0.0-beta.1

Beta: the first release meant for people outside development to try.

- Crash safety: an engine bug stops one page, shows "Cognet stopped this page",
  and saves a short report (address without query, error, version) to the
  profile's `crash-reports` folder. Other tabs keep working.
- Downloads to the Downloads folder (`--download-dir`, `COGNET_DOWNLOAD_DIR`),
  safe file names, no overwriting, no half files, `cognet://downloads`.
- Images opened directly are shown on their own page.
- `:hover`, `:active`, `:focus`, `:focus-visible`, `:focus-within`, `:target`.
- `::before` / `::after` with `content` (strings, `attr()`, quotes).
- `linear-gradient()`, `radial-gradient()` and `repeating-` forms.
- `box-shadow` (outer, inset, blur, spread, several layers).
- `opacity`, `visibility`, `text-transform`.
- `position: fixed` stays in the window while scrolling.
- New demo: `cognet://demo/effects.html`.

## 1.0.1 and earlier

See the "New in …" sections of README.md.
