# Pairing

A device pairs once and then holds a device token for one Manager, plus that Manager's pinned certificate fingerprint.

## Over SSH or on the same machine (no code)

A process that can read the Manager's data folder runs `basalt-manager pair --direct --name NAME`. It asks the running
Manager over loopback with the owner secret in `owner.token` (mode 600) and prints one JSON line:

```json
{"token": "...", "device": "d_...", "fingerprint": "<sha256 hex of the cert DER>", "port": 7443, "name": "forge"}
```

The app runs it inside the SSH session it already trusts (remote) or as a child process (local mode). In local mode, if the keychain refuses the token, the app revokes the new device and reports the error, so no unused pairing stays on the Manager.

When the Manager refuses a token (401), because the device was revoked there, the app deletes the token and offers to pair again.

## With a short code (LAN)

`basalt-manager pair` on the box prints the code that is open, and makes a new one when none is. It prints a code of 9 characters from `23456789ABCDEFGHJKLMNPQRSTUVWXYZ`, shown as
`KX4 9TM R2Q`, and the certificate fingerprint. A code expires after 10 minutes, works once and dies after 5 attempts.
The app normalizes what the user types: upper case, spaces, dots and dashes dropped.

SPAKE2 on ristretto255 (RFC 9496), all points 32-byte encodings, all scalars 32-byte little-endian:

- `M = from_uniform_bytes(SHA-512("basalt-pair-v1 M"))`, `N = from_uniform_bytes(SHA-512("basalt-pair-v1 N"))`
- `w = scalar_mod_l(SHA-512("basalt-pair-v1 w" || code))` (64-byte wide reduction), `code` the normalized ASCII
- App: random scalar `x`, `X = x·G + w·M`, sends `POST /m/v1/pair/start {X: base64url, name}`
- Manager: random scalar `y`, `Y = y·G + w·N`, `K = y·(X − w·M)`
- App: `K = x·(Y − w·N)`
- `Ke = SHA-512("basalt-pair-v1 key" || X || Y || K || w)[0..32]`
- Manager answers `{session, Y, confirm}` with `confirm = HMAC-SHA256(Ke, "server" || fp)` where `fp` is the 32 raw
  bytes of its own certificate fingerprint.
- The app checks `confirm` with the fingerprint of the certificate it actually saw on this TLS connection. A mismatch
  means a wrong code or someone in the middle: it stops.
- App: `POST /m/v1/pair/finish {session, confirm: HMAC-SHA256(Ke, "client" || fp)}`; the Manager checks it with its
  own fingerprint and answers `{token, device}`. The app pins `fp` and stores the token in the OS keychain (Keychain, Credential Manager or the Linux Secret Service). Where Linux has no Secret Service, the token goes to `device-tokens.json` in the app's data folder, readable only by the user.

A guess costs one attempt online; the transcript gives nothing to guess against offline. Both confirmations bind the
certificate, so a relay with its own certificate fails.

## Test vector

`manager/src/pair/vector.json` holds fixed `code`, `x`, `y`, `fp` and the expected `X`, `Y`, `K`, `Ke` and both
confirmations. The Manager's tests and the app's tests check their implementation against it.
