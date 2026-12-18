# Approved original app icons

These are the original Calendar, Files and People ICO files supplied for the
companion apps. They are copied without changing their frame data.

The maintainer confirmed approval for inclusion in this GitHub repository and
distributed Companions builds on 2026-12-02, superseding their earlier local-only
status. This records the maintainer's confirmation, not a separate license or
a claim about a review ticket. See the [third-party notices](../../THIRD-PARTY-NOTICES.md).

| File | SHA-256 |
| --- | --- |
| `calendar.ico` | `79f0425d27e10935775d09a6b8f480e1f2bc38553337c6aa59cf880b4aa71664` |
| `files.ico` | `cd7b67ca7d7ff0e9d5a744c840073431ee13c570adacf27a35b0a01804c7804d` |
| `people.ico` | `a5f65e74575e589f23f60cc97de89d3db691bd64ac39bdaba1c02708592d7c20` |

Each file contains eight PNG frames: 16, 20, 24, 32, 40, 48, 64 and 256 pixels.
The Windows build embeds each app's matching ICO as main icon group ID 1.
`scripts\verify-app-icons.ps1` checks the group and every embedded frame.

The macOS Calendar, Files and People builders use their matching ICO files.
`scripts/macos_app_icon.py` checks each recorded hash and wraps the original PNG frames in an ICNS container.
It does not redraw the artwork or invent higher-resolution frames. The native
bundle declares the matching generated ICNS resource before final signing.

The ignored `assets.local` folder remains available for experimental local
overrides. Its files are not part of this approval record.
