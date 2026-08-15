# Android (Termux) Feature Matrix

Status matrix and native expectations for building `pi_agent_rust` on Android
via [Termux](https://termux.dev/) (and for the cross-build CI in
`.github/workflows/android.yml`).

**Policy: no silent feature loss.** Every feature is either buildable and
expected functional, explicitly compile-only, or explicitly unsupported with a
loud failure. Nothing is silently dropped.

## Status legend

| Status | Meaning |
| ------ | ------- |
| `supported` | Runtime smoke has passed on a real Android/Termux device for the stated feature set; CI also compiles it. |
| `compile-only` | In the CI matrix; the crate graph compiles for the target, but runtime is **not** claimed until the stated probe passes. |
| `unsupported` | Not in the matrix. Building it on Android fails explicitly (never a silent no-op). |

## Matrix

CI builds each row as a separate job in `.github/workflows/android.yml`,
linking against the Termux minimum API 24 (Android 7.0) and, for the default
builds, also API 35 (Android 15):

| Feature set        | `aarch64-linux-android` | `armv7-linux-androideabi` | `x86_64-linux-android` |
| ------------------ | ----------------------- | ------------------------- | ---------------------- |
| `default`          | **compile-only** (API 24, 35; device TUI/SQLite smoke pending) | **compile-only** (API 24; device smoke pending) | **compile-only** (API 24, 35; device smoke pending) |
| `+ image-resize`   | **compile-only** (API 24; device image smoke pending) | **compile-only** (API 24; device image smoke pending) | **compile-only** (API 24; device image smoke pending) |
| `+ wasm-host`      | **compile-only** (API 24) | not built (32-bit)      | **compile-only** (API 24) |
| `clipboard`        | unsupported             | unsupported             | unsupported            |
| `jemalloc`         | unsupported             | unsupported             | unsupported            |
| `full`             | unsupported             | unsupported             | unsupported            |

### Default feature set

`default = ["sqlite-sessions", "tui"]` (interactive TUI + SQLite session
store). Cross-compiled for all three targets; aarch64 and x86_64 additionally
at API 35 to prove the graph against the current Android libc/sysroot.

### `image-resize`

`image-resize = ["image"]` — pure-Rust `image` crate, no bionic/API coupling.
The matrix proves cross-compilation for all three targets; runtime image
handling remains compile-only until the device image smoke passes.

### `wasm-host` — compile-only until W^X probe

`wasm-host = ["dep:wasmtime"]` embeds the wasmtime component host.

- **64-bit only.** wasmtime's cranelift backend supports `x86_64`, `aarch64`,
  `s390x`, `riscv64` — no 32-bit target — so `armv7-linux-androideabi` is not
  built with this feature.
- **Compile-only.** CI proves the crate graph compiles; it cannot prove
  runtime behavior because wasmtime JITs code (cranelift) and needs to create
  executable memory pages on the fly. Android SELinux can deny anonymous
  `mprotect(PROT_EXEC)`/`mmap(PROT_EXEC)` for regular apps, and Termux runs as
  a regular app. wasmtime's own docs list Android as "supported but less well
  tested".
- **Acceptance gate:** `wasm-host` is promoted from `compile-only` to
  `supported` only after the on-device probe below passes and the result is
  recorded here.

#### On-device W^X probe

On a real device (Termux, `aarch64` preferred), with a `wasm-host` build:

1. `pi --version` must print the version and exit 0.
2. Start an interactive session and load a WASM extension (`docs/wit/extension.wit`
   defines the protocol), or otherwise exercise
   `WasmExtensionHost::new` → `Engine::new` → component instantiation.
3. Success criteria: engine creation and at least one component instantiation
   succeed; no `Operation not permitted` / `mprotect` / SIGBUS / SIGSEGV from
   executable-memory allocation.

Until a passing probe run is recorded, treat WASM extensions on Android as
unavailable. Without `wasm-host`, loading a WASM extension fails with the
existing explicit error `WASM extensions require the wasm-host feature`.

### `clipboard` and `full` — unsupported (feature), with a Termux:API text adapter

`clipboard = ["dep:arboard"]`; `full` includes `clipboard`.

- The `arboard` crate has no Android backend (upstream
  [1Password/arboard#56](https://github.com/1Password/arboard/issues/56)) and
  fails to compile for Android targets.
- `Cargo.toml` therefore declares `arboard` only under
  `[target.'cfg(not(target_os = "android"))'.dependencies]`. On Android the
  dependency is absent from the graph, so enabling `clipboard` (or `full`)
  fails **explicitly at compile time** — the `use arboard::…` sites cannot
  resolve — rather than silently dropping the feature.
- **Termux text-clipboard adapter (always compiled in on Android, no feature
  needed):** `/copy` writes via `termux-clipboard-set` and `Ctrl+V`'s
  image-paste action falls back to reading `termux-clipboard-get`
  (`crate::platform::termux_set_clipboard` / `termux_get_clipboard`, both
  gated `#[cfg(target_os = "android")]`). This requires the `termux-api`
  package and the Termux:API app; the tools resolve under `$PREFIX/bin` when
  `$PREFIX` is set, else via `PATH`.
- When the adapter tool is missing or fails, `/copy` prints an explicit status
  message and writes the text to a fallback file — never a silent no-op.
- Image paste remains unsupported on Android (needs `arboard`); only the text
  fallback exists.
- Revisit the `clipboard` feature when arboard lands an Android backend.

### `jemalloc`

`jemalloc` is unsupported on Android. The optional `tikv-jemallocator`
dependency is declared only for Linux and macOS, not Android; enabling the
feature therefore fails at compile time instead of silently selecting a
different allocator. Android uses the platform allocator.

`/share` also copies its generated viewer URL through the same Android
`termux-clipboard-set` adapter and reports success or failure in the final
share message. This side effect requires the Termux:API package and app; gist
creation itself remains independent of clipboard availability.

## API level policy

- Termux requires Android 7.0+ → **API 24** is the minimum supported API and
  the primary link target for every matrix row.
- **API 35** (Android 15) coverage on aarch64/x86_64 default builds proves the
  dependency graph against the current bionic libc.
- The per-API NDK clang wrappers (`aarch64-linux-android24-clang`,
  `aarch64-linux-android35-clang`, …) pin `-D__ANDROID_API__` and the bionic
  sysroot at link time; the same wrapper is used as `CC_<triple>` for C build
  scripts (rquickjs-sys, ring, tree-sitter, sqlite, …).

## CI workflow and artifact provenance

`.github/workflows/android.yml` (triggers: push/PR touching `Cargo.toml`,
`Cargo.lock`, `rust-toolchain.toml`, `src/**`, the workflow itself, or these
docs; manual `workflow_dispatch`):

1. `matrix-build` — one job per matrix row above. Installs NDK r27c
   (`27.2.12479018`), the pinned nightly from `rust-toolchain.toml`
   (`nightly-2026-07-05`), and runs
   `cargo build --release --locked --bin pi --target <target> [--features …]`.
   Because rquickjs-sys regenerates bindings via its `bindgen` feature on
   every Android target, each job exports
   `BINDGEN_EXTRA_CLANG_ARGS_<TARGET>` (`--target=<clang-triple><api>
   --sysroot=<ndk-bionic-sysroot>`) and points `LIBCLANG_PATH` at the NDK's
   own `libclang.so`, and a pre-build step asserts both are set — a missing
   value would silently generate host-ABI bindings (wrong `size_t`/struct
   layout on 32-bit armv7), so the job fails instead.
2. `matrix-summary` — merges every per-entry manifest into one
   `android-matrix-summary.json` artifact, rejecting any entry that omits
   bindgen provenance.

Artifacts (per entry): the `pi` binary plus
`android-build-manifest-<target>-api<api>-<features>.json` (schema
`pi.android.build_manifest.v1`) containing:

- repo (from `${GITHUB_REPOSITORY}`), workflow, `run_id`/`run_number`/
  `run_attempt`, `ref`, `sha`
- `target`, `android_api`, `ndk_version`, `features`, `feature_flags`,
  `build_command`
- `runtime_status` (`compile-only …` for every matrix entry until its device
  smoke gate passes) and `clipboard` exclusion reason
- `bindgen`: `env_var`, `clang_args`, `libclang_path` — the exact
  cross-target bindgen invocation, recorded as provenance
- `source_blobs`: git blob OIDs of `Cargo.toml`, `Cargo.lock`,
  `rust-toolchain.toml`, and the workflow itself
- `rustc` version/metadata, `built_at` (RFC 3339 UTC)
- `binary`: name, path, size, sha256, `elf_machine` (from `readelf -h`)

The summary artifact (schema `pi.android.matrix_summary.v1`) lists every entry
with the same provenance, so a consumer can verify which commit, toolchain,
NDK, API level, and feature set produced any binary.

- `clipboard` feature (arboard) on device: blocked on upstream arboard
  Android backend (1Password/arboard#56). Text clipboard works through the
  Termux:API adapter instead; image paste remains unavailable.
- `wasm-host` runtime on device: blocked on the W^X probe above.
- `full` is not a valid Android feature set (contains `clipboard`).

## Current verification boundary

Current repository evidence proves source-level Android handling, Cargo feature
gating, CI target configuration, and lightweight metadata/YAML checks. It does
**not** promote any matrix row to `supported`. These device gates remain open:

| Gate | Required evidence |
| ---- | ----------------- |
| Default binary | Real Termux `pi --version`, TUI/PTY render, SQLite session create/resume |
| Image resize | Real Termux image attachment and resize with `image-resize` build |
| Termux clipboard | `termux-clipboard-set/get` success and explicit failure fallback |
| Agent loop | Local provider or credentialed provider, tool call, timeout, cancel, subprocess cleanup |
| OAuth/browser | `termux-open-url`, callback/manual paste, `auth.json` persistence with mode `0600` |
| Extensions | QuickJS load, filesystem policy, native process policy, package install |
| WASM | `wasm-host` build, engine creation, component instantiation, no W^X failure |
| Mobile resilience | PTY resize/suspend, screen-off run, memory pressure, network loss |

Until each relevant gate has a recorded device result, status remains
`compile-only` or `unsupported`; no full Android runtime claim is made.

### Observed device smoke (2026-08-15)

An existing `aarch64-linux-android24` artifact was exercised in Termux:

- ELF: Android 24 PIE, AArch64, interpreter `/system/bin/linker64`;
- SHA-256: `050d8e27465c15132296517c0bf8e4f0ebcc8b3a3dddcc0d4716b0870e7ed81f`;
- `pi --version`, `pi --help`, `pi --list-providers`,
  `pi --explain-extension-policy`, and `pi config --show` exited successfully;
- `config --show` reported valid configuration and resolved app-private Termux
  paths; it also emitted a package provenance warning, which remained visible.
- `pi --list-models` failed in this harness with `auth.json parent directory:
  Permission denied (os error 13)`; this is a filesystem/runtime quirk, not
  evidence that OAuth persistence works on a standard Termux installation.
An explicit `PI_CODING_AGENT_DIR` pointing at a newly created writable probe
directory produced the same permission error in this harness. The source
resolver honors this override (`src/config.rs:1100-1112`); the failure is
therefore classified as harness filesystem policy, not as proof of an Android
path-resolution defect.

The smoke binary is an existing artifact, not a build of the current working
tree. Its version timestamp and SHA-256 are recorded for provenance; source
changes made after that artifact (including the Android feature guards and
`/share` clipboard path) require a fresh Android build before runtime claims
about those changes can be made.
The wrapper installer was also exercised with this artifact and matching SHA-256:
the checksum passed, Android ELF validation passed, and installation completed
into a writable Termux-style `bin` directory. This verifies distribution
verification/install mechanics, not the runtime gates listed above.

Negative distribution probes also passed on 2026-08-15:

- an all-zero expected SHA was rejected with a SHA-256 mismatch;
- a synthetic ELF64 with the wrong machine (`0x003e`) was rejected as not
  AArch64 before installation.

These checks prove installer fail-closed integrity and architecture gates only;
they do not verify AI, TUI, extension, or mobile-resilience behavior.

An attempted `printf '{"type":"get_state"}' | pi --mode rpc` probe against
the existing artifact produced no response before the 30-second harness timeout;
the process was then absent. RPC runtime behavior is therefore unverified, not
classified as a pass or failure. The protocol requires an `id` field per
`docs/rpc.md:18-22`; a follow-up probe must use a fully formed request and a
real Termux environment.
The corrected request with `id` also timed out after 5 seconds without a
response and emitted no stderr. This remains an open RPC runtime gate; no
protocol failure is inferred because the artifact predates the current tree and
the harness has restricted auth/filesystem state.

The Termux environment used for smoke work resolved `bash`, `sh`,
`termux-clipboard-get`, `termux-clipboard-set`, `termux-open-url`, `node`,
`npm`, `fd`, `rg`, `git`, `tmux`, and `script` on `PATH`. A read-only
`termux-clipboard-get` probe exited 0 with an empty clipboard. No write probe
was run to avoid changing the user's clipboard; Pi's adapter remains a
device-dependent gate.
`pi doctor --format json` ran against the existing artifact and returned exit 1:
13 pass, 16 warn, 7 info, and 3 fail findings. The auth failure is the known
`auth.json` filesystem restriction. Two swarm/resource-governor failures report
missing `CARGO_TARGET_DIR`, `TMPDIR` outside the expected root, and unavailable
Android cgroup/CPU/NUMA metadata; these are operator/swarm diagnostics, not
evidence that native CLI startup failed. The full JSON is retained as the probe
artifact outside the repository.
Within the same doctor output, Termux shell probes passed for `bash`, `sh`,
`git`, `rg`, `fd`, and `gh`; sessions reported 500 checked and 0 corrupt.
The packages directory warning is non-fatal and has the documented mkdir
remediation.
This proves basic native startup and headless CLI paths only. It does not
promote the default matrix row: TUI/PTY, agent turns, clipboard side effects,
OAuth persistence, extensions, WASM, and mobile resilience remain unverified.


The source test gate for Bash process-tree timeout/cancel cleanup is enabled for
both Linux and Android (`src/tools.rs`); execution on Android still requires a
target build/test run. This closes a coverage gap without claiming the runtime
gate passed.

RPC Bash process-tree cancellation coverage is also compiled for Linux and
Android (`src/rpc.rs`). As with the tool timeout tests, the Android target test
must still execute on an Android build before the cancellation gate is promoted.

The extension temporary-root boundary test is now compiled for Linux and
Android (`src/extensions_js.rs`), covering registered temp roots and denial of
unregistered `/tmp` paths. Android execution still requires the target test
lane; this is coverage expansion, not runtime certification.
### Fresh GitHub Actions artifact (2026-08-15)

Build policy was switched to GitHub Actions for Android cross-compilation.
Workflow run `31883132989` (`Https-not/pi-agent-rust-android`) completed
successfully in 5m47s using the wrapper's pinned Android build. Artifact
provenance:

- upstream source ref: `b344bb3f00ade453ae6fd51a3f843888d1bdd28f`;
- target: `aarch64-linux-android24`;
- checksum verification passed on this device;
- artifact SHA-256: `aec3d95c95964f5af645035b9b0ee40dfa6e4a6a0b9df93e204580e06c10ee35`;
- `smoke-termux.sh` passed on this device: Android ELF, `--version`, and
  `--help`.

The smoke remains readiness-only. It does not certify the current native fork's
uncommitted source edits, because the wrapper workflow builds upstream source;
the full runtime gates above remain open.

The successful Actions run validates the wrapper's upstream build, not this
native fork's uncommitted modifications. The native fork remote currently has
no published Android workflow run; a future native-fork run must first publish
the current commit, then download its artifact and repeat the same device smoke
and feature probes.

On that same fresh Actions artifact, `--list-providers`,
`--explain-extension-policy`, and `config --show` exited successfully on the
device. `config --show` kept a package provenance warning visible; it did not
convert the warning into a false success claim.

Additional target coverage is enabled for Android in the source tests:
`tests/e2e_rpc.rs` background-child abort, `tests/ext_memory_stress.rs`
`/proc/self/statm` readability, `src/tools.rs` bounded-output drain, and the
RPC/extension/process tests listed above. These require a GitHub Actions target
test job to execute; local verification here intentionally does not build.