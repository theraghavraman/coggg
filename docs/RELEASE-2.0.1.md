# Cognet 2.0.1: what was wrong, what changed, how it was checked

Source of record: the uploaded `cognet-main.zip` (Cargo.toml said 2.0.0;
README, CHANGELOG and docs read as reference). Built and tested on Ubuntu
24.04.5 LTS, x86-64, natively (not emulated), with Rust 1.97.0. No GitHub
access, no live sites: GitHub and The Guardian were not reachable from the
build machine, so every result below comes from local fixtures.

## 1. Rendering

**Reproduction.** `fixtures/rendering/repo-page.html` uses ordinary
modern-CSS patterns (no real site's markup): session notices marked
`hidden`, components styled inside `@layer`, a file list inside
`@supports`, a site menu collapsed with an `em` breakpoint and a range
query. 2.0.0 drew all three notices, stacked the nine menu links down the
header (most of a narrow window), drew the repository tabs as a bulleted
list and lost the file grid. `print-sheet.html` showed a blank page because
a `media="print"` sheet applied on screen.

**Causes confirmed in the engine.**
1. The user-agent sheet had no `[hidden] { display: none }` rule.
2. `@layer` blocks were skipped with everything inside them.
3. `@supports` blocks were skipped too.
4. Media queries only understood `px` `min-width`/`max-width`: `em`/`rem`,
   range syntax and `not` never matched.
5. The `media` attribute of `<link>`/`<style>` was ignored; alternate and
   disabled sheets were applied.

**Changes.** All in the shared cascade (`css/mod.rs`, `style/mod.rs`,
`ua.css`), no site-specific selectors: the HTML-standard `[hidden]` rule;
cascade layers with CSS Cascade 5 precedence (unlayered > later > earlier,
reversed for `!important`, nested layers below their parent) and the layer
shown in the inspector; `@supports` evaluation; `em`/`rem`, range, `not`
and desktop-answered features in media queries; `media` attributes.

**Verification.** 12 tests in `cognet-engine/tests/modern_cascade.rs`;
`media_queries.rs` updated where it asserted the old limits. Before/after
screenshots of the same fixture at the same viewport (1280x800 and
600x800). This is a local reproduction: whether the live repository page
now looks right still needs a check on a machine that can reach it.

## 2. Slow pages

**Measurement** (local server `fixtures/network/slow-server.py`, which logs
every request with timestamps; `cognet --timing` reports each stage):

| Fixture | 2.0.0 | 2.0.1 |
|---|---|---|
| News page, 4 sheets + 24 scripts, 4 slow third-party files | 20.2 s | 8.2 s |
| Same, JavaScript off | 20.1 s | 8.1 s |
| Same plus one sheet and one script that never answer | 81.3 s | 12.2 s |
| Same, JavaScript off | 81.9 s | 12.1 s |
| Redirect to the news page | 20.1 s | 8.2 s |
| 200 KB page trickling in over 45 s | error at 30 s | loads at 45 s |
| Server never answers | 30 s, generic message | 30 s, specific message |

Parsing (0-2 ms), style (1-2 ms), layout (about 60 ms) and painting (3 ms)
were never the problem. The time went to:
1. Style sheets and scripts fetched one after another, each allowed 30 s.
2. Scripts fetched even with JavaScript off.
3. A 30 s cap on the whole response (ureq's overall timeout, which also
   overrode the idle timeout), so a large page still arriving was cut off
   and reported as "could not connect".

**Changes.** Up to six style sheets and scripts at once; the page is shown
after at most 8 s without the ones still loading, with a status-bar note
(Reload retries; late files land in the cache). Scripts are not downloaded
with JavaScript off. Timeouts are 30 s of silence (2 min at most for a page
that keeps arriving, 30 s for a sheet, script or image); downloads are no
longer cut at 30 s. Error pages say whether the server never answered,
stopped after N KB or was still sending at the limit, and that it was a
network delay; the page shown when Cognet fails while building a page says
the problem is Cognet's. The window already loaded off the main thread and
Esc already stopped a load; both still work.

**Verification.** 7 tests in `cognet-browser/tests/slow_pages.rs` (stalled
sheet, parallel fetch, scripts off, no answer, stops midway, crash vs delay
wording, address redaction). Window screenshots 10 s into the stalled load.
Live tests against The Guardian were not possible here.

## 3. Packaging

See the per-platform verdict in the walkthrough PDF. Linux was built,
packaged, unpacked and smoke-tested (`scripts/smoke-test.sh`). Windows and
macOS could not be built here; exact commands are below.

**Windows (on Windows, Rust 1.97.0 MSVC):**

    cargo build --release
    signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 /a target\release\cognet.exe
    signtool verify /pa /v target\release\cognet.exe

then zip `cognet.exe`, README.md and the licences as
`cognet-2.0.1-windows-x64.zip`, unzip it elsewhere and run
`signtool verify /pa /v` on the unzipped exe. `/a` picks the code-signing
certificate already in your certificate store, so no password goes on the
command line. A valid signature does not by itself stop SmartScreen
warnings; reputation builds with downloads (or comes at once with an EV
certificate).

**macOS (on a Mac with Xcode command-line tools, Rust 1.97.0 with
`aarch64-apple-darwin` and `x86_64-apple-darwin`):**

    cargo build --release --target aarch64-apple-darwin
    cargo build --release --target x86_64-apple-darwin
    mkdir -p target/release
    lipo -create -output target/release/cognet target/aarch64-apple-darwin/release/cognet target/x86_64-apple-darwin/release/cognet
    COGNET_REQUIRE_UNIVERSAL=1 COGNET_BUNDLE_ID=com.yourname.cognet \
      COGNET_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" scripts/package-macos.sh
    (cd dist && ditto -c -k --keepParent Cognet.app Cognet-2.0.1-macos-universal.zip)
    xcrun notarytool submit dist/Cognet-2.0.1-macos-universal.zip --keychain-profile cognet-notary --wait
    xcrun stapler staple dist/Cognet.app
    rm dist/Cognet-2.0.1-macos-universal.zip
    (cd dist && ditto -c -k --keepParent Cognet.app Cognet-2.0.1-macos-universal.zip)
    scripts/verify-macos.sh dist/Cognet-2.0.1-macos-universal.zip

`--keychain-profile` uses credentials stored once with
`xcrun notarytool store-credentials`, so no password is typed into the
command.
