# Security

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub: open the repository's **Security** tab, choose
**Report a vulnerability** and describe what you found, how to reproduce it and which version it affects.
Please do not open a public issue or pull request for a vulnerability.

I read every report and answer as soon as I can. Once a fix is released I credit the reporter in the release notes,
unless you prefer to stay unnamed.

## What counts

- Pairing and authentication between Basalt Desktop and a Basalt Manager (SPAKE2 pairing, the pinned certificate,
  device tokens).
- The SSH install and the Manager update path.
- Update signing: the Minisign check of `release.json`, the package hashes, and the public key in `keys/release.pub`.
  A signing problem is the most serious kind, so say so in the subject.
- The Manager's network exposure (it binds loopback unless LAN is turned on) and the agent's approval cards for
  edits and commands.

Problems in the Basalt engine itself belong in the [engine repository](https://github.com/jesdga95/basalt).

## Supported versions

Only the latest release gets fixes.
