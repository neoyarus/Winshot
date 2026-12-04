# Winshot Security Policy

## Reporting a vulnerability

Use **Report a vulnerability** on the Winshot repository's Security tab to
send a private report through GitHub. [Open a private vulnerability report](https://github.com/neoyarus/Winshot/security/advisories/new)

Include the Winshot version, Windows version, and steps to reproduce the
issue. Keep vulnerability details in the private report until a fix is available.

## Out of scope

Auto-redact regex misses (best-effort, documented as such), issues
requiring a compromised machine or physical access (including code already
running under your account using Winshot or its Run as administrator helper;
Windows doesn't treat UAC as a security boundary), vulnerabilities in
Windows/.NET/dependencies themselves (report upstream, but tell us so we can
ship the bumped version), and DoS of the app's UI.
