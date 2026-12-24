# Winshot Security Policy

## Reporting a vulnerability

Use **Report a vulnerability** on the Winshot repository's Security tab to
send a private report through GitHub. [Open a private vulnerability report](https://github.com/neoyarus/Winshot/security/advisories/new)

Include the Winshot version, Windows version, and steps to reproduce the
issue. Keep vulnerability details in the private report until a fix is available.

## Administrator helper

The main app runs with the user's normal rights. The optional helper uses a
separate, on-demand task per Windows account. The task launches a protected copy
from Program Files. Before accepting requests, it checks the desktop app's
account, session, process image and pinned installation path, then verifies the
app and bundled helper against the signed Rust release manifest.

Please report any way to cross that boundary, install an unverified helper,
redirect an action outside its capture, or keep receiving recording effects after
capture ends. See the [administrator integration notes](crates/elevated/README.md)
for the protocol and tests.

## Out of scope

Auto-redact regex misses (best-effort, documented as such), issues
requiring a compromised machine or physical access (including code already
running under your account), vulnerabilities in Windows or dependencies
themselves (report upstream, but tell us so we can ship the updated
version), and DoS of the app's UI.
