//! Phase 10 package tooling (SPEC §9 — the shared-store design).
//!
//! Layout under the Eris home directory (`$ERIS_HOME`, default
//! `~/.eris`):
//!
//! ```text
//! store/<name>/<version>/   dependency sources, ONE copy per
//!                           (name, version) for the whole machine
//! cache/<key>/artifact      whole-program build cache entries
//! cache/<key>/meta          (created / last_used / bytes)
//! ```
//!
//! A project is a directory with an `eris.toml`:
//!
//! ```toml
//! [package]
//! name = "app"
//! version = "0.1.0"
//! eris = "0.1"                 # optional: the ErisScript version
//!                              # this package was made for; a
//!                              # major.minor mismatch against the
//!                              # compiler prints a notice at
//!                              # resolve time (never an error)
//! main = "src/main.ers"        # optional; defaults are probed
//!
//! [dependencies]
//! greeter = { version = "0.1.0", path = "../greeter" }
//! widget  = { version = "1.2.0", git = "https://example.com/widget.git", rev = "v1.2.0" }
//! ```
//!
//! `import { greet } from "greeter"` in project sources resolves
//! to the store copy's entry file. Resolving a project populates
//! the store (copying a `path` source once, cloning a `git` source
//! once) and writes `eris.lock` next to the manifest. Projects
//! never hold copies of their dependencies.
//!
//! The build cache is keyed by a content hash of everything that
//! goes into a program (the project's `.ers` sources, the store
//! copies of its dependencies, the build mode, the compiler
//! version), so the same program is built once and reused across
//! projects. The cache is capped (`ERIS_CACHE_MAX_BYTES`, default
//! 512 MiB) and evicts least-recently-used entries automatically
//! after each build (or via `eris cache prune`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Bare package name -> entry file inside the shared store,
/// populated by `prepare_for_build` before the linker runs.
/// (A Vec of pairs: dependency counts are tiny, and it keeps the
/// static const-constructible.)
pub static PKG_MODULES: Mutex<Vec<(String, PathBuf)>> = Mutex::new(Vec::new());

/// The ErisScript version this compiler implements — the single
/// source of truth for the `eris --version` output, the build
/// cache key, and the package compatibility notice below. (In v1
/// the eris-cli crate's version IS the language version.)
pub const ERIS_VERSION: &str = env!("CARGO_PKG_VERSION");

/// (major, minor) of a version string like "0.2" or "0.2.3".
/// Components compare numerically when both parse as numbers.
fn major_minor(v: &str) -> (String, String) {
    let mut parts = v.trim().split('.');
    let major = parts.next().unwrap_or("0").to_string();
    let minor = parts.next().unwrap_or("0").to_string();
    (major, minor)
}

fn same_major_minor(a: &str, b: &str) -> bool {
    let (a1, a2) = major_minor(a);
    let (b1, b2) = major_minor(b);
    let eq = |x: &str, y: &str| match (x.parse::<u64>(), y.parse::<u64>()) {
        (Ok(x), Ok(y)) => x == y,
        _ => x == y,
    };
    eq(&a1, &b1) && eq(&a2, &b2)
}

/// SPEC §9: a package may declare the ErisScript version it was
/// made for (`eris = "0.1"` in its `[package]` table). When that
/// declaration's major.minor differs from this compiler's, print
/// a compatibility notice at resolve time. Notice only — the
/// resolution (and the build) proceeds regardless.
fn notice_version_mismatch(rec: &ResolvedDep) {
    let Some(declared) = &rec.eris else { return };
    if same_major_minor(declared, ERIS_VERSION) {
        return;
    }
    let (maj, min) = major_minor(ERIS_VERSION);
    eprintln!(
        "notice: package \"{}\" was made for ErisScript {}, you have {}.{} — check compatibility",
        rec.name, declared, maj, min
    );
}

pub fn resolve_bare(name: &str) -> Option<PathBuf> {
    PKG_MODULES.lock().unwrap().iter().find(|(n, _)| n == name).map(|(_, p)| p.clone())
}

// ---------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------

pub fn eris_home() -> PathBuf {
    if let Ok(h) = env::var("ERIS_HOME") {
        if !h.is_empty() {
            return PathBuf::from(h);
        }
    }
    let home = env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".eris")
}

fn store_root() -> PathBuf {
    eris_home().join("store")
}

fn cache_root() -> PathBuf {
    eris_home().join("cache")
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ---------------------------------------------------------------------
// Content hashing (128-bit FNV-1a over length-prefixed parts)
// ---------------------------------------------------------------------

struct Hasher {
    a: u64,
    b: u64,
}

impl Hasher {
    fn new() -> Self {
        Hasher { a: 0xcbf29ce484222325, b: 0x84222325cbf29ce4 }
    }
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.a ^= byte as u64;
            self.a = self.a.wrapping_mul(0x100000001b3);
            self.b = self.b.wrapping_mul(0x100000001b3) ^ (byte as u64).rotate_left(17);
        }
    }
    fn write_part(&mut self, bytes: &[u8]) {
        self.write(&(bytes.len() as u64).to_le_bytes());
        self.write(bytes);
    }
    fn finish(&self) -> String {
        format!("{:016x}{:016x}", self.a, self.b)
    }
}

/// All `.ers` files and `eris.toml` under `dir`, recursively
/// (skipping `.git` and `target`), as sorted relative paths.
fn source_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = fs::read_dir(&d) else { continue };
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if p.is_dir() {
                if name != ".git" && name != "target" {
                    stack.push(p);
                }
            } else if p.extension().is_some_and(|e| e == "ers") || name == "eris.toml" {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Content hash of a source tree (relative paths + file bytes).
fn hash_tree(dir: &Path) -> String {
    let mut h = Hasher::new();
    for file in source_files(dir) {
        let rel = file.strip_prefix(dir).unwrap_or(&file).to_string_lossy().into_owned();
        h.write_part(rel.as_bytes());
        if let Ok(bytes) = fs::read(&file) {
            h.write_part(&bytes);
        }
    }
    h.finish()
}

fn copy_tree(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("cannot create {}: {e}", dst.display()))?;
    let entries = fs::read_dir(src).map_err(|e| format!("cannot read {}: {e}", src.display()))?;
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let target = dst.join(&name);
        if p.is_dir() {
            if name != ".git" && name != "target" {
                copy_tree(&p, &target)?;
            }
        } else if p.is_file() {
            fs::copy(&p, &target).map_err(|e| format!("cannot copy {}: {e}", p.display()))?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------
// Manifest (a deliberately small TOML subset: sections, strings,
// inline tables of strings — the format is ours, documented above)
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    /// The ErisScript version this package was made for
    /// (`eris = "0.1"` in `[package]`), if declared.
    pub eris: Option<String>,
    pub main: Option<String>,
    pub deps: Vec<Dep>,
}

#[derive(Debug, Clone)]
pub struct Dep {
    pub name: String,
    pub version: Option<String>,
    pub path: Option<String>,
    pub git: Option<String>,
    pub rev: Option<String>,
}

fn unquote(s: &str) -> Option<String> {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        Some(s[1..s.len() - 1].to_string())
    } else {
        None
    }
}

fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let mut m = Manifest::default();
    let mut section = String::new();
    for (lineno, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        let Some(eq) = line.find('=') else {
            return Err(format!("eris.toml line {}: expected `key = value`", lineno + 1));
        };
        let key = line[..eq].trim().to_string();
        let value = line[eq + 1..].trim().to_string();
        match section.as_str() {
            "package" => match key.as_str() {
                "name" => m.name = unquote(&value).ok_or("eris.toml: package name must be a string")?,
                "version" => {
                    m.version = unquote(&value).ok_or("eris.toml: package version must be a string")?
                }
                "eris" => m.eris = unquote(&value),
                "main" => m.main = unquote(&value),
                _ => {}
            },
            "dependencies" => {
                let mut dep = Dep { name: key, version: None, path: None, git: None, rev: None };
                if let Some(v) = unquote(&value) {
                    dep.version = Some(v);
                } else if value.starts_with('{') && value.ends_with('}') {
                    for part in value[1..value.len() - 1].split(',') {
                        let part = part.trim();
                        if part.is_empty() {
                            continue;
                        }
                        let Some(eq) = part.find('=') else {
                            return Err(format!("eris.toml line {}: bad dependency entry", lineno + 1));
                        };
                        let k = part[..eq].trim();
                        let v = unquote(&part[eq + 1..])
                            .ok_or_else(|| format!("eris.toml line {}: values must be strings", lineno + 1))?;
                        match k {
                            "version" => dep.version = Some(v),
                            "path" => dep.path = Some(v),
                            "git" => dep.git = Some(v),
                            "rev" => dep.rev = Some(v),
                            _ => {}
                        }
                    }
                } else {
                    return Err(format!("eris.toml line {}: bad dependency value", lineno + 1));
                }
                m.deps.push(dep);
            }
            _ => {}
        }
    }
    Ok(m)
}

fn read_manifest(dir: &Path) -> Result<Option<Manifest>, String> {
    let file = dir.join("eris.toml");
    if !file.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    parse_manifest(&text).map(Some)
}

/// A package's entry file: the manifest's `main`, else the first
/// of the conventional locations that exists.
fn package_entry(dir: &Path, manifest: &Manifest) -> Option<PathBuf> {
    if let Some(main) = &manifest.main {
        let p = dir.join(main);
        if p.exists() {
            return Some(p);
        }
    }
    for cand in ["lib.ers", "src/lib.ers", "main.ers", "src/main.ers"] {
        let p = dir.join(cand);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

// ---------------------------------------------------------------------
// Resolution: manifest -> shared store + eris.lock + PKG_MODULES
// ---------------------------------------------------------------------

struct ResolvedDep {
    name: String,
    version: String,
    /// The ErisScript version the dependency declares in its own
    /// `eris.toml` (`eris = "..."`), if any.
    eris: Option<String>,
    source_desc: String,
    hash: String,
    store_dir: PathBuf,
    entry: PathBuf,
}

/// Ensure `dep`'s sources live in the store; returns the resolved
/// record. `project_dir` anchors relative `path` sources.
fn ensure_in_store(dep: &Dep, project_dir: &Path) -> Result<ResolvedDep, String> {
    // Obtain the source tree (a directory we can read a manifest
    // from and copy), plus the version it declares.
    let (src_dir, src_desc, declared_version) = if let Some(rel) = &dep.path {
        let dir = project_dir.join(rel);
        let dir = dir.canonicalize().unwrap_or(dir);
        if !dir.is_dir() {
            return Err(format!("dependency `{}`: path source {} does not exist", dep.name, dir.display()));
        }
        let version = read_manifest(&dir)?.map(|m| m.version).filter(|v| !v.is_empty());
        (dir, format!("path+{rel}"), version)
    } else if let Some(url) = &dep.git {
        // Clone once into a scratch dir; the store copy below is
        // the keeper. An existing store copy short-circuits the
        // clone when the version is known.
        if let Some(v) = &dep.version {
            let dest = store_root().join(&dep.name).join(v);
            if dest.is_dir() {
                let manifest = read_manifest(&dest)?.unwrap_or_default();
                let entry = package_entry(&dest, &manifest)
                    .ok_or_else(|| format!("dependency `{}`: no entry file in store copy", dep.name))?;
                let hash = fs::read_to_string(dest.join(".eris-hash")).unwrap_or_default().trim().to_string();
                return Ok(ResolvedDep {
                    name: dep.name.clone(),
                    version: v.clone(),
                    eris: manifest.eris.clone(),
                    source_desc: format!("git+{url}"),
                    hash,
                    store_dir: dest,
                    entry,
                });
            }
        }
        let tmp = eris_home().join("tmp").join(format!("clone-{}-{}", dep.name, std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.parent().unwrap()).map_err(|e| e.to_string())?;
        let mut clone = Command::new("git");
        clone.arg("clone").arg("--quiet");
        if let Some(rev) = &dep.rev {
            clone.arg("--branch").arg(rev);
        }
        clone.arg(url).arg(&tmp);
        let status = clone.status().map_err(|e| format!("cannot run git: {e}"))?;
        if !status.success() {
            return Err(format!("dependency `{}`: git clone of {url} failed", dep.name));
        }
        let version = read_manifest(&tmp)?.map(|m| m.version).filter(|v| !v.is_empty());
        (tmp, format!("git+{url}"), version)
    } else {
        return Err(format!(
            "dependency `{}`: a source is required in v1 (path = \"...\" or git = \"...\")",
            dep.name
        ));
    };
    let version = dep
        .version
        .clone()
        .or(declared_version)
        .unwrap_or_else(|| "0.0.0".to_string());
    let hash = hash_tree(&src_dir);
    let dest = store_root().join(&dep.name).join(&version);
    // Path sources track their origin: a changed tree replaces the
    // store copy (still exactly one copy machine-wide). Git sources
    // are immutable per version: an existing copy is reused as-is.
    let hash_file = dest.join(".eris-hash");
    let current = fs::read_to_string(&hash_file).unwrap_or_default().trim().to_string();
    if !dest.is_dir() || (dep.path.is_some() && current != hash) {
        let _ = fs::remove_dir_all(&dest);
        copy_tree(&src_dir, &dest)?;
        fs::write(&hash_file, &hash).map_err(|e| e.to_string())?;
    }
    if dep.git.is_some() {
        let _ = fs::remove_dir_all(&src_dir); // the scratch clone
    }
    let manifest = read_manifest(&dest)?.unwrap_or_default();
    let entry = package_entry(&dest, &manifest)
        .ok_or_else(|| format!("dependency `{}`: no entry file (lib.ers / src/lib.ers / main.ers) in {}", dep.name, dest.display()))?;
    Ok(ResolvedDep {
        name: dep.name.clone(),
        version,
        eris: manifest.eris.clone(),
        source_desc: src_desc,
        hash,
        store_dir: dest,
        entry,
    })
}

/// Resolve a project's dependencies (recursively) into the store,
/// register them for the linker, and write `eris.lock`.
/// Returns the resolved dependency records.
pub fn resolve_project(root: &Path) -> Result<Vec<ResolvedDep>, String> {
    let manifest = read_manifest(root)?
        .ok_or_else(|| format!("no eris.toml in {}", root.display()))?;
    let mut resolved: Vec<ResolvedDep> = Vec::new();
    let mut queue: Vec<(Dep, PathBuf)> =
        manifest.deps.iter().cloned().map(|d| (d, root.to_path_buf())).collect();
    let mut seen: Vec<String> = Vec::new();
    while let Some((dep, anchor)) = queue.pop() {
        if seen.contains(&dep.name) {
            continue;
        }
        seen.push(dep.name.clone());
        let rec = ensure_in_store(&dep, &anchor)?;
        notice_version_mismatch(&rec);
        // Transitive dependencies: read the dependency's own
        // manifest from its store copy; its relative path sources
        // anchor at the store copy only for git sources (whose
        // siblings came along in the clone). Path-sourced packages
        // with their own path deps anchor at their source dir.
        if let Ok(Some(sub)) = read_manifest(&rec.store_dir) {
            let sub_anchor = if dep.path.is_some() {
                anchor.join(dep.path.as_ref().unwrap()).canonicalize().unwrap_or(rec.store_dir.clone())
            } else {
                rec.store_dir.clone()
            };
            for sub_dep in sub.deps {
                queue.push((sub_dep, sub_anchor.clone()));
            }
        }
        PKG_MODULES.lock().unwrap().push((rec.name.clone(), rec.entry.clone()));
        resolved.push(rec);
    }
    // eris.lock — one record per line, generated.
    let mut lock = String::from("# eris.lock — generated by `eris pkg resolve`; do not edit.\n");
    for rec in &resolved {
        lock.push_str(&format!(
            "package {} {} source {} hash {} store {}\n",
            rec.name,
            rec.version,
            rec.source_desc,
            rec.hash,
            rec.store_dir.display()
        ));
    }
    fs::write(root.join("eris.lock"), lock).map_err(|e| format!("cannot write eris.lock: {e}"))?;
    Ok(resolved)
}

/// Find the project root for a source file: the nearest ancestor
/// directory holding an `eris.toml` (bounded walk).
pub fn find_project_root(file: &Path) -> Option<PathBuf> {
    let mut dir = file.parent()?.to_path_buf();
    for _ in 0..8 {
        if dir.join("eris.toml").exists() {
            return Some(dir);
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

/// The resolved project context for the file currently being
/// built (root + dependencies), used for build-cache keying.
pub struct ProjectCtx {
    root: PathBuf,
    deps: Vec<ResolvedDep>,
}

static PROJECT_CTX: Mutex<Option<ProjectCtx>> = Mutex::new(None);

/// Called by the CLI before building/checking/running a file:
/// resolves the enclosing project's dependencies, if any. Failures
/// are reported but not fatal — package imports then fail with a
/// precise error at link time.
pub fn prepare_for_build(file: &Path) {
    if let Some(root) = find_project_root(file) {
        match resolve_project(&root) {
            Ok(deps) => {
                *PROJECT_CTX.lock().unwrap() = Some(ProjectCtx { root, deps });
            }
            Err(e) => {
                eprintln!("eris: dependency resolution failed: {e}");
            }
        }
    }
}

/// The build-cache key for the current project build, if the file
/// being built belongs to a resolved project.
pub fn current_cache_key(entry: &Path, mode: &str) -> Option<String> {
    let ctx = PROJECT_CTX.lock().unwrap();
    let ctx = ctx.as_ref()?;
    Some(cache_key(&ctx.root, entry, mode, &ctx.deps))
}

/// `eris build` with no file: the default output path,
/// `<project root>/<package name>`.
pub fn project_output(dir: &Path) -> Option<PathBuf> {
    let root = if dir.join("eris.toml").exists() {
        dir.to_path_buf()
    } else {
        find_project_root(&dir.join("."))?
    };
    let manifest = read_manifest(&root).ok()??;
    Some(root.join(&manifest.name))
}

/// `eris build` with no file: the project's entry point.
pub fn project_entry(dir: &Path) -> Option<PathBuf> {
    let root = if dir.join("eris.toml").exists() {
        dir.to_path_buf()
    } else {
        find_project_root(&dir.join("."))?
    };
    let manifest = read_manifest(&root).ok()??;
    match resolve_project(&root) {
        Ok(_) => package_entry(&root, &manifest),
        Err(e) => {
            eprintln!("eris: dependency resolution failed: {e}");
            None
        }
    }
}

// ---------------------------------------------------------------------
// Build cache (whole-program, content-keyed, capped, LRU-evicted)
// ---------------------------------------------------------------------

fn cache_cap_bytes() -> u64 {
    env::var("ERIS_CACHE_MAX_BYTES")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(512 * 1024 * 1024)
}

struct CacheEntry {
    key: String,
    bytes: u64,
    last_used: u64,
}

fn list_cache() -> Vec<CacheEntry> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(cache_root()) else { return out };
    for entry in entries.flatten() {
        let dir = entry.path();
        let artifact = dir.join("artifact");
        let Ok(meta) = fs::metadata(&artifact) else { continue };
        let mut last_used = 0u64;
        if let Ok(text) = fs::read_to_string(dir.join("meta")) {
            for line in text.lines() {
                if let Some(v) = line.strip_prefix("last_used=") {
                    last_used = v.trim().parse().unwrap_or(0);
                }
            }
        }
        out.push(CacheEntry {
            key: entry.file_name().to_string_lossy().into_owned(),
            bytes: meta.len(),
            last_used,
        });
    }
    out
}

/// Evict least-recently-used entries until the cache is at or
/// under its cap. Returns (entries removed, bytes removed).
pub fn cache_evict() -> (usize, u64) {
    let cap = cache_cap_bytes();
    let mut entries = list_cache();
    let mut total: u64 = entries.iter().map(|e| e.bytes).sum();
    let mut removed = 0usize;
    let mut removed_bytes = 0u64;
    entries.sort_by_key(|e| e.last_used);
    for entry in entries {
        if total <= cap {
            break;
        }
        if fs::remove_dir_all(cache_root().join(&entry.key)).is_ok() {
            total -= entry.bytes;
            removed += 1;
            removed_bytes += entry.bytes;
        }
    }
    (removed, removed_bytes)
}

/// The cache key for building `entry` in project `root`: content
/// hash of the project's sources + the store copies of its
/// dependencies + the build mode + the compiler version.
pub fn cache_key(root: &Path, entry: &Path, mode: &str, deps: &[ResolvedDep]) -> String {
    let mut h = Hasher::new();
    h.write_part(ERIS_VERSION.as_bytes());
    h.write_part(mode.as_bytes());
    h.write_part(entry.to_string_lossy().as_bytes());
    for file in source_files(root) {
        let rel = file.strip_prefix(root).unwrap_or(&file).to_string_lossy().into_owned();
        h.write_part(rel.as_bytes());
        if let Ok(bytes) = fs::read(&file) {
            h.write_part(&bytes);
        }
    }
    let mut dep_dirs: Vec<&PathBuf> = deps.iter().map(|d| &d.store_dir).collect();
    dep_dirs.sort();
    for dir in dep_dirs {
        h.write_part(hash_tree(dir).as_bytes());
    }
    h.finish()
}

/// Look up a cached artifact; on a hit, copy it to `out`, refresh
/// its last-used stamp, and return true.
pub fn cache_fetch(key: &str, out: &Path) -> bool {
    let dir = cache_root().join(key);
    let artifact = dir.join("artifact");
    if !artifact.exists() {
        return false;
    }
    if fs::copy(&artifact, out).is_err() {
        return false;
    }
    write_meta(&dir, now_unix());
    true
}

/// Store a built artifact under `key`, then run eviction.
pub fn cache_store(key: &str, built: &Path) {
    let dir = cache_root().join(key);
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    if fs::copy(built, dir.join("artifact")).is_ok() {
        write_meta(&dir, now_unix());
        cache_evict();
    }
}

fn write_meta(dir: &Path, last_used: u64) {
    let created = fs::read_to_string(dir.join("meta"))
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|l| l.strip_prefix("created="))
                .map(|v| v.trim().to_string())
        })
        .unwrap_or_else(|| last_used.to_string());
    let _ = fs::write(
        dir.join("meta"),
        format!("created={created}\nlast_used={last_used}\n"),
    );
}

// ---------------------------------------------------------------------
// Subcommands
// ---------------------------------------------------------------------

pub fn cmd_pkg(args: &[String]) -> ExitCode {
    match args.first().map(|s| s.as_str()) {
        Some("resolve") => {
            let dir = args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
            match resolve_project(&dir) {
                Ok(deps) => {
                    for dep in &deps {
                        println!(
                            "{} {} -> {} (entry {})",
                            dep.name,
                            dep.version,
                            dep.store_dir.display(),
                            dep.entry.display()
                        );
                    }
                    println!("wrote {}", dir.join("eris.lock").display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!("usage: eris pkg resolve [<dir>]");
            ExitCode::FAILURE
        }
    }
}

pub fn cmd_cache(args: &[String]) -> ExitCode {
    match args.first().map(|s| s.as_str()) {
        Some("status") => {
            let entries = list_cache();
            let total: u64 = entries.iter().map(|e| e.bytes).sum();
            println!("cache home: {}", cache_root().display());
            println!("entries: {}", entries.len());
            println!("size: {} bytes (cap {} bytes)", total, cache_cap_bytes());
            ExitCode::SUCCESS
        }
        Some("prune") => {
            let (n, bytes) = cache_evict();
            println!("evicted {n} entries ({bytes} bytes)");
            ExitCode::SUCCESS
        }
        Some("clear") => {
            let _ = fs::remove_dir_all(cache_root());
            println!("cache cleared");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: eris cache <status|prune|clear>");
            ExitCode::FAILURE
        }
    }
}
