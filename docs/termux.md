# Android (Termux) Notes

Pi can run on Android via [Termux](https://termux.dev/), but some features are limited by the
mobile environment. The authoritative feature/status matrix is
[docs/android-feature-matrix.md](android-feature-matrix.md) — read it before building.

## Prerequisites

1. Install **Termux** from F-Droid or GitHub (the Play Store build is deprecated).
   Termux requires **Android 7.0 (API level 24) or newer**.
2. In Termux:
   ```bash
   pkg update && pkg upgrade
   pkg install git
   ```

## Installing

Two routes:

- **On-device (Termux) build** — needs the Rust toolchain (the `rust` package
  is usually close to current; CI pins the exact nightly from
  `rust-toolchain.toml`, and `rustup` works on Termux if you need that exact
  toolchain):
  ```bash
  pkg install rust git binutils
  cargo build --release --locked --bin pi
  # optional: image-resize
  cargo build --release --locked --bin pi --features image-resize
  # `clipboard` / `full` are NOT buildable on Android (see Clipboard below);
  # `wasm-host` is compile-only until the W^X probe passes (see below).
  install -m755 target/release/pi "$PREFIX/bin/pi"
  ```
- **CI artifacts** — every `.github/workflows/android.yml` run uploads
  `pi-<target>-api<api>-<features>` binaries plus a provenance manifest; copy
  the one matching your device (`aarch64-linux-android` for most phones) to
  `$PREFIX/bin`. Building on a desktop and copying the binary over is also
  fine.

## Feature matrix (summary)

The Android CI matrix builds three feature sets separately, per target
(`aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android`)
and API level (24 = Termux minimum, 35 = current Android):

| Feature set                | Android status                                                       |
| -------------------------- | -------------------------------------------------------------------- |
| `default`                  | **Compile-only**; device TUI/SQLite smoke still required.       |
| `default + image-resize`   | **Compile-only**; device image smoke still required.             |
| `default + wasm-host`      | **Compile-only** until an on-device W^X probe passes (see below).    |
| `clipboard`                | **Not supported.** Enabling it on Android fails at compile time.     |
| `jemalloc`                 | **Not supported.** Enabling it fails at compile time; default uses platform allocator. |
| `full`                     | **Not supported on Android** (includes `clipboard`).                 |

Build on-device with e.g.:

```bash
# default
cargo build --release --locked --bin pi

# image-resize
cargo build --release --locked --bin pi --features image-resize
```

## Networking

Pi's built-in HTTP client keeps the bundled **webpki (Mozilla) root store** as the default
trust anchor — it does not read the Android/Termux OS trust store and does not honor
OpenSSL-style `SSL_CERT_FILE` / `REQUESTS_CA_BUNDLE` / `CURL_CA_BUNDLE` / `SSL_CERT_DIR`
env vars (if one of those is set, Pi warns about it once at startup).

### Custom CA bundle (corporate proxies, self-hosted gateways)

To trust an extra CA (e.g. a corporate MITM proxy or a self-hosted gateway certificate),
point `PI_HTTP_CA_BUNDLE` at a PEM bundle of CA certificates:

```bash
export PI_HTTP_CA_BUNDLE=/data/data/com.termux/files/home/.certs/corp-ca.pem
```

- The bundle is merged **on top of** the bundled webpki roots; nothing is replaced.
- Every certificate must assert `BasicConstraints CA:TRUE` — a self-signed leaf is
  rejected with a warning, never silently trusted.
- A missing/unreadable bundle fails loudly with a TLS configuration error.
- The bundle is loaded once per process; restart Pi after changing it.

### Forward proxy

Pi honors the standard `HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY` / `NO_PROXY` env vars
(uppercase wins over lowercase):

```bash
export HTTPS_PROXY=http://user:password@proxy.local:3128
export NO_PROXY=localhost,127.0.0.1,::1
```

- HTTPS targets use an HTTP `CONNECT` tunnel; TLS handshake and certificate
  verification stay bound to the *target* host, so the proxy never sees plaintext.
- Plain HTTP targets use absolute-form request targets (RFC 9110 §7.1.1) with a
  `Proxy-Authorization: Basic` header when the proxy URL carries credentials.
- Loopback targets (`localhost`, `127.0.0.1`, `::1`) never route through a proxy, so
  local Ollama / LM Studio providers keep working even with a global `HTTPS_PROXY`.
- Proxy URLs must be `http://[user:pass@]host:port`. `https://` and `socks5://`
  proxy schemes are **not** supported by the built-in client: when a proxy is
  explicitly configured but malformed or unsupported, Pi **fails closed** with a
  loud error instead of silently connecting directly. Direct connection happens
  only when no proxy applies (absent env var, `NO_PROXY` match, or loopback
  target).
- The proxy is consulted per request; no restart is needed after changing these vars.

## OAuth login

`/login <provider>` in the interactive TUI supports browser-based OAuth
(`anthropic`, `google-antigravity`), device flows (RFC 8628:
`github-copilot`, `kimi-for-coding`), and extension-registered providers.
Credentials are stored in `auth.json` and refreshed automatically.

On Android, browser flows hand the authorization URL to the Android intent
resolver via `termux-open-url` (part of `termux-api`) when the tool is on
`PATH`; the URL is always printed as well, so you can open it manually. Device
flows print a verification URL and code to enter in any browser.

```bash
pkg install termux-api   # provides termux-open-url for browser flows
```

## Clipboard Support

Two distinct mechanisms — do not confuse them:

1. **`clipboard` feature (the `arboard` crate) — unsupported on Android.** The
   `arboard` crate has no Android backend
   ([1Password/arboard#56](https://github.com/1Password/arboard/issues/56)), so
   it is excluded from the Android dependency graph in `Cargo.toml`. Enabling
   `clipboard` (or `full`, which includes it) when building for Android fails
   **explicitly at compile time**; the feature is never silently dropped.

2. **Termux:API text-clipboard adapter (compiled in on Android, no feature
   needed).** Pi talks to the Android system clipboard through the
   `termux-api` package:

   - `/copy` and the other copy flows write via `termux-clipboard-set`
     (`crate::platform::termux_set_clipboard`).
   - `Ctrl+V` (image-paste action) falls back to inserting clipboard text read
     via `termux-clipboard-get` (`crate::platform::termux_get_clipboard`).
   - Install the tool and the Android app:
     ```bash
     pkg install termux-api
     ```
     (install the "Termux:API" app from F-Droid/GitHub too). The tools resolve
     under `$PREFIX/bin` when `$PREFIX` is set, otherwise via `PATH`.
   - When the tool is missing or fails, `/copy` prints an explicit status
     message and writes the text to a fallback file — never a silent no-op.
   - Image *paste* itself remains unsupported (that needs `arboard`); only the
     text fallback path exists on Android.

## WebAssembly host (`wasm-host`)

The `wasm-host` feature embeds [wasmtime](https://wasmtime.dev/). On Android it
is **compile-only**: CI builds prove the crate graph compiles for
`aarch64-linux-android` and `x86_64-linux-android` (64-bit only — wasmtime's
cranelift backend has no 32-bit target), but **runtime behavior is unverified**
until an on-device W^X probe passes.

Why: cranelift creates executable memory pages on the fly (W^X: write-xor-execute).
Android SELinux can block anonymous `mprotect(PROT_EXEC)` for regular apps
(Termux runs as a regular app), so the JIT may fail at runtime even though the
build succeeds. wasmtime officially lists Android as "supported but less well
tested". Until a probe passes on a real device, treat `wasm-host` builds as
compile-only and do not rely on WASM extensions on Android.

See [docs/android-feature-matrix.md](android-feature-matrix.md) for the probe
procedure and current status. Building without `wasm-host` keeps the existing
explicit error — `WASM extensions require the wasm-host feature` — when a
WASM extension is loaded.

## Terminal Quirks

- If arrow keys or shortcuts misbehave, configure the **extra keys row** in Termux settings.
- Some terminals send `Ctrl+Enter` instead of `Shift+Enter` for “insert newline” behavior.

## Storage

- Sessions live in `~/.pi/agent/sessions`.
- To access shared storage (Downloads/Documents), run once:
  ```bash
  termux-setup-storage
  ```
- Keep sessions on app-private storage: SQLite WAL + `flock` locking do not
  behave on FUSE-backed shared storage (e.g. `/sdcard`).

## Troubleshooting

### Clipboard not working

The Termux:API adapter needs the tool and the app:
`pkg install termux-api` (and install "Termux:API" from F-Droid/GitHub), then
restart Pi. If the tool is missing or fails, `/copy` prints an explicit status
message with the fallback file path — the text is never silently dropped.
Image paste itself is unsupported on Android (needs `arboard`); only the text
fallback exists.

### Permission denied for shared storage

Run once to grant storage permissions:
```bash
termux-setup-storage
```
