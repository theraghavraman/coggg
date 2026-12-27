# Privacy

CoGgg collects nothing about you. It has no accounts, no analytics and no
advertising, and it sends nothing to the people who make it.

## What stays on your computer

CoGgg keeps these in its own folder, so it can show them to you again:

- history and bookmarks
- passkeys you have made, and cookies that sites set, both encrypted
- what sites keep with `localStorage`, IndexedDB,
  `caches` and service workers, and a cache of pages and pictures
- which sites asked to be reached only by `https`
- extensions you have added, and what they keep
- your settings, the list of downloads and the tabs you had open
- crash reports: the page's address without the part after `?`, the error and
  the version. They are never sent; attach one to an issue if you want to.

The folder is `~/Library/Application Support/CoGgg` on macOS,
`%APPDATA%\CoGgg` on Windows and `~/.local/share/coggg` on Linux. On macOS
and Linux only your user account can read it. Cookies and passkeys are
encrypted; the other files are not.

**Settings > Clear browsing data** removes all of it except bookmarks, passkeys,
settings, extensions and the files you downloaded. Deleting the folder removes everything.

A **private window** keeps nothing on disk. Files you download in it stay.
Your network and the sites you visit can still see your visits.

## What goes over the network

- **Pages you open**, and the pictures, styles, scripts, fonts, films and
  sounds they use, are asked for from their own servers (Google's, for the many sites that use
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
- **Checking for updates** asks GitHub for the newest version number when you press
  Check now. A build that updates itself (`coggg://update` says so) also asks once a day,
  and downloads the new version from GitHub. The request says nothing about you
  but your internet address and CoGgg's version; the settings turn it off.
- **A list of dangerous sites**, if you have chosen one in the settings, is fetched
  whole, once a day, from the address you gave. There is none at first.

- **Films** are unpacked by the decoders of your system on your computer;
  nothing about them is sent to anyone but the site they come from.

- **Files you upload** go only to the site whose form you send, or whose
  page you dropped them on or chose them for, and only the files you chose.
  The site learns their names, not where they are on your computer.

- **Printing** makes a PDF on your computer; nothing about it is sent. The
  system's PDF viewer prints it. Before it is printed, the PDF is kept in a
  folder of your system's temporary files (`coggg-printing`).

- **Calls**: a site you allow hears your microphone while the toolbar says **Mic is on**. What you
  say goes, encrypted, to whoever the site connects you with: straight to their computer,
  which then sees your internet address, or through a server the site names. CoGgg records
  nothing. A page can make such a connection without the microphone too, and learn
  your internet address by it, which it sees anyway; behind a proxy it isn't told.

- **Screen readers** on your computer are told what the window shows while
  they ask, as other programs tell them; nothing goes over the network.

- **Extensions** you add may ask servers of their own, as their makers have
  decided. The page Extensions says what each one may do.

Nothing else. In particular, the warnings about dangerous sites are worked out on
your computer: nobody is told what you visit.
