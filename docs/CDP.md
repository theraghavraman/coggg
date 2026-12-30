# Driving CoGgg with Puppeteer and Playwright

`coggg cdp` speaks the Chrome DevTools Protocol, so programs made to drive Chrome can drive
CoGgg. It listens on port 9222 of this computer (only of this computer) unless `--port` says
otherwise, and answers `/json/version` and `/json/list` as Chrome does. Pages have no window;
each is CoGgg's own engine and its own script engine, shown without the toolbar.

```
coggg cdp --port 9222
```

Puppeteer:

```js
import puppeteer from 'puppeteer-core';
const browser = await puppeteer.connect({ browserURL: 'http://127.0.0.1:9222' });
const page = await browser.newPage();
await page.goto('https://example.com');
console.log(await page.title());
```

Puppeteer can also start CoGgg itself, as it starts Chrome:

```js
const browser = await puppeteer.launch({ executablePath: '/path/to/coggg' });
```

Playwright connects to a running CoGgg:

```js
import { chromium } from 'playwright-core';
const browser = await chromium.connectOverCDP('http://127.0.0.1:9222');
const page = browser.contexts()[0].pages()[0];
```

(`chromium.launch` talks to Chrome over a pipe, which CoGgg doesn't have; start `coggg cdp`
and use `connectOverCDP`.)

Options, after `cdp`: `--port N` (0 picks a free one; the port is printed as
`DevTools listening on ws://...`), `--profile DIR` to keep cookies and history, `--no-js`,
`--one-process`, and `--remote-allow-origins=ORIGINS`. Without that last one, a web page may not
open the protocol's socket: only programs can.

## What works

Tried with puppeteer-core 26.3 and playwright-core 1.66:

- Pages: open, close, several at once, go to an address, back, forward, reload, wait for a
  navigation, wait for the load.
- Script: `evaluate` with values or with objects kept by id, async functions and promises,
  errors with their message, `$`, `$$`, `$eval`, `waitForSelector`, `exposeFunction`.
- Input: clicks (`page.click`, `ElementHandle.click`, locators), typing, keys, the wheel.
- The view's size (`setViewport`, `setViewportSize`), screenshots of the view, of an element
  and of the whole page (PNG), PDFs (`page.pdf`, also as a stream).
- Playwright's `fill`, `check`, `getByRole`, `pressSequentially`, `waitForURL`.

## What doesn't, yet

- Network events and interception (`page.on('request')`, `setRequestInterception`, `route`);
  `page.goto` gives no response object in Puppeteer.
- Cookies through the protocol (they work for pages; `page.cookies()` gives none).
- Isolated script worlds: the scripts of Puppeteer and Playwright run in the page's own.
- JPEG and WebP screenshots, file uploads, dialogs, workers, frames as targets of their own,
  tracing and coverage.

Methods CoGgg doesn't have answer `'Method' wasn't found`, as Chrome's do.
