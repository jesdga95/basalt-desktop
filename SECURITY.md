# Security

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub: open the repository's **Security** tab, choose
**Report a vulnerability** and describe what you found, how to reproduce it and which version it affects.
Please do not open a public issue or pull request for a vulnerability.

Basalt is a hobby project that I work on in my spare time. I read reports when I find the time and cannot promise a
response time or a date for a fix. If you like, I will credit you in the release notes when a fix is released.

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
