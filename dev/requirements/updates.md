# Updates

Chosen by the project owner on 2026-12-29.

- Cozyfin updates itself, and looks for a new version on its own.
- The client settings have a button to check for updates.
- Updates come from GitHub, `cozyreplay/Cozyfin-Desktop`, but never through the
  GitHub API: a user must not run into its request limit. A `latest.json` in
  each release says what the newest version is.
- Updates are signed. The app installs only what the owner's key signed.

Values taken from elsewhere:

- How long the updater waits on the network is the Connection Timeout setting.
- It looks once per start, so no interval is chosen.
