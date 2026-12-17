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
machine, Desktop checks its pinned certificate, product, protocol and version. Desktop uploads the bundled Manager
over SSH only for an older version with an idle engine. Listing machines and using a LAN connection do not upgrade it.
The remote worker checks the service, reserves an idle Manager and keeps a backup before replacing the executable.
It tests the original certificate and an authenticated request after startup, and attempts to restore the backup on
failure. Existing settings and device pairings stay in the same folder.

If the machine is busy, finish its work and reconnect. A compatible newer Manager stays in place. For a manually
managed LAN installation or a development build without the reservation route, install the matching Manager on the
host while idle. An unsupported protocol blocks the connection. Do not delete the pairing to fix a version mismatch.

## Maintainer checklist

1. Keep the Desktop, Agent and Manager workspace versions together. Protocol 1 changes must be additive. Keep
   previous clients working on shared machines. A breaking change needs a compatible transition release before
   changing the protocol. Keep data changes readable by the previous Manager for rollback.
2. Before the first release, confirm ownership of the private key matching `keys/release.pub`. If unavailable, use
   `cargo run --locked -p basalt-sign -- keygen /secure/path/release` outside the checkout and commit only the public
   key before distributing Desktop. Back up the private key offline. Changing the public key after release requires
   a bridge signed with the previous key.
3. Protect main, version tags and the GitHub `release` environment. Limit deployments to release tags, require
   review and store the complete unencrypted private key as the environment secret `BASALT_SIGN_KEY`. Never put
   this key in a build job, fork or artifact. Enable both workflows and check all three platforms on main first.
4. Push a stable tag such as `v0.1.0` matching the workspace version on main. The release workflow checks the six
   assets, signs `release.json` and verifies `release.json.minisig` against the embedded public key. A missing or
   mismatched secret fails the job. The release stays a draft until reviewed.
5. Test clean installation and an upgrade on each OS, including a Windows SSH scheduled task. Confirm pairing,
   busy deferral, a failed restart and recovery. Verify the draft manifest locally with
   `cargo run --locked -p basalt-sign -- verify release.json --public keys/release.pub` and compare installer hashes.
   Publish the reviewed draft as the latest stable release. Automatic checks use anonymous downloads and require
   public assets. If an update is faulty, ship a higher patch version with the fix.

Desktop authenticates the manifest with Minisign, then checks the platform, exact package name, byte count and
SHA-256 before handing off to Velopack. Only stable versions newer than the running build are eligible. Forks
distributing their own builds must change both the feed and public key before packaging.
