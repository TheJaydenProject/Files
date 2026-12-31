# Performance baselines

`reference-pc.json` holds the reference PC's mean times, in nanoseconds, for the listing, sorting and hashing benchmarks (`crates/files-vfs/benches/listing.rs`, `crates/files-index/benches/hashing.rs`). On that PC, a benchmark more than 10 % slower than its stored number fails the run.

GitHub's shared runners don't use these numbers: they vary too much from machine to machine. CI instead measures each commit against its parent, one after the other on the same runner, and fails only when a benchmark is surely more than 10 % slower twice running (`scripts/bench-against-parent.ps1`).

## Measuring on the reference PC

`scripts/measure-reference-pc.ps1` runs every budget in one go: the benchmarks against `reference-pc.json`, Files' copy against `robocopy` (one 10 GiB file, and 10,000 small files against `robocopy /MT:8`), and the timings in a release build of Files: cold start, a window opened by a launch, folders of 1,000, 100,000 and 1,000,000 entries, input latency, memory and the data folder's size. It needs:

- Rust through rustup, Bun, uv, and `cargo install tauri-driver --locked`.
- The `msedgedriver.exe` matching your WebView2 version, at `%LOCALAPPDATA%\files-perf\msedgedriver.exe` (or pass `-EdgeDriver <path>`). The version is in the registry under `HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}` (`pv`); download the same version from Microsoft's Edge WebDriver page.
- About 25 GB free in the folder given with `-Work` (your temp folder unless you say otherwise). The script works in a new folder there and deletes it, and the release build, when it ends.

Run it on a quiet PC: a game, a build or a video call running alongside makes it fail. Files' windows open on the screen for a few minutes while it runs.

```powershell
.\scripts\measure-reference-pc.ps1
```

## Refreshing the stored numbers

After a change that makes Files faster on purpose, or new hardware, measure on the quiet reference PC and save:

```powershell
cargo bench -p files-vfs --bench listing
cargo bench -p files-index --bench hashing
uv run scripts/check-bench.py save target/criterion benches/baselines/reference-pc.json
```

Commit the file with a note of what changed.

## Running it every night (optional, owner's decision)

The Nightly workflow's `reference-pc` job runs the same script on a self-hosted runner labelled `reference-pc`, only when the repository variable `REFERENCE_PC` is `on`, and only on its schedule or when started by hand.

GitHub advises against self-hosted runners on public repositories: a pull request from a fork can add a workflow that runs on your runner, and so on your PC. Before you register one, set **Settings › Actions › General › Fork pull request workflows from outside collaborators** to **Require approval for all outside collaborators**, and approve only workflows you have read. The manual run above needs none of this.

1. **Settings › Actions › Runners › New self-hosted runner**, Windows x64: follow GitHub's download and `config.cmd` steps in a folder of your choice, and give it the label `reference-pc`.
2. When `config.cmd` asks whether to run as a service, answer **N**. The timings need your signed-in desktop; a service has none, and Files' windows never draw there. Start `run.cmd` from your session instead, for example with a scheduled task that runs at sign-in.
3. Install the tools listed under "Measuring on the reference PC", and put `msedgedriver.exe` in place. Replace it whenever WebView2 updates.
4. **Settings › Secrets and variables › Actions › Variables**: add `REFERENCE_PC` with the value `on`.
5. **Actions › Nightly › Run workflow**, and check the `reference-pc` job's output.

To stop it, delete the variable or the runner.
