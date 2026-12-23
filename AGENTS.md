# AGENTS.md

## Project Overview
`rsrdp-client` is a Remote Desktop client in Rust built with **Rune** (`anomalyco/rune`) for GPU-rendered native UI and **IronRDP** (`Devolutions/IronRDP`) for RDP protocol execution.
- **Canonical Specification**: Read `specs/20261223T0945-initial.md` before implementing or modifying features. Its amendment at the top takes precedence: there is no RemoteApp/RAIL, and sessions live in the main window.
- **Target Platform (`v0.1.0`)**: **Windows first** (`x86_64-pc-windows-msvc`). Isolate OS-specific calls inside `crates/rsrdp-platform` using concrete functions/types and `#[cfg(windows)]` boundaries so Linux/macOS can be added later without touching `rsrdp-core`, `rsrdp-rdp`, or `rsrdp-app`.
- **Strict `v0.1.0` Non-Goals**: No user-facing audio playback/capture, no `.rdp` file import/export, and no Gateway/Smartcard/Printer/USB/Camera redirection.

## Workspace Layout
- `clippy.toml` — Enforces `too-many-lines-threshold = 20`.
- `crates/rsrdp-core` — Pure Sans-I/O domain types, TOML string codecs, scaling math, TOFU fingerprint evaluation.
- `crates/rsrdp-platform` — Direct OS boundary modules (`WH_KEYBOARD_LL` hook, Win32 clipboard, `%APPDATA%`/`%LOCALAPPDATA%` atomic file I/O, `rune::credentials` keychain, path/device guards).
- `crates/rsrdp-rdp` — Tokio multi-session RDP manager, TLS TOFU verifier, `ActiveStage` -> `FrameSlot` publisher, `FsRdpdrBackend` (+ silent `NoopRdpsndBackend`), and `ClipboardHub` cross-session file streamer.
- `crates/rsrdp-app` — Rune binary (`rsrdp-client`): one main window (machine list beside the selected machine or its 1/2-pane desktop) and deterministic headless `--scene` fixtures.
- `tests/` — Real-dependency integration, loopback `ironrdp-server`, and headless Rune UI E2E tests.

## Mandatory Code & Testing Rules
1. **Human & LLM Readability**: Use flat control flow (`let ... else`, early returns, explicit `match`), concrete domain names, and explicit inputs/outputs. No hidden global state or implicit magic.
2. **Single Responsibility, CQS & `<= 20` Lines**:
   - Every function has one responsibility and MUST NOT exceed **20 lines** (`clippy::too_many_lines = "deny"`).
   - Observe strict **Command-Query Separation (CQS)**: **Queries** read/compute data with zero side effects (`&self -> T`); **Commands** mutate state or perform effects (`&mut self -> ()` or `Result<(), E>`). Never mix both in one function.
   - Decompose Rune views into small `<= 20`-line component builders (`fn machine_row(...) -> El`).
3. **Cohesion & Locality of Behavior**: Organize files by cohesive feature/behavior. Co-locate a view's small sub-builders, state commands, and helpers in the same file rather than splitting across artificial horizontal layers (`controllers/`, `mappers/`, `presenters/`).
4. **Testing Strategy (Zero Mocks for I/O)**:
   - **Unit tests**: ONLY for pure, deterministic code with **zero I/O** (e.g., `rsrdp-core` codecs, scaling math, path predicates, pure state transitions).
   - **Integration / E2E tests**: Required for anything involving I/O (filesystem, TCP/TLS, Tokio channels, clipboard, UI runtime). Never create mock traits or fake transports to unit-test I/O; test real flows using temp directories, live loopback `ironrdp-server` endpoints, and `App::headless_runtime`.
5. **Pragmatic Simplicity (No Ivory-Tower Code)**: Write clear, concise, straightforward Rust. Avoid macro DSLs, speculative generics, deep trait hierarchies, or `FactoryAdapter` ceremony. Only implement traits required by external crate boundaries (e.g., `RdpdrBackend`, `CliprdrBackend`).

## Verification Commands
Run after every change and before completing any phase:
```sh
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Headless UI snapshot & layout/a11y tree inspection (once rsrdp-app is built)
cargo run -p rsrdp-app -- --scene wireframe-default --snap /tmp/opencode/hub.png --settle
cargo run -p rsrdp-app -- --scene wireframe-default --tree /tmp/opencode/hub.json --settle
```

## Critical Protocol & Rune Guardrails
- **Dependency Pins**: Keep every `rune*` git dependency on the single pinned `rev` (`080b6271e3f0d3e15b2d7c0a718265217a6a8084`) and every `ironrdp*` git dependency on `148a65df2f089d6ee436b2519f02b5dbb81ea157` (see `specs/20261223T0945-initial.md` §2).
- **`RDPDR` Requires `RDPSND` + Pre-Config**: Always attach silent `NoopRdpsndBackend` (`"rdpsnd"`) alongside `"rdpdr"` (`[MS-RDPEFS] Appendix A<1>`) and call `Rdpdr::with_drives(Some(initial_drives))` before capability negotiation so mid-session `add_dynamic_drive` / `remove_drive` works.
- **`MS-RDPEDISP` Dynamic Resize**: Debounce resize events by `200ms`, round dimensions to **even** numbers (`w & !1`, `h & !1`), and clamp to `200..=8192`.
- **Rune Layout & Idle Rules**:
  - Put `.min_h(0.0)` on every flex column ancestor above a `.scroll_y()` viewport inside a height-bounded parent (`.h_full()`), and opt into `.truncate()` / `.shrink()` explicitly (`flex-shrink` defaults to `0`).
  - Call `rune::prewarm_gpu()` first in `main`, defer I/O startup to `App::on_ready`, update framebuffers via `rune::Pixels`, and ensure `App::poll` returns `false` when idle.
  - Release all pressed remote scancodes whenever a desktop pane loses focus or triggers `Ctrl+Alt+Home`.
