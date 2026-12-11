# Command-line interface

AutoSorter can sort files without opening the window:

```
autosorter.exe sort [OPTIONS] <PATHS>...
```

`<PATHS>` are files and/or folders (folders are scanned recursively, like dropping them on the window). Subtitles next to a video are moved with it.

## Options

| Flag | Meaning |
| --- | --- |
| `--dry-run` | Show the plan only. Nothing is moved, copied or sent to AniDB MyList / MyAnimeList. |
| `--copy` | Copy files instead of moving them (overrides the setting). |
| `--move` | Move files instead of copying them (overrides the setting). Cannot be combined with `--copy`. |
| `--type movie\|tv\|anime` | Treat every file as this type instead of auto-detecting. |
| `--json` | Print only JSON on stdout (see below). |
| `-v`, `-vv`, `-vvv` | More log output on stderr (info, debug, trace). Default: warnings only. |
| `-q`, `--quiet` | Only log errors. Cannot be combined with `-v`. |
| `--no-anidb` | Do not use AniDB for this run. |
| `--no-mylist` | Do not update AniDB MyList or MyAnimeList for this run. |
| `-h`, `--help` / `-V`, `--version` | Show help / version. |

Library folders are not set on the command line. They come from the TV, movie, anime and anime movie folders configured in the app's settings. The `RUST_LOG` environment variable overrides `-v`/`-q`.

## Settings and credentials

The CLI uses the same settings and credentials as the app, read-only:

- Settings: `%APPDATA%\autosorter\AutoSorter\config\settings.json`. Command-line flags only apply to the current run (`--copy`, `--move`, `--no-anidb`, `--no-mylist`); the CLI never writes settings.
- Credentials: Windows Credential Manager, service `net.autosorter.app`.

The CLI cannot log in. Log in to AniDB (with "remember password") and MyAnimeList in the app first. Files that need AniDB without a stored login are skipped with a reason.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Everything was sorted (or nothing needed sorting). For `--dry-run`: everything can be sorted. |
| 1 | Partial: some files were sorted, others were skipped or failed. |
| 2 | Usage error: bad arguments or invalid settings. |
| 3 | Nothing was sorted: all files were skipped or failed. |
| 4 | All files were sorted, but at least one AniDB MyList / MyAnimeList update could not be made (see `WARNING` lines). |

If several apply, the first in this order wins: 2, 3, 1, 4, 0. `--dry-run` and `--no-mylist` never return 4.

Files are skipped, for example, when the library folder for their type is not set in the settings, the target file already exists, or AniDB data is required but unavailable.

## Output

Human output (stdout) lists `source -> destination` for each file, `SKIP source: reason` for skipped files, and a summary such as `Moved 1, copied 0, skipped 0, failed 0, warnings 0, list warnings 0`. `warnings` counts file warnings (e.g. subtitles); `list warnings` counts MyList / MyAnimeList problems.

With `--json`, stdout contains a single JSON document:

- `--dry-run`: the plan preview, e.g. `{ "entries": [ { "itemId", "source", "destination", "willApply", "issueMessages", "subtitleMoves", ... } ], "actionable", "blocked", "copyFiles" }`.
- Otherwise: `{ "plan": <plan preview>, "result": { "moved", "copied", "skipped": [...], "failed": [...], "warnings": [...] }, "listWarnings": [ { "itemId", "source", "message" } ] }`; skipped/failed/warnings entries have `id` and `reason`. `listWarnings` holds the MyList / MyAnimeList problems (`source` is the original file path).

Logs, warnings and errors always go to stderr, so stdout stays parseable.

## MyList and MyAnimeList

If "add to MyList" / MyAnimeList are enabled in the settings, files that were actually moved or copied are added to AniDB MyList and their MyAnimeList progress is updated, just like in the app. `--no-mylist` disables these updates; `--dry-run` never updates anything.

The MyAnimeList id comes from the offline anime database, so MyAnimeList updates wait up to 2 minutes for it to load. On first use, while the database downloads, a run can therefore take up to about 2 minutes longer.

Problems are reported as `WARNING <file>: <message>` lines on stderr and in `listWarnings`, and lead to exit code 4 if all files were sorted. Examples:

- `MyList add failed: …`
- `MyAnimeList update skipped: …` — offline database unavailable or timed out, no MyAnimeList match for the title, not logged in to MyAnimeList, or the episode number is unknown or not numeric.
- `MyAnimeList update failed: …` — the MyAnimeList request itself failed.

## Torrent client hook

qBittorrent: *Options → Downloads → Run external program → Run on torrent finished*:

```
"C:\Program Files\AutoSorter\autosorter.exe" sort "%F"
```

`%F` is the content path (a single file or the torrent's folder). Add `--move` or `--copy` to override the setting (use `--copy` to keep seeding).

## "Send to" menu

1. Press Win+R, enter `shell:sendto`.
2. Create a shortcut with the target `"C:\Program Files\AutoSorter\autosorter.exe" sort` and name it e.g. "AutoSorter".

Selected files and folders are appended to the command line.

## Running from a terminal

`autosorter.exe` is a GUI application. In release builds, `cmd.exe` and PowerShell do not wait for it: the prompt returns immediately while the output is still being printed, and the exit code is not available. To wait and get the exit code:

```bat
start /wait "" "C:\Program Files\AutoSorter\autosorter.exe" sort D:\Downloads\file.mkv
echo %ERRORLEVEL%
```

```powershell
$p = Start-Process -Wait -PassThru -NoNewWindow 'C:\Program Files\AutoSorter\autosorter.exe' -ArgumentList 'sort', '"D:\Downloads\file.mkv"'
$p.ExitCode
```

In PowerShell, piping the output also makes it wait and sets `$LASTEXITCODE`:

```powershell
& 'C:\Program Files\AutoSorter\autosorter.exe' sort D:\Downloads\file.mkv | Out-Host
$LASTEXITCODE
```

Torrent clients and scripts that start the program directly and wait for the process are not affected.

## Running alongside the app

The CLI can run while the app is open. They are separate processes:

- If the AniDB local port is in use by the app, the CLI falls back to a random free port.
- Each process rate-limits its own AniDB requests, so avoid running many large AniDB lookups in parallel.
- The CLI never writes settings; changes made in the app apply to the next CLI run.
