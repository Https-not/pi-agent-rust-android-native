//! Shared platform-identity utilities.
//!
//! Provides OS name, architecture, and client identity strings used by
//! provider request builders. Centralises the mapping from Rust's
//! `std::env::consts` values to the provider-expected naming conventions
//! (e.g. `darwin` instead of `macos`, `arm64` instead of `aarch64`).

#[cfg(any(target_os = "android", test))]
use std::ffi::OsString;
use std::path::Path;
#[cfg(any(target_os = "android", test))]
use std::path::PathBuf;

/// Crate version baked in at compile time.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Unix read permission bit within an owner/group/other mode class.
pub(crate) const UNIX_ACCESS_READ: u32 = 0o4;
/// Unix write permission bit within an owner/group/other mode class.
pub(crate) const UNIX_ACCESS_WRITE: u32 = 0o2;
/// Unix search/execute permission bit within an owner/group/other mode class.
pub(crate) const UNIX_ACCESS_SEARCH: u32 = 0o1;

#[cfg(unix)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct EffectiveUnixIdentity {
    euid: u32,
    egid: u32,
    supplementary_groups: Vec<u32>,
}

#[cfg(unix)]
impl EffectiveUnixIdentity {
    fn current() -> std::io::Result<Self> {
        let supplementary_groups = rustix::process::getgroups()
            .map_err(std::io::Error::from)?
            .into_iter()
            .map(rustix::process::Gid::as_raw)
            .collect();
        Ok(Self {
            euid: rustix::process::geteuid().as_raw(),
            egid: rustix::process::getegid().as_raw(),
            supplementary_groups,
        })
    }

    fn mode_shift(&self, owner_uid: u32, owner_gid: u32) -> u32 {
        if self.euid == owner_uid {
            6
        } else if self.egid == owner_gid || self.supplementary_groups.contains(&owner_gid) {
            3
        } else {
            0
        }
    }
}

/// Effective Unix identity captured for one filesystem-policy operation.
///
/// Callers that validate many paths should create one context per operation so
/// supplementary groups are fetched once, without caching credentials across
/// later operations where the process identity may have changed.
#[derive(Debug, Clone)]
pub(crate) struct EffectiveModeAccessContext {
    #[cfg(unix)]
    identity: EffectiveUnixIdentity,
}

impl EffectiveModeAccessContext {
    pub(crate) fn current() -> std::io::Result<Self> {
        #[cfg(unix)]
        {
            Ok(Self {
                identity: EffectiveUnixIdentity::current()?,
            })
        }

        #[cfg(not(unix))]
        {
            Ok(Self {})
        }
    }

    pub(crate) fn ensure(
        &self,
        metadata: &std::fs::Metadata,
        path: &Path,
        required: u32,
        operation: &str,
    ) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;

            if required & !0o7 != 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("invalid Unix access mask {required:#o}"),
                ));
            }

            let shift = self.identity.mode_shift(metadata.uid(), metadata.gid());
            let selected = (metadata.mode() >> shift) & 0o7;
            if selected & required != required {
                let class = match shift {
                    6 => "owner",
                    3 => "group",
                    _ => "other",
                };
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "Permission denied: Unix {class} mode class {:04o} on {} does not allow {operation}",
                        metadata.mode() & 0o7777,
                        path.display()
                    ),
                ));
            }
        }

        #[cfg(not(unix))]
        {
            let _ = (metadata, path, required, operation);
        }

        Ok(())
    }
}

/// Enforce the Unix permission class selected for the effective process identity.
///
/// Unix selects exactly one class in owner, group, other order; permissions from
/// separate classes are never combined. UID 0 intentionally follows the same
/// selection here instead of applying the kernel's discretionary-access bypass.
/// That keeps tool/session/extension policy deterministic under privileged and
/// unprivileged test runners. The subsequent real filesystem operation remains
/// authoritative for ACLs, mount policy, and filesystem races.
pub(crate) fn ensure_effective_mode_access(
    metadata: &std::fs::Metadata,
    path: &Path,
    required: u32,
    operation: &str,
) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;

        if required & !0o7 != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("invalid Unix access mask {required:#o}"),
            ));
        }

        let mode = metadata.mode();
        if [0, 3, 6]
            .into_iter()
            .all(|shift| ((mode >> shift) & 0o7) & required == required)
        {
            return Ok(());
        }
    }

    EffectiveModeAccessContext::current()?.ensure(metadata, path, required, operation)
}

// ---------------------------------------------------------------------------
// OS
// ---------------------------------------------------------------------------

/// Return the OS name in the format most providers expect.
///
/// Maps Rust's `std::env::consts::OS`:
///   - `"macos"` → `"darwin"`
///   - everything else passed through (`"linux"`, `"windows"`, …)
#[inline]
pub fn os_name() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    }
}

// ---------------------------------------------------------------------------
// Architecture
// ---------------------------------------------------------------------------

/// Return the architecture name in the format most providers expect.
///
/// Maps Rust's `std::env::consts::ARCH`:
///   - `"aarch64"` → `"arm64"`
///   - `"x86_64"`  → `"amd64"`
///   - everything else passed through
#[inline]
pub fn arch_name() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        other => other,
    }
}

// ---------------------------------------------------------------------------
// Composite helpers
// ---------------------------------------------------------------------------

/// `"{os}/{arch}"` — e.g. `"linux/amd64"`, `"darwin/arm64"`.
pub fn platform_tag() -> String {
    format!("{}/{}", os_name(), arch_name())
}

/// Canonical Pi User-Agent: `"pi_agent_rust/{version}"`.
pub fn pi_user_agent() -> String {
    format!("pi_agent_rust/{VERSION}")
}

/// Canonical Pi User-Agent with an additional component:
/// `"pi_agent_rust/{version} {extra}"`.
pub fn pi_user_agent_with(extra: &str) -> String {
    format!("pi_agent_rust/{VERSION} {extra}")
}

// ---------------------------------------------------------------------------
// Clipboard (Termux:API)
// ---------------------------------------------------------------------------

/// Resolve the command path for a Termux:API clipboard helper.
///
/// Termux installs the API tools (`termux-clipboard-set`, `termux-clipboard-get`)
/// under `$PREFIX/bin`. When `$PREFIX` is set and the tool exists there, that
/// absolute path is returned; otherwise the bare tool name is returned and the
/// OS `PATH` lookup applies. Never returns an empty command.
#[cfg(any(target_os = "android", test))]
pub(crate) fn termux_clipboard_tool_path(tool: &str, prefix: Option<&OsString>) -> PathBuf {
    if let Some(prefix) = prefix {
        let candidate = Path::new(prefix).join("bin").join(tool);
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from(tool)
}

/// Strip the single trailing line ending Termux:API appends to
/// `termux-clipboard-get` output (`\n`, or `\r\n`). All other whitespace is
/// preserved.
#[cfg(any(target_os = "android", test))]
pub(crate) fn strip_termux_clipboard_line_ending(mut text: &str) -> &str {
    if let Some(stripped) = text.strip_suffix('\n') {
        text = stripped;
        text = text.strip_suffix('\r').unwrap_or(text);
    }
    text
}

/// Write `text` to the Android system clipboard through Termux:API
/// (`termux-clipboard-set`). Text is piped on stdin, matching the tool's
/// contract. Returns a description of the failure when the `termux-api`
/// package is missing or the tool exits non-zero.
#[cfg(target_os = "android")]
pub(crate) fn termux_set_clipboard(text: &str) -> Result<(), String> {
    let tool =
        termux_clipboard_tool_path("termux-clipboard-set", std::env::var_os("PREFIX").as_ref());
    let mut child = std::process::Command::new(&tool)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|err| format!("could not run {}: {err}", tool.display()))?;
    {
        use std::io::Write;
        if let Err(err) = child
            .stdin
            .take()
            .expect("stdin is piped")
            .write_all(text.as_bytes())
        {
            let _ = child.kill();
            return Err(format!("failed to send text to {}: {err}", tool.display()));
        }
    }
    let status = child
        .wait()
        .map_err(|err| format!("failed to wait for {}: {err}", tool.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} exited with {status}", tool.display()))
    }
}

/// Read the Android system clipboard through Termux:API (`termux-clipboard-get`).
///
/// Returns `None` when the `termux-api` package is missing, the tool fails, or
/// the clipboard holds no text.
#[cfg(target_os = "android")]
pub(crate) fn termux_get_clipboard() -> Option<String> {
    let tool =
        termux_clipboard_tool_path("termux-clipboard-get", std::env::var_os("PREFIX").as_ref());
    let output = std::process::Command::new(&tool).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let trimmed = strip_termux_clipboard_line_ending(&text);
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

// ---------------------------------------------------------------------------
// Page size
// ---------------------------------------------------------------------------

/// Runtime memory page size in bytes (Linux and Android).
///
/// Android devices can use 16 KiB (and newer ones 64 KiB) pages, so scaling
/// `/proc/self/statm` page counts by a fixed 4096 misreports RSS on those
/// devices. The kernel exposes the real size as `AT_PAGESZ` in
/// `/proc/self/auxv` (entries are `{ type, value }` pairs of `usize`-sized
/// words on both 32- and 64-bit ABIs). Falls back to 4096 when auxv is
/// unreadable or the value is implausible. Safe code only — the crate
/// forbids `unsafe`, so `libc::sysconf` is not an option.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) fn runtime_page_size_bytes() -> usize {
    let Ok(auxv) = std::fs::read("/proc/self/auxv") else {
        return 4096;
    };
    page_size_from_auxv(&auxv).unwrap_or(4096)
}

/// Parse `AT_PAGESZ` out of a raw kernel auxiliary-vector dump.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn page_size_from_auxv(auxv: &[u8]) -> Option<usize> {
    const AT_PAGESZ: usize = 6;
    const AT_NULL: usize = 0;
    let word = std::mem::size_of::<usize>();
    let mut words = auxv.chunks_exact(word);
    while let (Some(ty), Some(val)) = (words.next(), words.next()) {
        let ty = auxv_word(ty);
        if ty == AT_NULL {
            return None;
        }
        if ty == AT_PAGESZ {
            let val = auxv_word(val);
            // Plausible page sizes are powers of two in [4 KiB, 64 KiB].
            return (val >= 4096 && val <= 65_536 && val.is_power_of_two()).then_some(val);
        }
    }
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[cfg(target_pointer_width = "64")]
fn auxv_word(bytes: &[u8]) -> usize {
    usize::from_ne_bytes(bytes.try_into().expect("64-bit auxv word is 8 bytes"))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[cfg(target_pointer_width = "32")]
fn auxv_word(bytes: &[u8]) -> usize {
    u32::from_ne_bytes(bytes.try_into().expect("32-bit auxv word is 4 bytes")) as usize
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn identity(euid: u32, egid: u32, supplementary_groups: &[u32]) -> EffectiveUnixIdentity {
        EffectiveUnixIdentity {
            euid,
            egid,
            supplementary_groups: supplementary_groups.to_vec(),
        }
    }

    #[cfg(unix)]
    #[test]
    fn unix_permission_mode_class_selection_is_owner_then_group_then_other() {
        assert_eq!(identity(1000, 2000, &[3000]).mode_shift(1000, 3000), 6);
        assert_eq!(identity(1000, 2000, &[3000]).mode_shift(4000, 2000), 3);
        assert_eq!(identity(1000, 2000, &[3000]).mode_shift(4000, 3000), 3);
        assert_eq!(identity(1000, 2000, &[3000]).mode_shift(4000, 5000), 0);
    }

    #[cfg(unix)]
    #[test]
    fn unix_permission_root_uses_selected_mode_class_without_dac_bypass() {
        let root = identity(0, 0, &[0]);
        assert_eq!(root.mode_shift(0, 1234), 6, "root-owned path uses owner");
        assert_eq!(root.mode_shift(1234, 0), 3, "root-group path uses group");
        assert_eq!(
            root.mode_shift(1234, 5678),
            0,
            "unowned path uses other even for UID 0"
        );
    }

    #[test]
    fn os_name_not_empty() {
        assert!(!os_name().is_empty());
    }

    #[test]
    fn arch_name_not_empty() {
        assert!(!arch_name().is_empty());
    }

    #[test]
    fn platform_tag_has_slash() {
        let tag = platform_tag();
        assert!(tag.contains('/'), "expected OS/ARCH, got: {tag}");
    }

    #[test]
    fn pi_user_agent_contains_version() {
        let ua = pi_user_agent();
        assert!(ua.starts_with("pi_agent_rust/"), "ua: {ua}");
        assert!(ua.contains(VERSION), "ua should contain version");
    }

    #[test]
    fn pi_user_agent_with_appends() {
        let ua = pi_user_agent_with("Antigravity/1.2.3");
        assert!(ua.starts_with("pi_agent_rust/"));
        assert!(ua.ends_with("Antigravity/1.2.3"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_os_name() {
        assert_eq!(os_name(), "linux");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_maps_to_darwin() {
        assert_eq!(os_name(), "darwin");
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn x86_64_maps_to_amd64() {
        assert_eq!(arch_name(), "amd64");
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn aarch64_maps_to_arm64() {
        assert_eq!(arch_name(), "arm64");
    }

    #[test]
    fn termux_clipboard_tool_path_prefers_prefix_bin() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let bin = tmp.path().join("bin");
        std::fs::create_dir(&bin).expect("create bin dir");
        let tool = bin.join("termux-clipboard-set");
        std::fs::write(&tool, "#!/bin/sh\n").expect("write tool stub");

        let prefix = tmp.path().as_os_str().to_owned();
        let resolved = termux_clipboard_tool_path("termux-clipboard-set", Some(&prefix));
        assert_eq!(resolved, tool);
    }

    #[test]
    fn termux_clipboard_tool_path_falls_back_to_bare_name_when_missing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let prefix = tmp.path().as_os_str().to_owned();
        let resolved = termux_clipboard_tool_path("termux-clipboard-set", Some(&prefix));
        assert_eq!(resolved, PathBuf::from("termux-clipboard-set"));
    }

    #[test]
    fn termux_clipboard_tool_path_without_prefix_uses_bare_name() {
        let resolved = termux_clipboard_tool_path("termux-clipboard-get", None);
        assert_eq!(resolved, PathBuf::from("termux-clipboard-get"));
    }

    #[test]
    fn strip_termux_clipboard_line_ending_preserves_content() {
        assert_eq!(strip_termux_clipboard_line_ending("hello\n"), "hello");
        assert_eq!(strip_termux_clipboard_line_ending("hello\r\n"), "hello");
        assert_eq!(
            strip_termux_clipboard_line_ending("  padded  \n"),
            "  padded  "
        );
        assert_eq!(strip_termux_clipboard_line_ending("plain"), "plain");
        assert_eq!(strip_termux_clipboard_line_ending("\n"), "");
        assert_eq!(strip_termux_clipboard_line_ending(""), "");
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn auxv_payload(entries: &[(usize, usize)]) -> Vec<u8> {
        let mut out = Vec::with_capacity(entries.len() * 2 * std::mem::size_of::<usize>());
        for (ty, val) in entries {
            out.extend_from_slice(&ty.to_ne_bytes());
            out.extend_from_slice(&val.to_ne_bytes());
        }
        out
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn page_size_from_auxv_reads_at_pagesz() {
        let auxv = auxv_payload(&[(25, 0x1234), (6, 16_384), (0, 0)]);
        assert_eq!(page_size_from_auxv(&auxv), Some(16_384));
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn page_size_from_auxv_stops_at_at_null() {
        // AT_NULL terminates the vector: a later AT_PAGESZ is not consulted.
        let auxv = auxv_payload(&[(6, 4096), (0, 0), (6, 16_384)]);
        assert_eq!(page_size_from_auxv(&auxv), Some(4096));

        let terminated = auxv_payload(&[(0, 0)]);
        assert_eq!(page_size_from_auxv(&terminated), None);
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn page_size_from_auxv_rejects_implausible_values() {
        for bad in [3usize, 0, 8191, 1 << 20] {
            let auxv = auxv_payload(&[(6, bad), (0, 0)]);
            assert_eq!(
                page_size_from_auxv(&auxv),
                None,
                "implausible page size {bad}"
            );
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn page_size_from_auxv_handles_truncated_and_missing() {
        // Odd trailing byte: chunks_exact drops it, no AT_PAGESZ found.
        let mut truncated = auxv_payload(&[(6, 4096)]);
        truncated.push(0);
        assert_eq!(page_size_from_auxv(&truncated), None);
        // Non-zero entry without AT_PAGESZ and without AT_NULL: None.
        assert_eq!(page_size_from_auxv(&auxv_payload(&[(3, 1)])), None);
        assert_eq!(page_size_from_auxv(&[]), None);
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn runtime_page_size_bytes_is_plausible_on_linux() {
        // The real /proc/self/auxv must yield a power-of-two page size ≥ 4 KiB.
        let size = runtime_page_size_bytes();
        assert!(
            size >= 4096 && size.is_power_of_two(),
            "unexpected page size {size}"
        );
    }
}
