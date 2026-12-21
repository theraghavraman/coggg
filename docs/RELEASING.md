# Releasing Cognet

GitHub Actions (`.github/workflows/build.yml`) builds, tests and packages
Cognet for Linux, Windows and macOS on every push. Publishing a release
attaches the three builds to it.

## 1. Publish a release

1. Make sure `version` in `Cargo.toml` and the label in `demo/index.html`
   say the new version (a test checks they match).
2. Push to `main` and wait for the Build workflow to pass.
3. On GitHub: Releases > Draft a new release. Create the tag `v` + the
   version (for example `v2.0.0`), write what changed (CHANGELOG.md has it),
   and publish.
4. The workflow runs again for the tag and attaches
   `cognet-VERSION-linux-x86_64.tar.gz`, `cognet-VERSION-windows-x64.zip` and
   `Cognet-VERSION-macos-universal.zip`, each with a `.sha256` file.

The update check in Cognet (`cognet://update`) asks the releases of the
repository that built it, so people see the new version once it is published.

## 2. Your app identifier (macOS)

Settings > Secrets and variables > Actions > Variables: add
`COGNET_BUNDLE_ID` with a reverse-DNS name you own, such as
`com.yourname.cognet`. macOS ties permissions and notarization to it. Keep it
the same from release to release.

## 3. Signing (optional, recommended for a public release)

Without these secrets the builds are unsigned: macOS asks before the first
launch (right-click > Open) and Windows SmartScreen shows "Windows protected
your PC" (More info > Run anyway). With them, both open normally.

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

The workflow signs `cognet.exe` with SHA-256 and a timestamp before zipping
it. Certificates kept on a hardware token or in a cloud signing service
can't be exported as a `.pfx`; those need that provider's own signing step
in place of this one.

## 4. Before you announce it

- Download each build from the release and open it once on that system.
- Run `scripts/site-check.sh` on a Mac to screenshot the sites in
  `docs/sites.txt` and look for pages that break.
- Open `cognet://update` in the new build: it should say you have the
  newest version.
