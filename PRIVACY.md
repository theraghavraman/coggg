# Privacy

CoGgg collects nothing about you. It has no accounts, no analytics and no
advertising, and it sends nothing to the people who make it.

## What stays on your computer

CoGgg keeps these in its own folder, so it can show them to you again:

- history and bookmarks
- cookies that sites set, what they keep with `localStorage`, IndexedDB,
  `caches` and service workers, and a cache of pages and pictures
- extensions you have added, and what they keep
- your settings, the list of downloads and the tabs you had open
- crash reports: the page's address without the part after `?`, the error and
  the version. They are never sent; attach one to an issue if you want to.

The folder is `~/Library/Application Support/CoGgg` on macOS,
`%APPDATA%\CoGgg` on Windows and `~/.local/share/coggg` on Linux. On macOS
and Linux only your user account can read it. The files are not encrypted.

**Settings > Clear browsing data** removes all of it except bookmarks,
settings, extensions and the files you downloaded. Deleting the folder removes everything.

A **private window** keeps nothing on disk. Files you download in it stay.
Your network and the sites you visit can still see your visits.

## What goes over the network

- **Pages you open**, and the pictures, styles, scripts and fonts they use, are
  asked for from their own servers (Google's, for the many sites that use
  Google Fonts), which see your internet address as with any
  browser. CoGgg names itself and its version, says it prefers English, and
  tells a server which page a request comes from (`Referer`), as other browsers
  do: another site learns only the name of the site you were on, not the page,
  unless that page asks for more or for less. An address you type or a bookmark
  tells nothing. Cookies are sent only to the site of the page you are on;
  third-party cookies are blocked. A page inside a page (`<iframe>`) of another
  site gets none, and what it keeps on your computer is apart from what the same
  site keeps when you open it yourself, so it can't recognise you by it.
- **Searches** go to the search engine chosen in Settings (DuckDuckGo at
  first), and only when you press Enter or pick one. Nothing is sent while you
  type.
- **Checking for updates** asks GitHub for the newest version number, only when
  you press Check now.

- **Extensions** you add may ask servers of their own, as their makers have
  decided. The page Extensions says what each one may do.

Nothing else. In particular, CoGgg does not check addresses against a list of
dangerous sites, because that would mean telling someone what you visit; it
can't warn you about them either.
