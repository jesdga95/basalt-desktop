# Updating Basalt

Install the release for your computer from [GitHub Releases](https://github.com/jesdga95/basalt-desktop/releases).
Copy Basalt.app out of the DMG into a writable Applications folder, run Setup on Windows, or make the Linux AppImage
executable and keep it in a writable folder with AppImage support. Source builds and standalone development
packages do not check for releases.

On macOS the application is ad-hoc signed and has no Apple notarization. The Windows installer has no publisher
certificate. Either system may ask for confirmation or block the first launch. Check the source and signature of the
download and follow your organization's policy. See [Apple's guidance](https://support.apple.com/en-us/102445).
Basalt never disables operating system security checks.

## What changes on restart

Desktop checks after launch and every six hours. It downloads a full update in the background. Use Settings → About
to check manually, disable future automatic downloads or restart early. Otherwise the update installs after you quit.
An offline computer can keep running its installed version. If installation repeatedly fails, check that there's
space and write access or reinstall from a verified release. Keep the existing data folders.

The Agent and local Manager launched by Desktop come from the same build. Engine versions and models stay in place.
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

## Maintainer checklist

1. Keep the Desktop, Agent and Manager workspace versions together. A protocol bump is allowed: Desktop updates
   older Managers in place. Keep the update contract in docs/protocol.md stable across protocols, and keep data
   changes readable by the previous Manager for rollback.
2. `keys/release.pub` is the Basalt Desktop release key (Minisign key ID 7FE0EBE5A2085B34). Its private half lives
   only in the `release` environment secret `BASALT_DESKTOP_SIGN_KEY` and an offline backup. Changing the public key after
   release requires a bridge signed with the previous key.
3. Protect main, version tags and the GitHub `release` environment. Limit deployments to release tags, require
   review and store the complete unencrypted private key as the environment secret `BASALT_DESKTOP_SIGN_KEY`. Never put
   this key in a build job, fork or artifact. Enable both workflows and check all three platforms on main first.
4. Push a stable tag such as `v0.1.0` matching the workspace version on main. The release workflow checks the six
   assets, signs `release.json` and verifies `release.json.minisig` against the embedded public key. A missing or
   mismatched secret fails the job. The release stays a draft until reviewed.
5. Test clean installation and an upgrade on each OS, including a Windows SSH scheduled task. Confirm pairing,
   busy deferral, a failed restart and recovery. Verify the draft manifest locally with
   `cargo run --locked -p basalt-sign -- verify release.json --public keys/release.pub` and compare installer hashes.
   Publish the reviewed draft as the latest stable release. Automatic checks use anonymous downloads and require
   public assets; while the feed has no published release, About reads up to date. If an update is faulty, ship a
   higher patch version with the fix.

Desktop authenticates the manifest with Minisign, then checks the platform, exact package name, byte count and
SHA-256 before handing off to Velopack. Only stable versions newer than the running build are eligible. Forks
distributing their own builds must change both the feed and public key before packaging.
