# ego lite — macOS Thermal Optimizer (`ego-boost`), Rust Native Accelerator & `ego-browser` SDK

Custom workspace built on top of [`citrolabs/ego-lite`](https://github.com/citrolabs/ego-lite) (`v2.3.0`, MIT License), adding a macOS fan-noise & power optimizer (`ego-boost`), a Rust N-API/WASM accelerator for `ego-browser`, and an experimental `safari-rust` native macOS browser prototype.

> **Upstream attribution**: This repository extends upstream [citrolabs/ego-lite](https://github.com/citrolabs/ego-lite) (`package/ego-browser`, `skills/`, `plugins/`, `docs/`, `spec/`). The `/Applications/ego lite.app` browser binary itself is distributed separately by Citro Labs under its own application installer.

---

## What's Added in This Repository

| Component | Path | Purpose |
|---|---|---|
| **`ego-boost` CLI & Launcher** | [`rust/crates/ego-boost`](rust/crates/ego-boost) | Fixes loud MacBook fans, high GPU wakeups, AC-power throttling gaps, and ~2.9+ GB background AI/OCR/metrics bloat for `/Applications/ego lite.app`. |
| **`ego-native` Rust/WASM Accelerator** | [`rust/crates/ego-native`](rust/crates/ego-native) | N-API (`ego_native.node`) + WebAssembly (`ego_accel.wasm`) acceleration for snapshot compaction, ref ID rewriting, iframe ref scanning, macOS clipboard save/restore, and JSDoc `help()` parsing in `ego-browser`. |
| **Accelerated `ego-browser` SDK** | [`package/ego-browser`](package/ego-browser) | Upstream TypeScript/Node CDP runtime wired to [`src/native-accel.ts`](package/ego-browser/src/native-accel.ts) with prebuilt macOS N-API & portable WASM artifacts in [`native/`](package/ego-browser/native). |
| **`safari-rust` Prototype** | [`safari-rust/`](safari-rust) | Experimental pure macOS `AppKit` + `WKWebView` browser workspace with local UNIX-socket agent IPC. |

---

## 1. `ego-boost`: macOS Fan-Noise & Thermal Optimizer

### Diagnosed Root Causes (Measured on `MacBookPro11,4` · i7-4770HQ · Intel Iris Pro 5200 · macOS 12.7.6)

1. **GPU helper wakeup storm (`ego Helper --type=gpu-process`)**:
   - Diagnostic wakeup reports recorded `45,001–45,003` wakeups in `201–265s` (`170–224 wakeups/s`), driving MacBook fans to `4911–6158 rpm` (`ThermalPressure` levels `1–2`).
   - Sampling (`sample` + CDP `SystemInfo.getInfo`) showed OpenGL/ANGLE fence stalls (`GL_ClientWaitSync -> gleFinishSync`), `ColorSync` commits, 60 Hz `CVDisplayLink` wakes, and `msaa_is_slow` workarounds on Intel Iris Pro (`GaneshGL`).
   - `--use-angle=metal` cannot be used on `Metal GPUFamily macOS 1` hardware: Chromium fails initialization and drops to `gl=none,angle=none` software fallback.
2. **Energy Saver inactive on AC power + unthrottled renderer tabs**:
   - Chromium's `battery_saver_mode.state` defaulted to `1` (battery only), leaving wakeup alignment and frame throttling disabled when plugged into AC power, while network preloading, enhanced Safe Browsing telemetry, and breadcrumbs remained enabled.
3. **2.9+ GB AI/TTS/OCR & telemetry bloat + CRX re-unpacking**:
   - Chromium downloaded and periodically re-unpacked `OptGuideOnDeviceModel` (`2730.3 MB`), `screen_ai` (`135.5 MB`), `WasmTtsEngine` (`23.7 MB`), `OnDeviceHeadSuggestModel` (`7.6 MB`), metrics `.pma` files, and `component_crx_cache` (`199 MB`), generating multi-GB background disk-write bursts.
4. **Why naive flags backfire (verified via 5s ablation benchmarks)**:
   - Disabling GPU rasterization (`--disable-gpu-rasterization --disable-zero-copy`) **more than doubled CPU** (`44.8% -> 106.3%`).
   - Enabling V8 `--battery-saver-mode` / `--efficiency-mode` increased active-tab CPU (`32.0–38.0%` vs `21.8%` with `--max-old-space-size=512` alone).

### Measured Before vs. After (`ego lite 0.4.5.9`)

| Metric | Before | After (`ego-boost`) |
|---|---|---|
| Total browser CPU (all processes) | `17.3%` | **`3.2%`** (12 processes) |
| GPU helper CPU & wakeups/sec | `3.0–3.5%` CPU · `170–224 wakeups/s` (`4911–6158 rpm`) | **`1.5–2.8%` CPU · `~60 wakeups/s`** |
| XCPM CPU / GPU thermal level | Elevated (`ThermalPressure 1–2`) | **`0 / 0`** |
| Disposable ML/metrics/cache bloat | `2914.4 MB` (+ `199 MB` CRX cache) | **`6.5 MB`** (stays clean across restarts) |

### Keeping `/Applications/ego lite.app` vs `/Applications/ego lite (Cool).app`

- **Keep `/Applications/ego lite.app` installed** — it is the browser application itself (`ego Framework`, Sparkle updater, and your `Profile 1` data).
- **No reinstall needed** — `/Applications/ego lite.app` is left unmodified with its existing bundle intact.
- **Launch via `/Applications/ego lite (Cool).app`** (or `ego-boost launch --restore`):
  - It is a lightweight wrapper app that cleans disposable model/metric caches, enforces persistent AC + battery power settings in `Local State` and `Profile 1/Preferences`, and starts `/Applications/ego lite.app` with the tuned OpenGL/ANGLE, V8 heap, wakeup-alignment, and Chromium 147 feature-disable flags.
  - Because `ego lite (Cool).app` passes `--keep-if-tuned --restore`, clicking it while `ego lite` is already running cooled simply brings your open browser window to focus without restarting your tabs; if an un-tuned `ego lite` instance is running, it upgrades and restores your session cleanly.

### Quick Usage

```bash
# Build & install ego-boost CLI + Dock/Spotlight wrapper
cd rust
cargo test --offline
cargo build --offline --release -p ego-boost
mkdir -p ~/.local/bin
cp target/x86_64-apple-darwin/release/ego-boost ~/.local/bin/ego-boost

# Inspect CPU, wakeups, thermal settings, and bloat
ego-boost audit

# Clean disposable ML/metrics/Dawn caches (dry-run by default; --apply to remove)
ego-boost clean
ego-boost clean --apply

# Persist AC Battery Saver, aggressive Memory Saver, and disable preloading/telemetry
ego-boost tune --apply

# Create /Applications/ego lite (Cool).app and launch/focus with low-fan flags
ego-boost install-launcher
ego-boost launch --restore
```

`ego-boost clean` preserves all `Profile 1` user data (cookies, logins, bookmarks, history, extensions, and site IndexedDB).

---

## 2. `ego-native` + `ego-browser` SDK

`rust/crates/ego-native` compiles both a native N-API module (`package/ego-browser/native/ego_native.node`) and a portable WebAssembly module (`package/ego-browser/native/ego_accel.wasm`), loaded transparently by [`package/ego-browser/src/native-accel.ts`](package/ego-browser/src/native-accel.ts).

### Test & Build

```bash
# Rust crates (ego-boost + ego-native)
cd rust
cargo test --offline

# TypeScript / Node SDK
cd ../package/ego-browser
npm ci
npm run build
npm run typecheck
npm run style:check
node --test src/native-accel.test.mjs src/snapshot-result.test.mjs src/clipboard.test.mjs src/help-runtime.test.mjs
```

You can also run heredoc scripts with the local accelerated SDK through `ego-boost`:

```bash
ego-boost nodejs -e "help()"
```

---

## 3. `safari-rust/` (Experimental macOS Native Browser)

A multi-crate Rust workspace targeting native macOS `AppKit` + `WKWebView` with local UNIX-socket automation IPC (`status`, `list_tabs`, `new_tab`, `goto`, `snapshot`, `click`, `fill`, `eval`, `screenshot`, `close_tab`, `handoff`):

- `browser-core` — URL normalization, tab lifecycle, hibernation logic
- `browser-storage` — profiles, SQLite FTS5 history search, bookmarks/reading list, encrypted blob storage
- `browser-privacy` — EasyList WebKit rule compilation, SafeBrowsing/vault/cookie sealing, userscript matcher
- `browser-webkit` — `WKWebView` integration bindings
- `browser-agent` — UNIX socket IPC server & client helpers
- `browser-ui-appkit` — AppKit window, menus, preferences, reader/app pages
- `browser-app` — `safari-rust` executable & [`scripts/bundle-app.sh`](safari-rust/scripts/bundle-app.sh) app bundler

```bash
cd safari-rust
cargo test --offline
./scripts/bundle-app.sh
```

---

## Upstream Docs & License

- Original `ego lite` documentation: [lite.ego.app/document/](https://lite.ego.app/document/)
- Repository docs: [`docs/`](docs/), [`skills/ego-browser/`](skills/ego-browser), [`package/ego-browser/README.md`](package/ego-browser/README.md)
- License: [MIT License](LICENSE)
