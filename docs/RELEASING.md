# Releasing CoGgg

GitHub Actions (`.github/workflows/build.yml`) builds, tests and packages
CoGgg for Linux, Windows and macOS on every push. Publishing a release
attaches the three builds to it.

## 1. Publish a release

1. Put the new version in `Cargo.toml` and `demo/index.html` (a test checks
   they match) and in `packaging/linux/…metainfo.xml`, and write
   `CHANGELOG.md`. After changing dependencies, run `scripts/licenses.py`.
   If the JavaScript engine has a new version too, publish that first: push it to its
   repository with the tag that `Cargo.toml` names (5.1.0 needs `v0.5.0`), wait until its
   Test workflow has passed on Linux, macOS and Windows, then run
   `cargo update --workspace` here, so that `Cargo.lock` says where it is, and
   `scripts/check-engine.sh`. The Build workflow makes no release with an engine whose
   commit hasn't passed on every system.
2. Push to `main` and wait for the Build workflow to pass.
3. On GitHub: Releases > Draft a new release. Create the tag `v` + the
   version (for example `v2.0.0`), write what changed (CHANGELOG.md has it),
   and publish.
4. The workflow runs again for the tag and attaches, each with a `.sha256`:
   - `CoGgg-VERSION-macos-universal.dmg` and `.zip`
   - `coggg-VERSION-windows-x64-setup.exe` and `coggg-VERSION-windows-x64.zip`
   - `coggg_VERSION_amd64.deb` and `coggg-VERSION-linux-x86_64.tar.gz`

The update check in CoGgg (`coggg://update`) asks the releases of the
repository that built it, so people see the new version once it is published.

## 2. Your app identifier (macOS)

The app is `io.github.theraghavraman.coggg`. To use another reverse-DNS name
you own, add it as `COGGG_BUNDLE_ID` under Settings > Secrets and variables >
Actions > Variables. macOS ties permissions and notarization to it: settle it
before the first signed release and keep it.

## 3. Signing (optional, recommended for a public release)

Without these secrets the builds are unsigned. macOS 15 and later then refuse to
open the app until the user allows it under System Settings > Privacy &
Security > Open Anyway (on macOS 14 and earlier, right-click > Open is enough),
and Windows SmartScreen shows "Windows protected your PC" (More info > Run
anyway). Most people stop there, so sign a release you want others to use. A new
Windows certificate can still show the SmartScreen notice until enough people
have downloaded the program.

Add them under Settings > Secrets and variables > Actions > Secrets.

### macOS (needs an Apple Developer Program membership)

| Secret | What it is |
| --- | --- |
| `MACOS_CERTIFICATE` | Your "Developer ID Application" certificate exported from Keychain Access as a `.p12`, then base64-encoded: `base64 -i cert.p12 \| pbcopy` |
| `MACOS_CERTIFICATE_PASSWORD` | The password you gave the `.p12` |
| `MACOS_SIGN_IDENTITY` | The certificate's name, such as `Developer ID Application: Your Name (TEAMID)` |
| `APPLE_ID` | The Apple ID email of your developer account |
| `APPLE_TEAM_ID` | Your 10-character team ID (developer.apple.com > Membership) |
| `APPLE_APP_PASSWORD` | An app-specific password from appleid.apple.com > Sign-In and Security |

The workflow signs the app with the hardened runtime, sends it to Apple for
notarization, waits for the result, staples the ticket and checks it with
`spctl`. Signing without the three `APPLE_*` secrets gives a signed but not
notarized app, which macOS still warns about.

### Windows (needs a code-signing certificate from a certificate authority)

| Secret | What it is |
| --- | --- |
| `WINDOWS_CERTIFICATE` | The certificate as a `.pfx`, base64-encoded (PowerShell: `[Convert]::ToBase64String([IO.File]::ReadAllBytes("cert.pfx"))`) |
| `WINDOWS_CERTIFICATE_PASSWORD` | The `.pfx` password |

The workflow signs `coggg.exe` and the installer with SHA-256 and a timestamp. Certificates kept on a hardware token or in a cloud signing service
can't be exported as a `.pfx`; those need that provider's own signing step
in place of this one.

## 4. Automatic updates (optional)

A CoGgg built with your update key looks for a new release once a day, gets it,
and uses it at the next start (people can turn that off in the settings). It
takes only what your key has signed, so nobody else can send it a program, not
even with your GitHub account. This key is your own: it costs nothing, and it
is not the certificate of section 3.

1. Make the key once: `coggg --update-key update-key.txt`. It prints the public
   half and writes the private half to that file.
2. Keep the file somewhere safe, with a copy. Whoever has it can send a program
   to everyone who uses CoGgg; if you lose it, no CoGgg out there can take
   another update, and people have to install the next one by hand.
3. Under Settings > Secrets and variables > Actions, add the variable
   `COGGG_UPDATE_KEY` with the public half, and the secret
   `COGGG_UPDATE_SIGNING_KEY` with what is in the file.

From then on the workflow attaches `coggg-update.txt` to each release: the list
of its files, signed. The first release with the key has to be installed by
hand; those after it come by themselves. A CoGgg installed from the `.deb`
isn't replaced: it says that a new version is there.

Sign the macOS app (section 3) before you turn this on: an update of an
unsigned app may have to be allowed again by hand.

## 5. Before you announce it

- Download each installer from the release and use it once on that system:
  install, open, search for something, open the menu, uninstall.
- On GitHub, turn on Settings > Security > Private vulnerability reporting;
  `SECURITY.md` sends people there.
- Run `scripts/site-check.sh` on a Mac to screenshot the sites in
  `docs/sites.txt` and look for pages that break.
- Open `coggg://update` in the new build: it should say you have the
  newest version.
