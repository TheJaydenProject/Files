# Files

Files is a fast, keyboard-first file manager for Windows 11 that can stand in for File Explorer. It shows two panes with tabs, opens folders of a hundred thousand files in a fraction of a second, puts every action in a command palette with its key, and can undo copies, moves, renames and deletes. It also reads PDFs and ebooks, edits text and raw bytes, runs a terminal beside your files, opens SSH, SMB and WebDAV places as if they were folders, captures and records the screen, and lets one of your PCs see and drive another (Link). It has no telemetry and no account: apart from its daily look for updates, which you can turn off, it talks only to the places and Link peers you connect to.

![Two panes of files side by side, each with its own columns and status line](.github/images/files-two-panes.png)

![The command palette, which lists every action with its key](.github/images/files-palette.png)

## Install

1. Download `Files_<version>_x64-setup.exe` from the [latest release](https://github.com/TheJaydenProject/Files/releases/latest).
2. Run it. Files installs for your account only, under `%LOCALAPPDATA%`, without asking for administrator rights, and adds itself to the Start menu.

Files needs Windows 11 and the WebView2 runtime, which Windows 11 already has. It may run on Windows 10, but nobody tests it there.

**About the Windows warning.** When you run the installer, Microsoft Defender SmartScreen may say "Windows protected your PC". SmartScreen warns about programs too few people have downloaded yet, and a new project like this one starts with no such reputation, signed or not; after a certificate is new the warning usually lasts days to a few weeks. Each release's notes say whether that release is signed, which publisher Windows will name (SignPath Foundation, or the developer's verified name; an unsigned release shows "Unknown publisher"), and whether SmartScreen warned on a fresh download. If you got the installer from this repository's Releases page, choose **More info**, check that the publisher is the one the notes name, then **Run anyway**. With Windows 11's Smart App Control on, an unsigned program is blocked outright: use a signed release.

## Updates

Files looks for a new release once a day (Settings can make that weekly, or off). It downloads one, checks its signature against the key built into Files, refuses it if the two don't match, and tells you it's ready; it installs when you choose **Restart to update** in the command palette, never while a copy or another job is running. To go back to an older version, download its installer from [Releases](https://github.com/TheJaydenProject/Files/releases) and run it: your settings stay. To stay on that version, set the update check to off in Settings, or Files offers the newer one again.

## Make Files open instead of File Explorer

In Files' settings, under Windows, you can have folders open in Files and choose what Win+E opens. You can switch either back at any time, and uninstalling Files gives both back to File Explorer.

## Your settings

Everything Files keeps about you is in one folder, `%USERPROFILE%\.files`: `config.toml` holds your settings (Settings writes it; you can edit it by hand too, and editors that read JSON Schema complete and check its names), and next to it are your window layout, the undo journal and the logs. Caches Files can rebuild live in `%LOCALAPPDATA%\io.github.thejaydenproject.files`. Set the environment variable `FILES_HOME` to keep your settings folder and those caches in another folder instead, for example on a USB stick. WebView2, which draws Files' windows, keeps its own data under `%LOCALAPPDATA%\io.github.thejaydenproject.files` either way.

## Uninstall

Open **Settings › Apps › Installed apps**, find Files and choose **Uninstall**. Win+E and folder opening go back to File Explorer, the caches go, and you're asked whether to delete your settings folder too (it stays unless you say yes).

## What isn't done yet

Files 1.0 covers what it set out to do, with these known gaps:

- Saving a file in a protected folder (such as `C:\Windows`) from Files' text editor needs a detour: save it somewhere you can write to, then copy it over and choose **Retry as admin**.
- Search results don't update when you delete or rename one of them; press F5.
- PDF forms can't be filled in and saved.
- SSH connections ignore `ProxyJump`, `ProxyCommand` and `Include` in your SSH config, so a server reached only through another one doesn't connect.
- Link works over IPv4 only, streams the host's main screen only, and has no second pointer or marks yet.
- Recording and screenshot timings have been measured on synthetic sources, not yet on real screens.

## Build from source

You need Windows 11, [Rust](https://rustup.rs) (the repository pins its version in `rust-toolchain.toml`, which rustup follows), [Bun](https://bun.sh) 1.3.9 or later, [uv](https://docs.astral.sh/uv/) for the check scripts, and the Visual Studio Build Tools with the "Desktop development with C++" workload.

```powershell
git clone https://github.com/TheJaydenProject/Files.git
cd Files
bun install
bun run build                   # the UI, which the app embeds when it compiles
cd apps/desktop
bunx tauri dev                  # a development build with live reload
bunx tauri build --no-bundle    # or a release build: target/release/files.exe
```

A change is done when all of these pass from the repository root, as CI runs them:

```powershell
bun run lint
bun run typecheck
bun run build
bun run test
bun audit
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check                # after cargo install cargo-deny --locked
uv run scripts/check-contrast.py apps/desktop/src/styles/tokens.css
uv run scripts/check-js-licenses.py
uv run scripts/check-deps.py
```

CI also compares the benchmarks with the commit before (`scripts/bench-against-parent.ps1`) and runs the fault tests (`cargo test -p fault-tests -- --include-ignored`, which needs an administrator for its full-disk test).

## Report a security problem

Please don't open a public issue. Use GitHub's private reporting instead: on the repository's **Security** tab, choose **Report a vulnerability**. You'll get an answer there.

## Licence

Files is free software under the GNU General Public License, version 3 or (at your option) any later version. See [LICENSE](LICENSE).
