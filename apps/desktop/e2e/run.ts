// Runs the end-to-end specs against a built Files through tauri-driver.
//
// Build with the test hooks, then run (from apps/desktop):
//   $env:VITE_E2E = "1"; bunx tauri build --no-bundle
//   $env:FILES_BIG_FOLDER = "$env:TEMP\files-100k"; $env:FILES_PERF = "1"; bun run e2e
// FILES_FOLDER_1K and FILES_FOLDER_1M add the 1,000 and 1,000,000-entry folders
// (make-big-folder output). Needs `cargo install tauri-driver --locked` and, in e2e/.bin,
// the msedgedriver.exe that matches the installed WebView2 version.
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { bigFolder } from "./specs/big-folder.e2e";
import { ipcRoundTrip } from "./specs/ipc-roundtrip.e2e";
import {
  coldStart,
  dataFolder,
  folderOpens,
  memory,
  warmWindows,
} from "./specs/perf-budgets.e2e";
import { Session } from "./webdriver";

const DRIVER = "http://127.0.0.1:4444";
const repo = resolve(import.meta.dir, "../../..");
const app =
  process.env.FILES_APP ?? join(repo, "target", "release", "files.exe");
// Settings and logs of test runs stay out of the real data folder.
process.env.FILES_HOME ??= join(tmpdir(), "files-e2e-home");

const driver = Bun.spawn(
  [
    "tauri-driver",
    "--native-driver",
    join(import.meta.dir, ".bin", "msedgedriver.exe"),
  ],
  { stdout: "ignore", stderr: "inherit" },
);

async function driverReady(): Promise<void> {
  for (let i = 0; i < 100; i++) {
    try {
      if ((await fetch(`${DRIVER}/status`)).ok) return;
    } catch {
      // Not listening yet.
    }
    await Bun.sleep(100);
  }
  throw new Error("tauri-driver didn't start on port 4444");
}

let failures = 0;
try {
  await driverReady();
  const session = await Session.start(DRIVER, app);
  try {
    // Cold start reads the first listing's marks, so it goes first; memory is measured
    // on the start-up folders, before any big listing or the windows a launch opens; the
    // IPC round trip reads tab 1's 100,000 rows.
    const specs: [string, (s: Session, app: string) => Promise<void>][] = [
      ["cold start (NFR-1)", coldStart],
      ["memory, idle with three tabs in each pane (NFR-5)", memory],
      ["opens 100,000 entries fast and scrolls smoothly", bigFolder],
      ["IPC round trip (E-1)", ipcRoundTrip],
      ["opens 1,000 and 1,000,000 entries (NFR-3)", folderOpens],
      ["a window from a launch (NFR-2)", warmWindows],
      ["the data folder's size (NFR-16)", dataFolder],
    ];
    for (const [name, spec] of specs) {
      try {
        await spec(session, app);
        console.log(`pass  ${name}`);
      } catch (e) {
        failures++;
        console.log(
          `FAIL  ${name}: ${e instanceof Error ? e.message : String(e)}`,
        );
      }
    }
  } finally {
    await session.end().catch(() => {});
  }
} finally {
  driver.kill();
}
process.exit(failures === 0 ? 0 : 1);
