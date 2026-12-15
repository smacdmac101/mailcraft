# MailCraft Personal for Windows

This fork-only edition installs into `Program Files\MailCraft Personal` with separate Windows Installer upgrade and component IDs, executable names, registrations, notification identity, credentials and default data roots. It does not claim ownership of the `.mailcraft` file association. Do not point both editions at the same mailbox file. The ordinary per-mailbox lock is intentionally retained.

- Settings, mailbox, control keys and logs: `%APPDATA%\MailCraft Personal`.
- Opened attachment cache: `%LOCALAPPDATA%\MailCraft Personal\Attachments`.
- Credential service: `MailCraft Personal`; sign in separately. Existing official credentials are not migrated.
- Updates: [personal Windows build artifacts](https://github.com/smacdmac101/mailcraft/actions/workflows/personal-windows.yml). The official in-app updater and its installer helper are disabled in this branch. This is a manual channel, not a signed self-updater. Install a tested personal MSI only; the official application's signing keys do not authorize this fork's binaries.

Review upstream integrations and require CI and the Windows installer smoke test before merging. The fork's Windows build is unsigned; test against synthetic mail, and never open both editions against one live mailbox file. This edition does not publish a macOS or Linux installer with separate identity.
