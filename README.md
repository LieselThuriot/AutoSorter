# AutoSorter

AutoSorter sorts TV episodes, movies and anime into your library folders. Add files or folders (drag-and-drop or the Add buttons), review the planned moves, then apply.

- **Anime** is identified by AniDB hashing (UDP API). Files are renamed to `<Show> - <ep> - <Title> [Group][Source][Res][Codec][CRC]`.
- **MyAnimeList** sync: optionally add identified anime to your MAL list.
- **Offline anime database**: a local copy of the manami-project anime-offline-database for fast title lookups.

Clipboard paste is not supported. Use drag-and-drop or the Add buttons.

## Behavior notes

- Anime names and folders are sanitized for filesystem safety: trailing dots and spaces are trimmed (Windows drops them anyway), Windows reserved names (such as `CON` or `NUL`) get a `_` suffix, and each path component is capped at 200 characters. Anime movie folders get the same cleanup.
- Moves never overwrite: an existing target fails the item, even if it appears during the move.

## Prerequisites

- Node.js 22+ and npm
- Rust (stable) with Cargo
- Tauri 2 prerequisites for your OS: <https://v2.tauri.app/start/prerequisites/>
  - Windows: WebView2 runtime (preinstalled on current Windows 10/11) and the MSVC build tools

## Development

```powershell
npm install
npm start
```

`npm start` runs `tauri dev`: it starts `ng serve` (`npm run ts:start`) and opens the app window once http://localhost:4200 is up, with live reload.

## Build

```powershell
npm run publish
```

`npm run publish` runs `ng build`, then builds the release `src-tauri/target/release/autosorter.exe` with the Angular app embedded, plus MSI and NSIS installers in `src-tauri/target/release/bundle/`. Use `npm run publish` (not `npm publish`). Add `-- --debug` for a debug bundle.

## Checks

```powershell
npm run build        # ts:build + rust:build
npm run test:ci      # ts:test + rust:test
npm run lint         # ts:lint + rust:lint + rust:fmt
```

## Command line

Files can also be sorted without the window, e.g. from a torrent client: `autosorter.exe sort <PATHS>...`. Library folders are taken from the settings configured in the app. See [docs/cli.md](docs/cli.md).

## Settings and credentials

- Settings are stored in `settings.json` in the OS config directory: Windows `%APPDATA%\autosorter\AutoSorter\config\settings.json`, Linux `~/.config/AutoSorter/settings.json`, macOS `~/Library/Application Support/net.autosorter.AutoSorter/settings.json`.
- Passwords and tokens are stored in the OS keychain (service `net.autosorter.app`). If no secure storage is available, credentials are not remembered and you must re-enter them each session.

## AniDB

- Uses the AniDB UDP API. The protocol is plaintext UDP, so traffic is not encrypted.
- The app rate-limits requests to respect AniDB's limits.
- The client name is configurable in settings and defaults to `anidbmini`. For production use, register your own client at <https://anidb.net> and set its name and version.

## MyAnimeList

- Login uses your browser (OAuth). The app listens on the loopback address `127.0.0.1:44335` to receive the redirect, so that port must be free during login.

## Offline database

- Uses the [manami-project anime-offline-database](https://github.com/manami-project/anime-offline-database).
- The database is refreshed automatically when it is older than 7 days. You can also trigger an update from the app.

## Linux notes

Linux should work but is not officially tested.

Install the Tauri 2 Linux prerequisites, which include (Debian/Ubuntu names):

```sh
sudo apt install libwebkit2gtk-4.1-dev libdbus-1-dev libssl-dev build-essential libgtk-3-dev librsvg2-dev
```

- `libdbus-1-dev` is needed for the keyring crate. Credentials require a running Secret Service provider (for example GNOME Keyring or KWallet); otherwise they are not remembered.
