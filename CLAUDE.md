# CLAUDE.md

The spec is `DESIGN.md` at the repo root. It is local only (gitignored) and is never committed.

## Done means

All of these pass from the repo root:

- `bun run lint`
- `bun run typecheck`
- `bun run build`
- `bun run test`
- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`

Run `bun run build` before any cargo command that compiles `files-desktop`, because Tauri embeds `apps/desktop/dist` at compile time.

## Crate rules

- Feature crates live in `crates/files-*` with `publish = false`.
- Only `files-win` may contain `unsafe`; every other crate starts with `#![forbid(unsafe_code)]`. Each `unsafe` block carries a `// SAFETY:` comment.
- Feature crates never depend on `tauri`.
- The UI calls Rust only through the generated `apps/desktop/src/bindings.ts`.

## Layout

```
Files/
  DESIGN.md             local only (gitignored)
  LICENSE-MIT           licence texts: MIT OR Apache-2.0
  LICENSE-APACHE
  Cargo.toml            Rust workspace: crates/*, apps/desktop/src-tauri, apps/relay, apps/handoff
  rust-toolchain.toml
  deny.toml             licence and advisory policy
  package.json          bun workspaces: "apps/desktop", "packages/*" (listed, not apps/*)
  turbo.json  biome.json
  apps/
    desktop/            @repo/desktop: Vite + React UI; src-tauri/ is the Rust app crate
    relay/              Rust bin
    handoff/            Rust bin
  packages/config/      shared tsconfig (from the template)
  crates/               files-* feature crates
  docs/                 decision records, later user docs; local only (gitignored)
  scripts/              PowerShell: dev setup, release, signing
  .github/workflows/    CI: lint, test, build; on a version tag, build the installer and publish a release
```

The bun workspace lists `apps/desktop` by name because `apps/relay` and `apps/handoff` are Rust-only and have no `package.json`.
