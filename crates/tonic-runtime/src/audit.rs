//! Offline Roblox APK/XAPK/engine preflight (`audit-apk`).
//!
//! This module reads local bytes only: zero cookies, zero accounts, zero
//! network. It accepts an APK or XAPK file, a directory of split APKs, an
//! extracted `lib/<abi>` directory, or a single `libroblox.so`.
//!
//! Checks:
//! * ELF architecture is supported and matches the ABI path / host (install).
//! * Imports resolve through `symtab::build` minus the transitive
//!   `DT_NEEDED` closure's sibling `.so` exports on matching host
//!   architectures; any strong `unprovidable` import fails, while
//!   weak/stub/beyond-stub counts are reported. Cross-arch audits skip the
//!   host symbol table rather than applying the wrong ABI's overrides.
//! * `roblox_abi::preflight_exports` requires every `Required` JNI hook and
//!   reports missing `Optional` hooks.
//! * `PT_LOAD` `p_align` validity, `DT_RELR` presence, readable engine version,
//!   and on `aarch64` `PT_TLS` alignment (`<= 64`) and size against the
//!   linker's guest-TLS reserve (with headroom percentage).

use crate::elf::{self, Binding, ElfMetadata, Imports};
use crate::roblox_abi;
use crate::update::engine;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{Cursor, Read};
use std::path::Path;

const LIBRARY_FILE: &str = "libroblox.so";
const ABI_X86_64: &str = "x86_64";
const ABI_ARM64: &str = "arm64-v8a";
const MACHINE_X86_64: u16 = 62;
const MACHINE_AARCH64: u16 = 183;
const TLS_MAX_ALIGN: u64 = 64;
const MAX_LIBRARY_BYTES: u64 = 512 * 1024 * 1024;
const MAX_NESTED_APK_BYTES: u64 = 512 * 1024 * 1024;
const MAX_NESTED_DEPTH: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub code: &'static str,
    pub detail: String,
}

impl Issue {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Issue {
            code,
            detail: detail.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LibraryReport {
    pub source: String,
    pub abi_hint: Option<String>,
    pub abi: Option<String>,
    pub machine: Option<u16>,
    pub elf_type: Option<u16>,
    pub load_segments: usize,
    pub load_align_min: u64,
    pub load_align_max: u64,
    pub has_dt_relr: bool,
    pub needed: Vec<String>,
    pub tls_memsz: Option<u64>,
    pub tls_align: Option<u64>,
    pub tls_reserve: Option<u64>,
    pub tls_headroom_percent: Option<f64>,
    pub version: Option<String>,
    pub symtab_checked: bool,
    pub imports_total: usize,
    pub strong_unprovidable: usize,
    pub weak_unprovidable: usize,
    pub weak_unprovidable_names: Vec<String>,
    pub tonic: usize,
    pub host: usize,
    pub stub: usize,
    pub beyond_stub: usize,
    pub missing_required_hooks: Vec<String>,
    pub missing_optional_hooks: Vec<String>,
    pub issues: Vec<Issue>,
}

impl LibraryReport {
    fn empty(source: String, abi_hint: Option<String>) -> Self {
        LibraryReport {
            source,
            abi_hint,
            abi: None,
            machine: None,
            elf_type: None,
            load_segments: 0,
            load_align_min: 0,
            load_align_max: 0,
            has_dt_relr: false,
            needed: Vec::new(),
            tls_memsz: None,
            tls_align: None,
            tls_reserve: None,
            tls_headroom_percent: None,
            version: None,
            symtab_checked: false,
            imports_total: 0,
            strong_unprovidable: 0,
            weak_unprovidable: 0,
            weak_unprovidable_names: Vec::new(),
            tonic: 0,
            host: 0,
            stub: 0,
            beyond_stub: 0,
            missing_required_hooks: Vec::new(),
            missing_optional_hooks: Vec::new(),
            issues: Vec::new(),
        }
    }

    pub fn ok(&self) -> bool {
        self.issues.is_empty()
    }

    fn symtab_status(&self) -> &'static str {
        if self.symtab_checked {
            "checked"
        } else if self.machine.is_none() {
            "skipped (no metadata)"
        } else if self
            .machine
            .is_some_and(|machine| machine != host_machine())
        {
            "skipped (cross-arch)"
        } else {
            "skipped (no symbols)"
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditReport {
    pub target: String,
    pub libraries: Vec<LibraryReport>,
    pub issues: Vec<Issue>,
}

impl AuditReport {
    pub fn ok(&self) -> bool {
        self.issues.is_empty()
            && !self.libraries.is_empty()
            && self.libraries.iter().all(LibraryReport::ok)
    }

    pub fn failure_codes(&self) -> Vec<&'static str> {
        let mut codes: Vec<&'static str> = self.issues.iter().map(|i| i.code).collect();
        for lib in &self.libraries {
            codes.extend(lib.issues.iter().map(|i| i.code));
        }
        codes
    }

    pub fn summary(&self) -> String {
        let mut failures: Vec<String> = self
            .issues
            .iter()
            .map(|i| format!("{}: {}", i.code, i.detail))
            .collect();
        for lib in &self.libraries {
            for issue in &lib.issues {
                failures.push(format!("{} [{}]: {}", issue.code, lib.source, issue.detail));
            }
        }
        if failures.is_empty() && !self.libraries.is_empty() {
            format!("audit passed ({} engine library/ies)", self.libraries.len())
        } else if failures.is_empty() {
            "audit failed: no engine library was found".to_string()
        } else {
            format!("audit failed: {}", failures.join("; "))
        }
    }

    pub fn print_human(&self) {
        println!("[audit] target: {}", self.target);
        for issue in &self.issues {
            println!("[audit] fail {}: {}", issue.code, issue.detail);
        }
        for lib in &self.libraries {
            println!(
                "[audit] {}: abi={} machine={} version={} load_align={}..{} dt_relr={} tls_memsz={} tls_align={} tls_headroom={} imports={} (tonic={} host={} stub={} beyond_stub={}) unprovidable={} strong, {} weak symtab={}",
                lib.source,
                lib.abi.as_deref().unwrap_or("unknown"),
                lib.machine
                    .map(|m| m.to_string())
                    .unwrap_or_else(|| "unknown".to_string()),
                lib.version.as_deref().unwrap_or("unreadable"),
                lib.load_align_min,
                lib.load_align_max,
                lib.has_dt_relr,
                lib.tls_memsz
                    .map(|m| m.to_string())
                    .unwrap_or_else(|| "none".to_string()),
                lib.tls_align
                    .map(|a| a.to_string())
                    .unwrap_or_else(|| "none".to_string()),
                lib.tls_headroom_percent
                    .map(|h| format!("{h:.2}%"))
                    .unwrap_or_else(|| "n/a".to_string()),
                lib.imports_total,
                lib.tonic,
                lib.host,
                lib.stub,
                lib.beyond_stub,
                lib.strong_unprovidable,
                lib.weak_unprovidable,
                lib.symtab_status(),
            );
            if !lib.missing_required_hooks.is_empty() {
                println!(
                    "[audit] {} missing required hooks: {}",
                    lib.source,
                    lib.missing_required_hooks.join(", ")
                );
            }
            if !lib.missing_optional_hooks.is_empty() {
                println!(
                    "[audit] {} missing optional hooks ({}): {}",
                    lib.source,
                    lib.missing_optional_hooks.len(),
                    lib.missing_optional_hooks.join(", ")
                );
            }
            if !lib.needed.is_empty() {
                println!("[audit] {} needed: {}", lib.source, lib.needed.join(", "));
            }
            for issue in &lib.issues {
                println!(
                    "[audit] {} fail {}: {}",
                    lib.source, issue.code, issue.detail
                );
            }
        }
        println!("[audit] {}", if self.ok() { "PASS" } else { "FAIL" });
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "target": &self.target,
            "ok": self.ok(),
            "issues": self.issues.iter().map(issue_json).collect::<Vec<_>>(),
            "libraries": self.libraries.iter().map(library_json).collect::<Vec<_>>(),
        })
    }
}

fn issue_json(issue: &Issue) -> serde_json::Value {
    serde_json::json!({
        "code": issue.code,
        "detail": &issue.detail,
    })
}

fn library_json(lib: &LibraryReport) -> serde_json::Value {
    serde_json::json!({
        "source": &lib.source,
        "abi_hint": &lib.abi_hint,
        "abi": &lib.abi,
        "machine": lib.machine,
        "elf_type": lib.elf_type,
        "load_segments": lib.load_segments,
        "load_align_min": lib.load_align_min,
        "load_align_max": lib.load_align_max,
        "has_dt_relr": lib.has_dt_relr,
        "needed": &lib.needed,
        "tls_memsz": lib.tls_memsz,
        "tls_align": lib.tls_align,
        "tls_reserve": lib.tls_reserve,
        "tls_headroom_percent": lib.tls_headroom_percent,
        "version": &lib.version,
        "symtab_checked": lib.symtab_checked,
        "imports_total": lib.imports_total,
        "strong_unprovidable": lib.strong_unprovidable,
        "weak_unprovidable": lib.weak_unprovidable,
        "weak_unprovidable_names": &lib.weak_unprovidable_names,
        "tonic": lib.tonic,
        "host": lib.host,
        "stub": lib.stub,
        "beyond_stub": lib.beyond_stub,
        "missing_required_hooks": &lib.missing_required_hooks,
        "missing_optional_hooks": &lib.missing_optional_hooks,
        "issues": lib.issues.iter().map(issue_json).collect::<Vec<_>>(),
    })
}

fn host_machine() -> u16 {
    if cfg!(target_arch = "aarch64") {
        MACHINE_AARCH64
    } else {
        MACHINE_X86_64
    }
}

fn machine_for_abi(abi: &str) -> Option<u16> {
    match abi {
        ABI_X86_64 => Some(MACHINE_X86_64),
        ABI_ARM64 | "aarch64" => Some(MACHINE_AARCH64),
        _ => None,
    }
}

fn abi_for_machine(machine: u16) -> Option<&'static str> {
    match machine {
        MACHINE_X86_64 => Some(ABI_X86_64),
        MACHINE_AARCH64 => Some("aarch64"),
        _ => None,
    }
}

fn abi_hint_from_dir(dir: &Path) -> Option<String> {
    match dir.file_name().and_then(|n| n.to_str()) {
        Some(ABI_X86_64) => Some(ABI_X86_64.to_string()),
        Some(ABI_ARM64) | Some("aarch64") => Some(ABI_ARM64.to_string()),
        _ => None,
    }
}

fn is_safe_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 128
        && v != "."
        && v != ".."
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn library_entry_parts(name: &str) -> Option<(&str, &str)> {
    let mut parts = name.split('/');
    let lib = parts.next()?;
    let abi = parts.next()?;
    let file = parts.next()?;
    if lib != "lib" || parts.next().is_some() {
        return None;
    }
    machine_for_abi(abi)?;
    Some((abi, file))
}

fn is_shared_object(name: &str) -> bool {
    name.ends_with(".so") || name.contains(".so.")
}

#[derive(Default)]
struct ArchiveGroup {
    library: Option<Vec<u8>>,
    siblings: BTreeMap<String, Vec<u8>>,
}

type ArchiveGroups = BTreeMap<String, ArchiveGroup>;

struct Candidate {
    source: String,
    abi_hint: Option<String>,
    library: Vec<u8>,
    siblings: BTreeMap<String, Vec<u8>>,
}

fn read_limited<R: Read>(reader: &mut R, limit: u64) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    let mut limited = reader.take(limit.saturating_add(1));
    limited
        .read_to_end(&mut buf)
        .map_err(|e| format!("read failed: {e}"))?;
    if buf.len() as u64 > limit {
        return Err(format!("entry exceeds the {limit}-byte audit limit"));
    }
    Ok(buf)
}

fn scan_zip_entries<R: Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
    label: &str,
    groups: &mut ArchiveGroups,
    depth: usize,
    issues: &mut Vec<Issue>,
) {
    for i in 0..archive.len() {
        let mut entry = match archive.by_index(i) {
            Ok(entry) => entry,
            Err(e) => {
                issues.push(Issue::new(
                    "archive_read",
                    format!("{label}: entry {i}: {e}"),
                ));
                continue;
            }
        };
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        if let Some((abi, file)) = library_entry_parts(&name) {
            if file == LIBRARY_FILE {
                if entry.size() > MAX_LIBRARY_BYTES {
                    issues.push(Issue::new(
                        "archive_read",
                        format!(
                            "{label}!{name} declares {} bytes, over the {}-byte limit",
                            entry.size(),
                            MAX_LIBRARY_BYTES
                        ),
                    ));
                    continue;
                }
                match read_limited(&mut entry, MAX_LIBRARY_BYTES) {
                    Ok(bytes) => {
                        let group = groups.entry(abi.to_string()).or_default();
                        if group.library.is_some() {
                            issues.push(Issue::new(
                                "duplicate_engine",
                                format!("{label} contains more than one {name}"),
                            ));
                        } else {
                            group.library = Some(bytes);
                        }
                    }
                    Err(e) => {
                        issues.push(Issue::new("archive_read", format!("{label}!{name}: {e}")))
                    }
                }
            } else if is_shared_object(file) {
                if entry.size() > MAX_LIBRARY_BYTES {
                    issues.push(Issue::new(
                        "archive_read",
                        format!(
                            "{label}!{name} declares {} bytes, over the {}-byte limit",
                            entry.size(),
                            MAX_LIBRARY_BYTES
                        ),
                    ));
                    continue;
                }
                match read_limited(&mut entry, MAX_LIBRARY_BYTES) {
                    Ok(bytes) => {
                        groups
                            .entry(abi.to_string())
                            .or_default()
                            .siblings
                            .entry(file.to_string())
                            .or_insert(bytes);
                    }
                    Err(e) => {
                        issues.push(Issue::new("archive_read", format!("{label}!{name}: {e}")))
                    }
                }
            }
            continue;
        }
        if depth < MAX_NESTED_DEPTH && name.to_ascii_lowercase().ends_with(".apk") {
            if entry.size() > MAX_NESTED_APK_BYTES {
                issues.push(Issue::new(
                    "archive_read",
                    format!(
                        "{label}!{name} declares {} bytes, over the {}-byte limit",
                        entry.size(),
                        MAX_NESTED_APK_BYTES
                    ),
                ));
                continue;
            }
            let bytes = match read_limited(&mut entry, MAX_NESTED_APK_BYTES) {
                Ok(bytes) => bytes,
                Err(e) => {
                    issues.push(Issue::new("archive_read", format!("{label}!{name}: {e}")));
                    continue;
                }
            };
            let nested_label = format!("{label}!{name}");
            if let Err(e) = crate::apk::inspect_bytes(&bytes, crate::apk::Limits::default()) {
                issues.push(Issue::new(
                    "archive_invalid",
                    format!("{nested_label}: {e}"),
                ));
                continue;
            }
            match zip::ZipArchive::new(Cursor::new(bytes.as_slice())) {
                Ok(mut nested) => {
                    scan_zip_entries(&mut nested, &nested_label, groups, depth + 1, issues)
                }
                Err(e) => issues.push(Issue::new(
                    "archive_invalid",
                    format!("{nested_label}: {e}"),
                )),
            }
        }
    }
}

fn scan_archive_file(path: &Path, groups: &mut ArchiveGroups, issues: &mut Vec<Issue>) {
    let label = path.display().to_string();
    if let Err(e) = crate::apk::inspect(path, crate::apk::Limits::default()) {
        issues.push(Issue::new("archive_invalid", format!("{label}: {e}")));
        return;
    }
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) => {
            issues.push(Issue::new("io", format!("{label}: {e}")));
            return;
        }
    };
    match zip::ZipArchive::new(std::io::BufReader::new(file)) {
        Ok(mut archive) => scan_zip_entries(&mut archive, &label, groups, 0, issues),
        Err(e) => issues.push(Issue::new("archive_invalid", format!("{label}: {e}"))),
    }
}

fn candidates_from_groups(groups: ArchiveGroups, output: &mut Vec<Candidate>) {
    for (abi, group) in groups {
        let Some(library) = group.library else {
            continue;
        };
        output.push(Candidate {
            source: format!("{abi}/{LIBRARY_FILE}"),
            abi_hint: Some(abi),
            library,
            siblings: group.siblings,
        });
    }
}

fn read_library_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > MAX_LIBRARY_BYTES {
        return Err(format!(
            "{} is {} bytes, over the {}-byte limit",
            path.display(),
            meta.len(),
            MAX_LIBRARY_BYTES
        ));
    }
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn candidate_from_lib_dir(
    dir: &Path,
    abi_hint: Option<String>,
    issues: &mut Vec<Issue>,
) -> Option<Candidate> {
    let library_path = dir.join(LIBRARY_FILE);
    if !library_path.is_file() {
        return None;
    }
    let library = match read_library_bytes(&library_path) {
        Ok(bytes) => bytes,
        Err(e) => {
            issues.push(Issue::new("io", e));
            return None;
        }
    };
    let mut sibling_paths: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter_map(|path| {
            if !path.is_file() {
                return None;
            }
            let name = path.file_name().and_then(|n| n.to_str())?.to_string();
            if name == LIBRARY_FILE || !is_shared_object(&name) {
                return None;
            }
            Some((name, path))
        })
        .collect();
    sibling_paths.sort_by(|a, b| a.0.cmp(&b.0));
    let mut siblings = BTreeMap::new();
    for (name, path) in sibling_paths {
        match read_library_bytes(&path) {
            Ok(bytes) => {
                siblings.insert(name, bytes);
            }
            Err(e) => issues.push(Issue::new("io", e)),
        }
    }
    Some(Candidate {
        source: library_path.display().to_string(),
        abi_hint,
        library,
        siblings,
    })
}

fn discover(path: &Path) -> (Vec<Candidate>, Vec<Issue>) {
    let mut candidates = Vec::new();
    let mut issues = Vec::new();
    if !path.exists() {
        issues.push(Issue::new(
            "io",
            format!("{}: no such file or directory", path.display()),
        ));
        return (candidates, issues);
    }
    if path.is_file() {
        let mut head = [0u8; 4];
        let n = std::fs::File::open(path)
            .and_then(|mut f| f.read(&mut head))
            .unwrap_or(0);
        if n == 4 && &head == b"\x7fELF" {
            match read_library_bytes(path) {
                Ok(library) => {
                    let mut siblings = BTreeMap::new();
                    if let Some(parent) = path.parent() {
                        let mut sibling_paths: Vec<(String, std::path::PathBuf)> =
                            std::fs::read_dir(parent)
                                .into_iter()
                                .flatten()
                                .flatten()
                                .map(|entry| entry.path())
                                .filter_map(|candidate| {
                                    if candidate.as_path() == path || !candidate.is_file() {
                                        return None;
                                    }
                                    let name =
                                        candidate.file_name().and_then(|n| n.to_str())?.to_string();
                                    if !is_shared_object(&name) {
                                        return None;
                                    }
                                    Some((name, candidate))
                                })
                                .collect();
                        sibling_paths.sort_by(|a, b| a.0.cmp(&b.0));
                        for (name, sibling) in sibling_paths {
                            match read_library_bytes(&sibling) {
                                Ok(bytes) => {
                                    siblings.insert(name, bytes);
                                }
                                Err(e) => issues.push(Issue::new("io", e)),
                            }
                        }
                    }
                    candidates.push(Candidate {
                        source: path.display().to_string(),
                        abi_hint: abi_hint_from_dir(path.parent().unwrap_or(path)),
                        library,
                        siblings,
                    });
                }
                Err(e) => issues.push(Issue::new("io", e)),
            }
        } else {
            let mut groups = ArchiveGroups::new();
            scan_archive_file(path, &mut groups, &mut issues);
            if groups.is_empty() && issues.is_empty() {
                issues.push(Issue::new(
                    "no_engine_library",
                    format!(
                        "{} is not an ELF engine and contains no lib/<abi>/{LIBRARY_FILE}",
                        path.display()
                    ),
                ));
            } else {
                let mut from_groups = Vec::new();
                candidates_from_groups(groups, &mut from_groups);
                for candidate in &mut from_groups {
                    let source = format!("{}!{}", path.display(), candidate.source);
                    candidate.source = source;
                }
                candidates.extend(from_groups);
            }
        }
        if candidates.is_empty() && issues.is_empty() {
            issues.push(Issue::new(
                "no_engine_library",
                format!("{} contains no {LIBRARY_FILE}", path.display()),
            ));
        }
        return (candidates, issues);
    }
    if !path.is_dir() {
        issues.push(Issue::new(
            "io",
            format!("{} is neither a file nor a directory", path.display()),
        ));
        return (candidates, issues);
    }

    if let Some(candidate) = candidate_from_lib_dir(path, abi_hint_from_dir(path), &mut issues) {
        candidates.push(candidate);
        return (candidates, issues);
    }

    for abi in [ABI_X86_64, ABI_ARM64] {
        let lib_dir = path.join("lib").join(abi);
        if let Some(candidate) =
            candidate_from_lib_dir(&lib_dir, Some(abi.to_string()), &mut issues)
        {
            candidates.push(candidate);
        }
    }
    if !candidates.is_empty() {
        return (candidates, issues);
    }

    let mut archive_paths: Vec<_> = std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|candidate| {
            candidate.is_file()
                && candidate
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| {
                        let lower = n.to_ascii_lowercase();
                        lower.ends_with(".apk") || lower.ends_with(".xapk")
                    })
        })
        .collect();
    archive_paths.sort();
    if !archive_paths.is_empty() {
        let mut groups = ArchiveGroups::new();
        for archive in archive_paths {
            scan_archive_file(&archive, &mut groups, &mut issues);
        }
        candidates_from_groups(groups, &mut candidates);
    }
    if candidates.is_empty() && issues.is_empty() {
        issues.push(Issue::new(
            "no_engine_library",
            format!(
                "{} contains no {LIBRARY_FILE}, lib/<abi>/{LIBRARY_FILE}, or *.apk",
                path.display()
            ),
        ));
    }
    (candidates, issues)
}

fn merge_imports(into: &mut Imports, from: Imports) {
    for (name, binding) in from {
        match into.get_mut(&name) {
            Some(existing) if binding == Binding::Strong => *existing = Binding::Strong,
            Some(_) => {}
            None => {
                into.insert(name, binding);
            }
        }
    }
}

fn inspect_candidate(candidate: Candidate, require_host: bool) -> LibraryReport {
    let mut report = LibraryReport::empty(candidate.source.clone(), candidate.abi_hint.clone());
    let mut issues = Vec::new();

    let metadata: Option<ElfMetadata> =
        match elf::read_metadata(&mut Cursor::new(candidate.library.as_slice())) {
            Ok(meta) => Some(meta),
            Err(e) => {
                issues.push(Issue::new(
                    "elf_metadata",
                    format!("{}: {e}", candidate.source),
                ));
                None
            }
        };

    if let Some(meta) = &metadata {
        report.machine = Some(meta.machine);
        report.elf_type = Some(meta.elf_type);
        report.abi = abi_for_machine(meta.machine).map(|abi| abi.to_string());
        report.load_segments = meta.load_segments;
        report.load_align_min = meta.load_align_min;
        report.load_align_max = meta.load_align_max;
        report.has_dt_relr = meta.has_dt_relr;
        report.needed = meta.needed.clone();

        if abi_for_machine(meta.machine).is_none() {
            issues.push(Issue::new(
                "elf_arch",
                format!(
                    "{}: unsupported ELF e_machine {} (expected x86_64 or aarch64)",
                    candidate.source, meta.machine
                ),
            ));
        }
        if let Some(hint) = &candidate.abi_hint {
            match machine_for_abi(hint) {
                Some(expected) if expected != meta.machine => issues.push(Issue::new(
                    "elf_arch",
                    format!(
                        "{}: ELF e_machine {} does not match ABI hint {hint} (expected {expected})",
                        candidate.source, meta.machine
                    ),
                )),
                Some(_) => {}
                None => issues.push(Issue::new(
                    "elf_arch",
                    format!("{}: unknown ABI hint {hint}", candidate.source),
                )),
            }
        }
        if require_host && meta.machine != host_machine() {
            issues.push(Issue::new(
                "elf_arch",
                format!(
                    "{}: ELF e_machine {} does not match this host {}",
                    candidate.source,
                    meta.machine,
                    host_machine()
                ),
            ));
        }
        if meta.load_segments == 0 {
            issues.push(Issue::new(
                "missing_pt_load",
                format!("{}: ELF has no PT_LOAD program header", candidate.source),
            ));
        }
        if !meta.load_align_valid {
            issues.push(Issue::new(
                "bad_p_align",
                format!(
                    "{}: PT_LOAD p_align min={} max={} is not valid/congruent",
                    candidate.source, meta.load_align_min, meta.load_align_max
                ),
            ));
        }

        if meta.machine == MACHINE_AARCH64 {
            if let Some(tls) = meta.tls {
                let reserve = tonic_linker_sys::guest_tls_reserve_size() as u64;
                report.tls_memsz = Some(tls.memsz);
                report.tls_align = Some(tls.align);
                report.tls_reserve = Some(reserve);
                let alignment = if tls.align == 0 { 1 } else { tls.align };
                if !alignment.is_power_of_two() || alignment > TLS_MAX_ALIGN {
                    issues.push(Issue::new(
                        "tls_align",
                        format!(
                            "{}: PT_TLS p_align {} exceeds max {TLS_MAX_ALIGN} or is not a power of two",
                            candidate.source, tls.align
                        ),
                    ));
                }
                if tls.memsz > reserve {
                    issues.push(Issue::new(
                        "tls_memsz",
                        format!(
                            "{}: PT_TLS p_memsz {} exceeds guest-TLS reserve {reserve}",
                            candidate.source, tls.memsz
                        ),
                    ));
                } else if reserve > 0 {
                    report.tls_headroom_percent =
                        Some((reserve - tls.memsz) as f64 * 100.0 / reserve as f64);
                }
            }
        } else if let Some(tls) = meta.tls {
            report.tls_memsz = Some(tls.memsz);
            report.tls_align = Some(tls.align);
        }
    }

    match engine::scan(candidate.library.as_slice()) {
        Some(version) if is_safe_version(&version) => report.version = Some(version),
        Some(version) => issues.push(Issue::new(
            "version_unreadable",
            format!(
                "{}: engine version literal {version:?} is not a safe version",
                candidate.source
            ),
        )),
        None => issues.push(Issue::new(
            "version_unreadable",
            format!(
                "{}: no unique 4-part engine version literal could be read",
                candidate.source
            ),
        )),
    }

    let mut imports = Imports::new();
    let mut own_exports = BTreeSet::new();
    let mut all_exports = BTreeSet::new();
    let mut library_symbols_ok = false;
    match (
        elf::read_imports(&mut Cursor::new(candidate.library.as_slice())),
        elf::read_exports(&mut Cursor::new(candidate.library.as_slice())),
    ) {
        (Ok(lib_imports), Ok(lib_exports)) => {
            merge_imports(&mut imports, lib_imports);
            own_exports = lib_exports.clone();
            all_exports.extend(lib_exports);
            library_symbols_ok = true;
        }
        (imports_result, exports_result) => {
            if let Err(e) = imports_result {
                issues.push(Issue::new(
                    "elf_symbols",
                    format!("{}: .dynsym imports: {e}", candidate.source),
                ));
            }
            if let Err(e) = exports_result {
                issues.push(Issue::new(
                    "elf_symbols",
                    format!("{}: .dynsym exports: {e}", candidate.source),
                ));
            }
        }
    }
    let mut pending: VecDeque<String> = VecDeque::new();
    let mut visited_siblings: BTreeSet<String> = BTreeSet::new();
    if let Some(meta) = &metadata {
        for name in &meta.needed {
            if candidate.siblings.contains_key(name) && visited_siblings.insert(name.clone()) {
                pending.push_back(name.clone());
            }
        }
    }
    while let Some(name) = pending.pop_front() {
        let Some(bytes) = candidate.siblings.get(&name) else {
            continue;
        };
        let sibling_label = format!("{} sibling {name}", candidate.source);
        match elf::read_metadata(&mut Cursor::new(bytes.as_slice())) {
            Ok(meta) => {
                for needed in meta.needed {
                    if candidate.siblings.contains_key(&needed)
                        && visited_siblings.insert(needed.clone())
                    {
                        pending.push_back(needed);
                    }
                }
            }
            Err(e) => issues.push(Issue::new(
                "sibling_elf",
                format!("{sibling_label}: ELF metadata: {e}"),
            )),
        }
        match (
            elf::read_imports(&mut Cursor::new(bytes.as_slice())),
            elf::read_exports(&mut Cursor::new(bytes.as_slice())),
        ) {
            (Ok(sibling_imports), Ok(sibling_exports)) => {
                merge_imports(&mut imports, sibling_imports);
                all_exports.extend(sibling_exports);
            }
            (imports_result, exports_result) => {
                if let Err(e) = imports_result {
                    issues.push(Issue::new(
                        "sibling_elf",
                        format!("{sibling_label}: .dynsym imports: {e}"),
                    ));
                }
                if let Err(e) = exports_result {
                    issues.push(Issue::new(
                        "sibling_elf",
                        format!("{sibling_label}: .dynsym exports: {e}"),
                    ));
                }
            }
        }
    }

    if library_symbols_ok {
        let preflight = roblox_abi::preflight_exports(&own_exports);
        for id in preflight.missing_required {
            let spec = id.spec();
            report.missing_required_hooks.push(spec.primary.to_string());
            issues.push(Issue::new(
                "missing_required_hook",
                format!(
                    "{}: required JNI hook {} ({}) is not exported",
                    candidate.source,
                    spec.primary,
                    spec.subsystem.label()
                ),
            ));
        }
        for id in preflight.missing_optional {
            report
                .missing_optional_hooks
                .push(id.spec().primary.to_string());
        }
    }

    let needs_symbol_table = library_symbols_ok || !imports.is_empty();
    if needs_symbol_table {
        report.imports_total = imports.len();
        if metadata
            .as_ref()
            .is_some_and(|meta| meta.machine == host_machine())
        {
            report.symtab_checked = true;
            let table = crate::symtab::build(false, &imports);
            let stats = table.totals();
            report.tonic = stats.tonic;
            report.host = stats.host;
            report.stub = stats.stub;
            report.beyond_stub = table.beyond_stub_table.len();
            let unresolved = table.unprovidable;
            for item in unresolved {
                if all_exports.contains(&item.symbol) {
                    continue;
                }
                match item.binding {
                    Binding::Strong => {
                        report.strong_unprovidable += 1;
                        issues.push(Issue::new(
                            "strong_unprovidable",
                            format!(
                                "{}: strong import {} is unprovidable ({})",
                                candidate.source, item.symbol, item.why
                            ),
                        ));
                    }
                    Binding::Weak => {
                        report.weak_unprovidable += 1;
                        report.weak_unprovidable_names.push(item.symbol);
                    }
                }
            }
        }
    }

    report.issues = issues;
    report
}

/// Offline audit of an APK, XAPK, split-APK directory, extracted `lib_dir`,
/// or single `libroblox.so`. Any ABI hint present in the path is enforced;
/// source binaries may be either supported architecture.
pub fn audit_path(path: &Path) -> AuditReport {
    audit_with(path, false)
}

/// Preflight an extracted `lib/<abi>` directory being installed on this host:
/// additionally requires the engine's ELF machine to match this host.
pub fn audit_lib_dir(lib_dir: &Path) -> AuditReport {
    audit_with(lib_dir, true)
}

fn audit_with(path: &Path, require_host: bool) -> AuditReport {
    let (candidates, issues) = discover(path);
    let libraries = candidates
        .into_iter()
        .map(|candidate| inspect_candidate(candidate, require_host))
        .collect();
    AuditReport {
        target: path.display().to_string(),
        libraries,
        issues,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elf::test_support::SyntheticElf;
    use crate::elf::TlsSegment;
    use std::io::Write;
    use std::path::PathBuf;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "tonic-audit-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_at(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }

    fn apk_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, bytes) in entries {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn audit_single(tag: &str, synthetic: &SyntheticElf) -> AuditReport {
        let dir = Scratch::new(tag);
        let path = dir.path().join("libroblox.so");
        write_at(&path, &synthetic.bytes());
        let report = audit_path(&path);
        assert_eq!(report.libraries.len(), 1, "{:?}", report.issues);
        report
    }

    fn assert_failure(tag: &str, synthetic: &SyntheticElf, code: &str) {
        let report = audit_single(tag, synthetic);
        assert!(!report.ok(), "{tag}: unexpectedly passed");
        let codes = report.failure_codes();
        assert!(
            codes.contains(&code),
            "{tag}: expected {code}, got {codes:?} ({})",
            report.summary()
        );
    }

    #[test]
    fn synthetic_host_engine_passes_audit_and_reports_optional_and_weak_gaps() {
        let dir = Scratch::new("pass");
        let synthetic = SyntheticElf::host_valid();
        let path = dir.path().join("libroblox.so");
        write_at(&path, &synthetic.bytes());
        let report = audit_path(&path);
        assert!(report.ok(), "{}", report.summary());
        assert_eq!(report.libraries.len(), 1);
        let lib = &report.libraries[0];
        assert_eq!(lib.version.as_deref(), Some("2.749.0.1427"));
        assert!(lib.has_dt_relr);
        assert_eq!((lib.load_align_min, lib.load_align_max), (0x1000, 0x1000));
        assert!(lib.missing_required_hooks.is_empty());
        assert!(lib.symtab_checked);
        assert_eq!(lib.symtab_status(), "checked");
        assert!(
            !lib.missing_optional_hooks.is_empty(),
            "optional hooks absent from the fixture should be reported"
        );
        assert!(lib.weak_unprovidable >= 1);

        let json = report.to_json();
        assert_eq!(json["ok"].as_bool(), Some(true));
        assert_eq!(json["libraries"][0]["version"], "2.749.0.1427");
        assert_eq!(json["libraries"][0]["symtab_checked"].as_bool(), Some(true));
        assert!(json["libraries"].is_array());
        assert!(json["issues"].is_array());

        let lib_dir = dir.path().join("lib").join(crate::apk::HOST_ABI);
        write_at(&lib_dir.join("libroblox.so"), &synthetic.bytes());
        let dir_report = audit_lib_dir(&lib_dir);
        assert!(dir_report.ok(), "{}", dir_report.summary());
        let extracted_report = audit_path(dir.path());
        assert!(extracted_report.ok(), "{}", extracted_report.summary());
    }

    #[test]
    fn sibling_so_exports_are_subtracted_across_apk_xapk_and_split_dir() {
        let dir = Scratch::new("siblings");
        let abi = crate::apk::HOST_ABI;
        let mut engine = SyntheticElf::host_valid();
        engine
            .strong_imports
            .push("tonic_sibling_only_export".to_string());
        engine.needed.push("libsibling.so".to_string());
        let mut sibling = SyntheticElf::valid(SyntheticElf::host_machine());
        sibling
            .exports
            .push("tonic_sibling_only_export".to_string());
        let mut unrelated = SyntheticElf::valid(SyntheticElf::host_machine());
        unrelated
            .strong_imports
            .push("tonic_unrelated_sdk_bogus_import".to_string());
        let engine_bytes = engine.bytes();
        let sibling_bytes = sibling.bytes();
        let unrelated_bytes = unrelated.bytes();

        let alone = dir.path().join("libroblox.so");
        write_at(&alone, &engine_bytes);
        let alone_report = audit_path(&alone);
        assert!(!alone_report.ok());
        assert!(
            alone_report
                .failure_codes()
                .contains(&"strong_unprovidable"),
            "{}",
            alone_report.summary()
        );

        let lib_entry = format!("lib/{abi}/libroblox.so");
        let sibling_entry = format!("lib/{abi}/libsibling.so");
        let unrelated_entry = format!("lib/{abi}/libunrelated_sdk.so");
        let apk = apk_bytes(&[
            (lib_entry.as_str(), engine_bytes.as_slice()),
            (sibling_entry.as_str(), sibling_bytes.as_slice()),
            (unrelated_entry.as_str(), unrelated_bytes.as_slice()),
        ]);
        let apk_path = dir.path().join("base.apk");
        write_at(&apk_path, &apk);
        let apk_report = audit_path(&apk_path);
        assert!(apk_report.ok(), "{}", apk_report.summary());

        let xapk = apk_bytes(&[("config.apk", apk.as_slice())]);
        let xapk_path = dir.path().join("bundle.xapk");
        write_at(&xapk_path, &xapk);
        let xapk_report = audit_path(&xapk_path);
        assert!(xapk_report.ok(), "{}", xapk_report.summary());

        let split_dir = dir.path().join("split-set");
        let base_apk = apk_bytes(&[
            (sibling_entry.as_str(), sibling_bytes.as_slice()),
            (unrelated_entry.as_str(), unrelated_bytes.as_slice()),
        ]);
        let split_apk = apk_bytes(&[(lib_entry.as_str(), engine_bytes.as_slice())]);
        write_at(&split_dir.join("base.apk"), &base_apk);
        write_at(&split_dir.join("split_config.apk"), &split_apk);
        let split_report = audit_path(&split_dir);
        assert!(split_report.ok(), "{}", split_report.summary());

        let extracted = dir.path().join("extracted").join(abi);
        write_at(&extracted.join("libroblox.so"), &engine_bytes);
        write_at(&extracted.join("libsibling.so"), &sibling_bytes);
        write_at(&extracted.join("libunrelated_sdk.so"), &unrelated_bytes);
        let extracted_report = audit_lib_dir(&extracted);
        assert!(extracted_report.ok(), "{}", extracted_report.summary());
    }

    #[test]
    fn needed_sibling_closure_includes_transitive_imports_and_fails_bad_strong_import() {
        let dir = Scratch::new("needed-sibling");
        let abi = crate::apk::HOST_ABI;
        let mut engine = SyntheticElf::host_valid();
        engine
            .strong_imports
            .push("tonic_transitive_sibling_export".to_string());
        engine.needed.push("libparent.so".to_string());
        let mut parent = SyntheticElf::valid(SyntheticElf::host_machine());
        parent.needed.push("libbad_sibling.so".to_string());
        let mut bad = SyntheticElf::valid(SyntheticElf::host_machine());
        bad.exports
            .push("tonic_transitive_sibling_export".to_string());
        bad.strong_imports
            .push("tonic_bad_sibling_strong_import".to_string());
        let engine_bytes = engine.bytes();
        let parent_bytes = parent.bytes();
        let bad_bytes = bad.bytes();
        let engine_entry = format!("lib/{abi}/libroblox.so");
        let parent_entry = format!("lib/{abi}/libparent.so");
        let bad_entry = format!("lib/{abi}/libbad_sibling.so");
        let apk = apk_bytes(&[
            (engine_entry.as_str(), engine_bytes.as_slice()),
            (parent_entry.as_str(), parent_bytes.as_slice()),
            (bad_entry.as_str(), bad_bytes.as_slice()),
        ]);
        let apk_path = dir.path().join("base.apk");
        write_at(&apk_path, &apk);
        let report = audit_path(&apk_path);
        assert!(!report.ok());
        assert!(
            report.failure_codes().contains(&"strong_unprovidable"),
            "{}",
            report.summary()
        );
        assert!(
            report.summary().contains("tonic_bad_sibling_strong_import"),
            "{}",
            report.summary()
        );
        assert!(
            !report.summary().contains("tonic_transitive_sibling_export"),
            "needed transitive export should resolve the engine import: {}",
            report.summary()
        );
    }

    #[test]
    fn cross_arch_audit_skips_host_symtab_and_does_not_false_fail() {
        let cross_machine = if host_machine() == MACHINE_X86_64 {
            MACHINE_AARCH64
        } else {
            MACHINE_X86_64
        };
        let mut cross = SyntheticElf::valid(cross_machine);
        cross.strong_imports.push("pthread_atfork".to_string());
        cross.strong_imports.push("__tls_get_addr".to_string());
        cross
            .strong_imports
            .push("tonic_cross_arch_only_symbol".to_string());
        let dir = Scratch::new("cross-arch");
        let path = dir.path().join("libroblox.so");
        write_at(&path, &cross.bytes());
        let report = audit_path(&path);
        assert!(report.ok(), "{}", report.summary());
        let lib = &report.libraries[0];
        assert_eq!(lib.machine, Some(cross_machine));
        assert!(!lib.symtab_checked);
        assert_eq!(lib.symtab_status(), "skipped (cross-arch)");
        assert_eq!(lib.strong_unprovidable, 0);
        assert_eq!(
            report.to_json()["libraries"][0]["symtab_checked"].as_bool(),
            Some(false)
        );
    }

    #[test]
    fn unparsable_elf_metadata_reports_skipped_without_a_cross_arch_claim() {
        let dir = Scratch::new("bad-metadata");
        let path = dir.path().join("libroblox.so");
        write_at(&path, b"\x7fELF");
        let report = audit_path(&path);
        assert!(!report.ok());
        assert!(
            report.failure_codes().contains(&"elf_metadata"),
            "{}",
            report.summary()
        );
        let lib = &report.libraries[0];
        assert_eq!(lib.machine, None);
        assert!(!lib.symtab_checked);
        assert_eq!(lib.symtab_status(), "skipped (no metadata)");
        assert_eq!(
            report.to_json()["libraries"][0]["symtab_checked"].as_bool(),
            Some(false)
        );
    }

    #[test]
    fn audit_covers_every_failure_class() {
        let mut missing_hook = SyntheticElf::host_valid();
        missing_hook
            .exports
            .retain(|name| !name.contains("initializeNativeCode"));
        assert_failure("missing-hook", &missing_hook, "missing_required_hook");

        let mut missing_core = SyntheticElf::host_valid();
        missing_core
            .exports
            .retain(|name| !name.contains("nativeInitClientSettings"));
        assert_failure("missing-core-hook", &missing_core, "missing_required_hook");

        let mut strong = SyntheticElf::host_valid();
        strong
            .strong_imports
            .push("tonic_no_such_symbol_anywhere".to_string());
        assert_failure("strong", &strong, "strong_unprovidable");

        let reserve = tonic_linker_sys::guest_tls_reserve_size() as u64;
        let mut tls_memsz = SyntheticElf::valid(MACHINE_AARCH64);
        tls_memsz.tls = Some(TlsSegment {
            memsz: reserve + 4096,
            align: 64,
        });
        assert_failure("tls-memsz", &tls_memsz, "tls_memsz");

        let mut tls_align = SyntheticElf::valid(MACHINE_AARCH64);
        tls_align.tls = Some(TlsSegment {
            memsz: 128,
            align: 128,
        });
        assert_failure("tls-align", &tls_align, "tls_align");

        let mut bad_align = SyntheticElf::host_valid();
        bad_align.load_align = 3;
        assert_failure("bad-align", &bad_align, "bad_p_align");

        let mut no_version = SyntheticElf::host_valid();
        no_version.version = None;
        assert_failure("no-version", &no_version, "version_unreadable");

        let dir = Scratch::new("arch-hint");
        let mismatched = dir.path().join("arm64-v8a").join("libroblox.so");
        write_at(&mismatched, &SyntheticElf::valid(MACHINE_X86_64).bytes());
        let report = audit_path(&mismatched);
        assert!(!report.ok());
        assert!(
            report.failure_codes().contains(&"elf_arch"),
            "{}",
            report.summary()
        );
    }

    #[test]
    fn aarch64_tls_headroom_is_reported_on_pass() {
        let reserve = tonic_linker_sys::guest_tls_reserve_size() as u64;
        let synthetic = SyntheticElf::valid(MACHINE_AARCH64);
        let report = audit_single("tls-headroom", &synthetic);
        assert!(report.ok(), "{}", report.summary());
        let lib = &report.libraries[0];
        assert_eq!(lib.tls_memsz, Some(128));
        assert_eq!(lib.tls_align, Some(64));
        assert_eq!(lib.tls_reserve, Some(reserve));
        let expected = (reserve - 128) as f64 * 100.0 / reserve as f64;
        let headroom = lib.tls_headroom_percent.expect("headroom reported");
        assert!(
            (headroom - expected).abs() < 1e-9,
            "{headroom} vs {expected}"
        );
        assert!((headroom - 99.95).abs() < 0.01, "headroom {headroom}");
    }
}
