# Security Policy

## Supported Versions

Only the **latest release** of Nebula Launcher receives security fixes.

| Version | Supported |
| :--- | :---: |
| Latest (`v0.1.x`) | Yes |
| Older releases | No |

## Reporting a Vulnerability

If you discover a security vulnerability (for example: path traversal, signature verification bypass, token leakage in logs, P2P tunnel/invite hijack, or installer issue), **please do not open a public GitHub issue**.

Instead:
1. Use **[GitHub Private Vulnerability Reporting](https://github.com/Dopethedev/nebula-launcher/security/advisories/new)** on this repository.
2. Include:
   - Affected version and OS (Windows 10/11 or Linux distro + x86_64)
   - Clear reproduction steps or proof of concept
   - Expected vs actual impact

We aim to acknowledge reports within a few days and ship a fix in the next patch release once confirmed.

## Verification & Supply Chain Notes

- Release binaries are built on GitHub Actions with Sigstore build provenance attestations.
- Updates are verified with both `SHA256SUMS.txt` and Ed25519 signature (`SHA256SUMS.txt.sig`).
- Minecraft game files and Java runtimes are downloaded directly from Mojang / Adoptium at runtime and are never bundled.
- Dedicated Server Mode binds to `127.0.0.1` so `online-mode=false` sessions remain isolated behind Nebula's encrypted Iroh P2P tunnel.
