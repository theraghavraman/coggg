# CoGgg for AI agents

`coggg mcp` runs CoGgg as a [Model Context Protocol](https://modelcontextprotocol.io) server.
An AI agent starts it and talks to it over standard input and output; CoGgg opens pages with
no window, in the same engine as the browser, and keeps one page open between calls.

## Adding it to an agent

Most agents take a command to start. Give the full path of the `coggg` program and the word
`mcp`.

Claude Code:

```
claude mcp add coggg -- /path/to/coggg mcp
```

Claude Desktop, and other agents that read a JSON file of servers:

```json
{
  "mcpServers": {
    "coggg": {
      "command": "/path/to/coggg",
      "args": ["mcp"]
    }
  }
}
```

On macOS the program is inside the app: `/Applications/CoGgg.app/Contents/MacOS/coggg`.

Options, after `mcp`:

| Option | What it does |
| --- | --- |
| `--profile DIR` | Keep cookies, history and the cache in this folder. Without it nothing is kept. |
| `--size WxH` | The size of the window pages are laid out in (1280x800 unless set). |
| `--no-js` | Don't run the pages' JavaScript. |
| `--download-dir DIR` | Save downloads here. Without it nothing is saved. |
| `--one-process` | Make connections in CoGgg's own process, not in a process of their own. |

## The tools

| Tool | What it does |
| --- | --- |
| `navigate` | Open an address, a file path, or words to search for. |
| `back`, `forward`, `reload` | Move in the page's history, or load it again. |
| `snapshot` | The page's parts as an outline, each with a reference such as `e12`. |
| `markdown` | The page's text as Markdown. |
| `links` | The links the page shows, as full addresses. |
| `click` | Click a part (`ref` or `selector`; `double` to click twice). |
| `hover` | Move the mouse over a part. |
| `type` | Type into a field (`ref` sets its text; `selector` clicks it and types; `submit` presses Enter). |
| `press_key` | Press Enter, Tab, Shift+Tab, Space, Escape, the arrows, Backspace, Delete, Home or End. |
| `scroll` | Scroll by a number of pixels. |
| `wait` | Let the page's timers run (1000 ms unless set). |
| `resize` | Change the window's size. |
| `screenshot` | A PNG of the page (`whole_window` for the browser's bar too). |
| `pdf` | Save the page as a PDF and give its path. |
| `evaluate` | Run JavaScript on the page and give back its value, as JSON when it isn't text. |
| `console` | What the page's scripts wrote to the console, and their errors. |
| `scrape` | Read up to 100 pages at once, each in a browser of its own (4 at a time unless `at_once` says otherwise, at most 8). The open page doesn't change. |

A snapshot looks like this:

```
- document "Sign in"
  - main [ref=e15]
    - heading "Sign in" [ref=e16] [level=1]
    - textbox "Email" [ref=e20] value="" placeholder="you@example.com"
    - checkbox "Keep me signed in" [ref=e24] [unchecked]
    - button "Continue" [ref=e27]
```

It is read from the page's accessibility tree, as a screen reader reads it: what is hidden is
left out, a password reads as dots, and pages in frames are read too. References can change when
the page does, so take a new snapshot after acting.

## Reading many pages without an agent

`coggg scrape ADDRESS...` reads pages at once and prints each as a line of JSON, in the order
given:

```
coggg scrape --read markdown --at-once 4 https://example.com/a https://example.com/b
```

```json
{"asked":"https://example.com/a","url":"https://example.com/a","title":"A","ok":true,"text":"# A\n..."}
```

`--read` is `markdown` (unless set), `links` or `snapshot`; `--wait MS` gives each page that much
of its time after it loads; `--profile DIR` keeps cookies between runs. A page that could not be
opened has `"ok":false` and an `"error"`.

## Trackers

CoGgg blocks trackers of other sites for agents as it does in the window, unless Settings say
otherwise (with `--profile`, the settings of that profile count).
