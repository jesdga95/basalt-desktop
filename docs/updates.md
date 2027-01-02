# Updating Basalt

Install the release for your computer from [GitHub Releases](https://github.com/jesdga95/basalt-desktop/releases).
Copy Basalt.app out of the DMG into a writable Applications folder, run Setup on Windows, or make the Linux AppImage
executable and keep it in a writable folder with AppImage support. Source builds and standalone development
packages do not check for releases.

The builds are not code signed for the operating system. On macOS the application is ad-hoc signed and has no Apple
notarization. The Windows installer has no publisher certificate. The Linux AppImage has no signature. Either system
may ask for confirmation or block the first launch. The first-launch steps are in the
[README](../README.md#install), and [Apple's guidance](https://support.apple.com/en-us/102445) covers the Mac prompt.
Basalt never disables operating system security checks.

## What authenticates a release

Each release has `release.json` and `release.json.minisig` next to the installers. The manifest names the product,
the version and, for every installer and update package, its size, SHA-256 and download URL. The signature is a
Minisign Ed25519 signature made with the Basalt Desktop release key. Desktop embeds only the public half, and the
Manager does not fetch Desktop updates.

Desktop reads the feed from the latest published release. It accepts an update only when:

- the signature verifies against the embedded key;
- the product is `basalt-desktop` and the version is stable and newer than the running build;
- exactly one package matches this computer's exact name, kind, OS and architecture, with a valid digest and a size
  of at most 1 GiB;
- the downloaded package has the signed byte count and SHA-256, checked again just before it is applied.

Any other result discards the manifest or package. Nothing is installed, About shows "Check failed" with the
reason, such as "The Desktop update signature is invalid." or "Damaged Desktop update. Check again.", and the
installed version keeps running. Desktop tries again at the next check or when you select **Try again**. A feed with
no published release reads as up to date.

The Managers that Desktop uploads over SSH are not downloaded separately. They ship inside the app, which the
signed update covers, and Desktop checks each against its SHA-256 digest before upload. The machine checks the
uploaded file again before installation. The Manager checks engine releases separately against the engine's own
signed manifest.

## What changes on restart

Desktop checks after launch and every six hours. It downloads a full update in the background. Use Settings → About
to check manually, disable future automatic downloads or restart early. Otherwise the update installs after you quit.
An offline computer can keep running its installed version. If installation repeatedly fails, check that there's
space and write access or reinstall from a verified release. Keep the existing data folders.

The Agent and local Manager launched by Desktop come from the same build. Both start in Desktop's data folder, never
in the installation folder, and on Windows they end with Desktop even when it is killed or crashes, so nothing of the old
version holds the installation folder when the update replaces it. "Restart to update" stops them first, then installs.
Engine versions and models stay in place.
Use Engine → Versions to change the engine separately.

An SSH Manager is a persistent service. Closing Desktop can leave it and its engine running. When connecting to the
machine, Desktop checks its pinned certificate, product, protocol and version, then connects. An older Manager that
speaks the same protocol is updated beside the connection: the sidebar shows "Updating Manager" while the bundled
Manager uploads over SSH and replaces it, and the machine stays usable. If the protocol is older, Desktop waits
for the update and resumes startup automatically. With an engine running, the user can wait or choose
"Stop engine" and confirm. Desktop checks the engine PID again before stopping it. Other busy work
such as downloads only delays the update. Desktop rechecks every 15 seconds and after a confirmed stop.
Listing machines and using a LAN connection do not update the Manager. Desktop refuses an older protocol over LAN.

An update failure, including a failed status check, prevents another attempt for the same machine and Manager
version in this Desktop session. A Manager speaking the same protocol stays usable. An older protocol stays
blocked with the reason. Adding the machine again retries the update.

The remote worker runs as its own transient user unit (or scheduled task on Windows), so a dropped SSH session neither
stops it nor deletes the binary it installs. It checks the service, reserves an idle Manager and keeps a backup before
replacing the executable. It tests the original certificate and an authenticated request after startup, and restores
the backup on failure. A failed restore reports both errors. Existing settings and device pairings stay in the same
folder.

On Windows the Manager task starts at boot and runs as the SSH user whether or not anyone is signed in, with no stored
password (an S4U logon). The upgrade task runs the same way. Installing or updating over SSH needs an administrator
account on that PC: Windows refuses Task Scheduler changes from a standard user's SSH session ("Access is denied" or
"Cannot connect to CIM server"). A Manager installed by an older Desktop keeps its sign-in task until it is reinstalled.

A Manager newer than Desktop stays in place. One speaking a newer protocol blocks the connection until Desktop is
updated. Adding a machine again over SSH keeps a working install, also one whose unit or task the user changed, and
repairs only a missing service or a binary that is missing or does not report its version. A working install is
never replaced there: an older one updates through the checks above. Do not delete the pairing to fix a version
mismatch.

## Verify a download

Releases are not code signed for the operating system, so the manifest signature is the way to check a download.

1. Install the stock Minisign CLI: `brew install minisign` on macOS, `scoop install minisign` on Windows, the
   `minisign` package of the distribution on Linux, or a binary from the
   [Minisign releases](https://github.com/jedisct1/minisign/releases).
2. Download `release.json` and `release.json.minisig` from the release page into one folder and run:

   ```sh
   minisign -Vm release.json -P RWQ0Wwii5evgf1N3THGd7DT5vPSBKIazEBx94y0SuP51yM8cDV6PFURI
   ```

   The key is the one in [`keys/release.pub`](../keys/release.pub), and `-p keys/release.pub` works too. A good file
   prints `Signature and comment signature verified`. Any other output, such as `Signature verification failed` or a
   different key ID, means the manifest is not genuine: discard it.
3. Find the installer's entry in `release.json` and compare its `sha256` with the one computed on the downloaded file:

   ```sh
   sha256sum Basalt-linux-x64.AppImage          # Linux
   shasum -a 256 Basalt-macos-arm64.dmg         # macOS
   Get-FileHash Basalt-windows-x64-Setup.exe    # Windows PowerShell (or -arm64-Setup.exe)
   ```

   The two values must be identical. `basalt-sign verify` from the repository does the same signature check for
   maintainers.

## Maintainer checklist

1. Keep the Desktop, Agent and Manager workspace versions together. A protocol bump is allowed: Desktop updates
   older Managers in place. Keep the update contract in docs/protocol.md stable across protocols, and keep data
   changes readable by the previous Manager for rollback.
2. `keys/release.pub` is the Basalt Desktop release key (Minisign key ID 7FE0EBE5A2085B34). Its private half lives
   only in the repository secret `BASALT_SIGN_KEY`, which the release job passes to `basalt-sign` as
   `BASALT_DESKTOP_SIGN_KEY`, and an offline backup. An installed Desktop
   trusts only the key it shipped with, so changing the key needs a release signed with the old key that carries the
   new one.
3. Protect main, version tags and the GitHub `release` environment. Limit deployments to release tags, require
   review, and store the complete unencrypted private key as the secret `BASALT_SIGN_KEY`. Never put
   this key in a build job, fork or artifact. Enable both workflows and check every platform on main first.
4. Push a stable tag `vX.Y.Z` that points at a commit on main and matches the version of all three workspace
   packages. The release workflow runs the CI builds, then checks that the four installers and four full update
   packages are present and nothing else. It builds `release.json`, signs it and verifies `release.json.minisig`
   against `keys/release.pub`. A missing or mismatched secret fails the job. The release is created as a draft with
   the eight files, `release.json` and `release.json.minisig`.
5. Test clean installation and an upgrade on each OS, including a Windows SSH scheduled task. Confirm pairing,
   busy deferral, a failed restart and recovery. Verify the draft manifest locally with
   `cargo run --locked -p basalt-sign -- verify release.json --public keys/release.pub` and compare installer hashes.
   Publish the reviewed draft as the latest stable release. Automatic checks use anonymous downloads and require
   public assets; while the feed has no published release, About reads up to date. If an update is faulty, ship a
   higher patch version with the fix.

Forks distributing their own builds must change both the feed and public key before packaging.
