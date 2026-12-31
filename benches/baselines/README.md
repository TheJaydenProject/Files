# Performance baselines

`reference-pc.json` holds the reference PC's mean times, in nanoseconds, for the listing, sorting and hashing benchmarks (`crates/files-vfs/benches/listing.rs`, `crates/files-index/benches/hashing.rs`). On that PC, a benchmark more than 10 % slower than its stored number fails the run.

GitHub's shared runners don't use these numbers: they vary too much from machine to machine. CI instead measures each push against the commit before it (a pull request against its base branch), one after the other on the same runner, and fails only when a benchmark is surely more than 10 % slower twice running (`scripts/bench-against-parent.ps1`). CI's benchmarks include reading a real folder of 100,000 files (`crates/files-vfs/benches/enumerate.rs`).

## Measuring on the reference PC

`scripts/measure-reference-pc.ps1` runs every budget in one go: the benchmarks against `reference-pc.json`, Files' copy against `robocopy` (one 10 GiB file, and 10,000 small files against `robocopy /MT:8`), and the timings in a release build of Files: cold start, a window opened by a launch, folders of 1,000, 100,000 and 1,000,000 entries, input latency, memory and the data folder's size. It needs:

- Rust through rustup, Bun, uv, and `cargo install tauri-driver --locked`.
- The `msedgedriver.exe` matching your WebView2 version, at `%LOCALAPPDATA%\files-perf\msedgedriver.exe` (or pass `-EdgeDriver <path>`). The version is in the registry under `HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}` (`pv`); download the same version from Microsoft's Edge WebDriver page.
- A folder for its work, given with `-Work`, with about 30 GB free, on an NVMe SSD. v1's numbers were measured with the work folder on the reference PC's NVMe SSD (C:), and the copy speed and folder timings only compare on the same kind of drive: the script says which kind `-Work` is on, and warns when it isn't an NVMe SSD. It works in a new folder there, its builds included (it never touches a `CARGO_TARGET_DIR` you share), deletes that folder when it ends, and puts back the variables it set (`CARGO_TARGET_DIR`, `FILES_PERF`, `FILES_HOME` and the rest). A run writes about 70 GB (the 10 GiB file and six copies of it) to that drive.

Run it on a quiet PC: a game, a build or a video call running alongside makes it fail. Files' windows open on the screen for a few minutes while it runs.

```powershell
.\scripts\measure-reference-pc.ps1 -Work C:\perf
```

### Budgets v1.0 missed

v1.0 measured over five budgets on the reference PC, and they were ruled on rather than met (DESIGN 3.3): cold start (NFR-1, worst 837 ms against 400), a window opened by a launch (NFR-2, median up to 171 ms against 150), WebView2's share of memory (NFR-5, 254 MB against 200) and both halves of the copy speed (NFR-7, 84.5 % and 28.1 % of robocopy against 95 % and 90 %). The script holds each to its v1 number plus 10 % (for the copy speed, v1's ratio as if the copy took 10 % longer) and prints DESIGN's target beside it, so a quiet run passes while a new regression still fails. When one of them reaches its target, change its number in `apps/desktop/e2e/known-misses.ts` or `crates/files-jobs/examples/copy-throughput.rs`.

## Refreshing the stored numbers

After a change that makes Files faster on purpose, or new hardware, measure on the quiet reference PC and save:

```powershell
cargo bench -p files-vfs --bench listing
cargo bench -p files-index --bench hashing
uv run scripts/check-bench.py save target/criterion benches/baselines/reference-pc.json
```

Commit the file with a note of what changed.

## Running it every night (optional, owner's decision)

Running the script by hand, as above, is the recommended way: it needs no runner and exposes nothing.

The Nightly workflow's `reference-pc` job runs the same script on a self-hosted runner labelled `reference-pc`, only when the repository variable `REFERENCE_PC` is `on`. Its triggers don't protect the PC: on a public repository, any workflow in a fork's pull request that a maintainer approves can ask for the runner's labels and runs on it, with the rights of the account the runner runs under (your files, keys and signed-in sessions, if it's yours). GitHub advises self-hosted runners only for private repositories. So, if you want nightly runs:

- Keep **Settings › Actions › General › Approval for running fork pull request workflows from contributors** at **Require approval for all external contributors**, and approve only workflows you have read.
- Then either register the runner on a **private** repository of yours whose scheduled workflow checks out this repository's `main` (`actions/checkout` with `repository:`) and runs the script, so no pull request to this repository can reach it; or run the runner under a **separate local Windows account** that holds nothing of yours.

The steps, for either:

1. **Settings › Actions › Runners › New self-hosted runner** (on the private repository, or here), Windows x64: follow GitHub's download and `config.cmd` steps in a folder of your choice, signed in as the account that will run it, and give it the label `reference-pc`.
2. When `config.cmd` asks whether to run as a service, answer **N**. The timings need a signed-in desktop; a service has none, and Files' windows never draw there. Start `run.cmd` from that account's session instead, for example with a scheduled task that runs at sign-in.
3. Install the tools listed under "Measuring on the reference PC" for that account, and put `msedgedriver.exe` in place. Replace it whenever WebView2 updates. The job uses no setup actions and no caches, so it changes nothing of the account's own tools.
4. **Settings › Secrets and variables › Actions › Variables**: add `REFERENCE_PC` with the value `on`, and `REFERENCE_PC_WORK` with the folder for the script's work (about 30 GB free).
5. **Actions › Nightly › Run workflow**, and check the `reference-pc` job's output.

To stop it, delete the variable or the runner.
