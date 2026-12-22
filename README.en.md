<h1><img src="assets/sonicyard.png" width="32" height="32" alt="" style="vertical-align: middle"> SonicYard</h1>

<a href="README.md">🇷🇺 Русский</a> | <a href="README.en.md">🇬🇧 English</a>

SonicYard shares the current Yandex Music track in Discord and runs quietly in the Windows notification area.

## Features

- Reads the track title, artist, and position from Windows SMTC.
- Keeps a frozen timestamp in Discord while paused; clears the activity after five minutes without resuming.
- Looks up artwork in Yandex Music, Deezer, and iTunes, then falls back to the SMTC thumbnail.
- Windows startup can be toggled from the tray menu.
- Runs without opening a console window.

## How it works

1. SonicYard reads the current Yandex Music session through Windows SMTC.
2. It finds artwork in music catalogs or uses the SMTC thumbnail.
3. It sends the activity to the running Discord client over local IPC.

## Install

Download [`sonicyard.exe` from the latest release](https://github.com/bloodyblad3/SonicYard/releases/latest). To build on Windows, install Rust and run:

```powershell
cargo build --release
```

The executable is written to `target/release/sonicyard.exe`.

## Configuration

The build includes Discord Application ID `1574187356003635310`. Get your ID from the [Discord Developer Portal](https://discord.com/developers/applications) and pass it with:

```powershell
.\target\release\sonicyard.exe --discord-app-id 123456789012345678
```

Alternatively, set `SONICYARD_DISCORD_APP_ID`. Discord must be running.

`--no-share-cover` disables external artwork lookups and uploads to `imgdb.io`. `--no-share-button` removes the Yandex Music search button.

## Windows startup

Open the SonicYard tray menu and select **Run with Windows**. The check mark shows the current setting. Selecting it again removes the entry from `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

## Resource usage

Measured on release build `0.1.1`, Windows 10 Pro 22H2 (build 19045), December 22, 2026. PowerShell `Get-Process`: 30 samples at one-second intervals. RAM is the SonicYard process working set; CPU is the increase in accumulated CPU time over 30 seconds. CPU load is normalized across 12 logical processors.

| State | RAM, average / peak | CPU time / average load |
| --- | ---: | ---: |
| Track playing | 18.12 / 18.17 MiB | 0.0156 s / 0.004% of system |
| Track paused | 18.12 / 18.20 MiB | 0.0156 s / 0.004% of system |

Only SonicYard was measured; Discord and Yandex Music resource use is not included.

## Limitations and privacy

- Requires Windows 10 1809 or later and a running Discord client.
- Regular browser tabs are not supported: SMTC does not identify which website is playing audio.
- Track title and artist are sent to music catalog APIs to find artwork. If needed, an SMTC thumbnail is uploaded to public `imgdb.io`; disable this with `--no-share-cover`.
- The search button opens Yandex Music results and may not select the exact track version.

## License

```text
MIT License

Copyright (c) 2026 bloodyblad3

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
