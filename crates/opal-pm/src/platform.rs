//! npm's `os`, `cpu` and `libc` constraints, matched against a host.
//!
//! A package that declares `"os": ["darwin"]` cannot run on Linux, and npm
//! skips it rather than installing it. Without this, every platform variant of
//! a native optional dependency resolves and downloads: `@next/swc-*` alone
//! came to 714M on a Linux host where npm installs one binary.
//!
//! The host is a value, not a `cfg!`, for two reasons: the filter runs when a
//! tree is planned rather than when it is resolved, so `opal.lock` stays
//! portable across platforms — and a test can ask what a macOS host would
//! install without being one.

use std::fmt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// npm's vocabulary for a host: `process.platform` and `process.arch`, and on
/// Linux the C library, `glibc` or `musl`.
#[derive(Clone)]
pub struct Platform {
    os: String,
    cpu: String,
    /// `None` inside when it isn't known. Found out when it is first asked
    /// for, which most installs never do: it takes a process to find out.
    libc: Arc<Libc>,
}

#[derive(Default)]
struct Libc {
    found: OnceLock<Option<String>>,
    looking: AtomicBool,
}

impl Libc {
    fn known(libc: Option<&str>) -> Arc<Self> {
        Arc::new(Self {
            found: OnceLock::from(libc.map(str::to_string)),
            looking: AtomicBool::new(true),
        })
    }
}

impl fmt::Debug for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} {:?}", self.os, self.cpu, self.libc.found.get())
    }
}

impl Platform {
    /// A host whose C library isn't known, and so rules nothing out.
    pub fn new(os: impl Into<String>, cpu: impl Into<String>) -> Self {
        Self {
            os: os.into(),
            cpu: cpu.into(),
            libc: Libc::known(None),
        }
    }

    #[must_use]
    pub fn with_libc(mut self, libc: &str) -> Self {
        self.libc = Libc::known(Some(libc));
        self
    }

    /// This host, without what only another process can say about it.
    #[must_use]
    pub fn without_libc(&self) -> Self {
        Self::new(self.os.clone(), self.cpu.clone())
    }

    /// This machine, in npm's spelling.
    pub fn host() -> Self {
        let mut host = Self::new(
            host_os(std::env::consts::OS),
            host_cpu(std::env::consts::ARCH),
        );
        if host.os == LINUX {
            host.libc = Arc::default();
        }
        host
    }

    pub fn os(&self) -> &str {
        &self.os
    }

    pub fn cpu(&self) -> &str {
        &self.cpu
    }

    /// The C library, which the first call may have to wait to find out.
    pub fn libc(&self) -> Option<&str> {
        self.libc.found.get_or_init(detect_libc).as_deref()
    }

    /// Starts finding out the C library, for a caller about to need it.
    pub fn find_libc(&self) {
        if !self.libc.looking.swap(true, Ordering::Relaxed) {
            let libc = Arc::clone(&self.libc);
            std::thread::spawn(move || {
                libc.found.get_or_init(detect_libc);
            });
        }
    }

    /// Whether a package declaring these constraints can run here. One whose
    /// `libc` isn't known is taken to have none, and so is a host's.
    pub fn supports(&self, os: &[String], cpu: &[String], libc: Option<&[String]>) -> bool {
        satisfies(&self.os, os)
            && satisfies(&self.cpu, cpu)
            && libc.is_none_or(|libc| self.supports_libc(libc))
    }

    pub fn supports_libc(&self, libc: &[String]) -> bool {
        libc.is_empty() || self.libc().is_none_or(|host| satisfies(host, libc))
    }

    /// Why a package was skipped, for the install report.
    pub fn rejection(&self, os: &[String], cpu: &[String], libc: Option<&[String]>) -> String {
        let mut reasons = Vec::new();
        if !satisfies(&self.os, os) {
            reasons.push(format!("os {} (host is {})", os.join(","), self.os));
        }
        if !satisfies(&self.cpu, cpu) {
            reasons.push(format!("cpu {} (host is {})", cpu.join(","), self.cpu));
        }
        // Asked only of a package nothing else rules out, as `supports` does.
        if reasons.is_empty()
            && let Some(libc) = libc
            && let Some(host) = self.libc()
            && !satisfies(host, libc)
        {
            reasons.push(format!("libc {} (host is {host})", libc.join(",")));
        }
        format!("requires {}", reasons.join(" and "))
    }
}

const LINUX: &str = "linux";
const GLIBC: &str = "glibc";
const MUSL: &str = "musl";

/// Whether a package with these constraints may also have one on `libc`.
///
/// The field is about binaries built for Linux, and a package of those says
/// it is for Linux. Every other package is taken at having none, because
/// finding out takes a request: the metadata an install reads leaves `libc`
/// out ([`crate::registry::Registry::libc`]).
pub fn may_need_libc(os: &[String], cpu: &[String]) -> bool {
    (!os.is_empty() || !cpu.is_empty()) && satisfies(LINUX, os)
}

/// Which C library packages will be loaded with, or `None` if nothing says.
///
/// Node is asked first, because it is Node that will load them, and it need
/// not be built for the C library the system uses. `ldd` is part of the
/// system's own. The musl loader comes last: a glibc system has one too once
/// its `musl` package is installed.
fn detect_libc() -> Option<String> {
    node_libc()
        .or_else(ldd_libc)
        .or_else(loader_libc)
        .map(str::to_string)
}

/// Prints the C library Node's report names. glibc has a version in it, and
/// musl shows as the loader among the libraries in use. Looking up the
/// network's interfaces is most of what a report costs, and is left out.
const NODE_REPORT: &str = "process.report.excludeNetwork = true;
const { header, sharedObjects } = process.report.getReport();
if (header.glibcVersionRuntime) console.log('glibc');
else if (sharedObjects.some((path) => /(ld-musl-|libc\\.musl-)/.test(path))) console.log('musl');";

fn node_libc() -> Option<&'static str> {
    // What the user has Node do at startup is not for this.
    let output = output_of(
        Command::new("node")
            .env_remove("NODE_OPTIONS")
            .args(["-e", NODE_REPORT]),
    )?;
    [GLIBC, MUSL]
        .into_iter()
        .find(|libc| output.trim() == *libc)
}

fn ldd_libc() -> Option<&'static str> {
    libc_of_ldd(&output_of(Command::new("ldd").arg("--version"))?)
}

/// glibc's `ldd` names it in the first line, however the distribution words
/// the rest. musl's has no `--version`, and says what it is in complaining.
fn libc_of_ldd(output: &str) -> Option<&'static str> {
    let output = output.to_ascii_lowercase();
    if output.contains(MUSL) {
        Some(MUSL)
    } else if ["glibc", "gnu libc", "gnu c library"]
        .iter()
        .any(|name| output.contains(name))
    {
        Some(GLIBC)
    } else {
        None
    }
}

fn loader_libc() -> Option<&'static str> {
    std::fs::read_dir("/lib")
        .ok()?
        .flatten()
        .any(|entry| entry.file_name().to_string_lossy().starts_with("ld-musl-"))
        .then_some(MUSL)
}

/// What `command` prints, on either stream, whatever it exits with. `None`
/// when it can't be run, or hasn't finished in the time an install can wait.
fn output_of(command: &mut Command) -> Option<String> {
    const PATIENCE: Duration = Duration::from_secs(2);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let started = Instant::now();
    // Both print a few lines at most, which a pipe holds without being read.
    while child.try_wait().ok()?.is_none() {
        if started.elapsed() > PATIENCE {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let output = child.wait_with_output().ok()?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Some(text)
}

/// npm's rule: an empty list allows anything, a `!` entry excludes, and once
/// any plain entry is present the host has to be one of them.
fn satisfies(host: &str, constraints: &[String]) -> bool {
    if constraints.is_empty() {
        return true;
    }
    let mut allowed = Vec::new();
    for constraint in constraints {
        match constraint.strip_prefix('!') {
            Some(excluded) if excluded == host => return false,
            Some(_) => {}
            None => allowed.push(constraint.as_str()),
        }
    }
    allowed.is_empty() || allowed.contains(&host)
}

/// `std::env::consts::OS` to `process.platform`. Only the spellings that
/// differ are listed; anything else npm and Rust already agree on.
fn host_os(os: &str) -> &str {
    match os {
        "macos" | "ios" => "darwin",
        "windows" => "win32",
        "solaris" => "sunos",
        other => other,
    }
}

/// `std::env::consts::ARCH` to `process.arch`.
fn host_cpu(arch: &str) -> &str {
    match arch {
        "x86_64" => "x64",
        "x86" => "ia32",
        "aarch64" => "arm64",
        "powerpc" => "ppc",
        "powerpc64" => "ppc64",
        "loongarch64" => "loong64",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    fn linux() -> Platform {
        Platform::new("linux", "x64")
    }

    #[test]
    fn test_no_constraints_run_anywhere() {
        assert!(linux().supports(&[], &[], None));
    }

    #[test]
    fn test_an_allow_list_must_contain_the_host() {
        assert!(linux().supports(&list(&["linux", "darwin"]), &[], None));
        assert!(!linux().supports(&list(&["darwin"]), &[], None));
    }

    #[test]
    fn test_a_negation_excludes_only_what_it_names() {
        assert!(linux().supports(&list(&["!win32"]), &[], None));
        assert!(!linux().supports(&list(&["!linux"]), &[], None));
    }

    #[test]
    fn test_a_negation_wins_over_an_allow_list() {
        assert!(!linux().supports(&list(&["linux", "!linux"]), &[], None));
    }

    #[test]
    fn test_cpu_is_checked_independently_of_os() {
        assert!(!linux().supports(&list(&["linux"]), &list(&["arm64"]), None));
        assert!(linux().supports(&list(&["linux"]), &list(&["x64", "arm64"]), None));
    }

    #[test]
    fn test_host_uses_npms_spelling() {
        assert_eq!(host_os("macos"), "darwin");
        assert_eq!(host_os("windows"), "win32");
        assert_eq!(host_os("linux"), "linux");
        assert_eq!(host_cpu("x86_64"), "x64");
        assert_eq!(host_cpu("aarch64"), "arm64");
    }

    #[test]
    fn test_rejection_names_the_constraint_and_the_host() {
        let reason = linux().rejection(&list(&["darwin"]), &[], None);
        assert_eq!(reason, "requires os darwin (host is linux)");
    }

    #[test]
    fn test_libc_is_checked_when_both_sides_know_theirs() {
        let (os, cpu) = (list(&["linux"]), list(&["x64"]));
        let supports = |host: &Platform, libc: Option<&[&str]>| {
            host.supports(&os, &cpu, libc.map(list).as_deref())
        };
        let glibc = linux().with_libc("glibc");
        let musl = linux().with_libc("musl");
        assert!(supports(&glibc, Some(&["glibc"])) && !supports(&glibc, Some(&["musl"])));
        assert!(supports(&musl, Some(&["musl"])) && !supports(&musl, Some(&["glibc"])));
        assert!(supports(&glibc, Some(&["musl", "glibc"])) && !supports(&glibc, Some(&["!glibc"])));
        for host in [&glibc, &musl, &linux()] {
            assert!(supports(host, None) && supports(host, Some(&[])));
        }
        assert!(supports(&linux(), Some(&["musl"])), "an unknown host");
        assert_eq!(
            glibc.rejection(&os, &cpu, Some(&list(&["musl"]))),
            "requires libc musl (host is glibc)"
        );
    }

    #[test]
    fn test_only_packages_for_linux_are_asked_about_libc() {
        assert!(may_need_libc(&list(&["linux"]), &list(&["x64"])));
        assert!(may_need_libc(&list(&["!win32"]), &[]));
        assert!(may_need_libc(&[], &list(&["x64"])));
        assert!(!may_need_libc(&list(&["darwin"]), &list(&["arm64"])));
        assert!(!may_need_libc(&[], &[]));
    }

    /// As printed by Ubuntu 24.04, Debian, Fedora and Alpine 3.22.
    #[test]
    fn test_ldd_names_its_c_library() {
        for (output, libc) in [
            ("ldd (Ubuntu GLIBC 2.39-0ubuntu8.13) 2.39\n", Some("glibc")),
            ("ldd (Debian GLIBC 2.41-12) 2.41\n", Some("glibc")),
            ("ldd (GNU libc) 2.41\n", Some("glibc")),
            ("musl libc (x86_64)\nVersion 1.2.6\n", Some("musl")),
            ("ldd: command not understood\n", None),
        ] {
            assert_eq!(libc_of_ldd(output), libc, "{output}");
        }
    }

    /// Whatever this runs on, the three ways of asking must not disagree.
    #[cfg(target_os = "linux")]
    #[test]
    fn test_this_machine_has_one_c_library() {
        let found: Vec<&str> = [node_libc(), ldd_libc()].into_iter().flatten().collect();
        assert!(found.windows(2).all(|pair| pair[0] == pair[1]), "{found:?}");
        if let Some(found) = found.first() {
            assert_eq!(Platform::host().libc(), Some(*found));
        }
    }
}
