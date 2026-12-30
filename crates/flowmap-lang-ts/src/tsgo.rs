//! Tier 2: type queries answered by TypeScript 7's native compiler, `tsc --api`.
//!
//! The compiler speaks a synchronous protocol over stdin/stdout: each message is a
//! `MessagePack` array `[type, method, payload]` with `method` and `payload` as `bin`, and the
//! payload is JSON. The protocol is unversioned, so the binary is pinned to the exact
//! TypeScript version in `sidecar/package.json`.
//!
//! Security: the compiler runs without `--runExternalCode`, so tsconfig plugins and other
//! code from the analyzed repo never run. It only reads files.
//!
//! Positions: the API counts UTF-16 code units; oxc spans count UTF-8 bytes. Callers convert
//! with [`utf16_offset`].

use serde_json::{Value, json};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const MSG_REQUEST: u8 = 1;
const MSG_RESPONSE: u8 = 4;
const MSG_ERROR: u8 = 5;

pub struct Tsgo {
    child: Child,
    stdin: BufWriter<Box<dyn Write + Send>>,
    stdout: BufReader<Box<dyn Read + Send>>,
    snapshot: u64,
    project: u64,
    /// Binary source files tsc sent, by `path_key`: filled from tsc's paths, emptied from the watcher's.
    files: std::collections::HashMap<String, Vec<u8>>,
}

pub use flowmap_model::lang::FileChanges;

/// Files a change to which can change the trace, as the app's watcher passes them on.
/// Build output and dependencies are skipped (design: Live updates, Filter).
#[must_use]
pub fn is_source(path: &Path) -> bool {
    let skipped = path.components().any(|c| c.as_os_str().to_str().is_some_and(skipped_dir));
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    !skipped && matches!(ext, "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts" | "json")
}

/// Folders whose files never change a trace: dependencies, build output, and hidden
/// folders such as `.git`.
#[must_use]
pub fn skipped_dir(name: &str) -> bool {
    matches!(name, "node_modules" | "dist" | "build" | "target") || name.starts_with('.') && name != "." && name != ".."
}

/// Whether a project or package configuration file is among `changes`: it can change how every import
/// resolves, so the compiler starts afresh (design: Live updates).
#[must_use]
pub fn touches_config(changes: &FileChanges) -> bool {
    changes.changed.iter().chain(&changes.created).chain(&changes.deleted).filter_map(|p| p.file_name()?.to_str()).any(|n| {
        n == "package.json" || (n.starts_with("tsconfig") && Path::new(n).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")))
    })
}

/// The compiler kept between analyses of one project: told which files changed, and started afresh when
/// a configuration changes.
impl flowmap_model::lang::Session for Tsgo {
    fn apply(&mut self, changes: &FileChanges) -> Result<(), String> {
        Self::update(self, changes).map_err(|e| e.to_string())
    }

    fn needs_restart(&self, changes: &FileChanges) -> bool {
        touches_config(changes)
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// A function declaration the checker points to.
#[derive(Debug, PartialEq, Eq)]
pub struct Declaration {
    pub path: PathBuf,
    /// The declaration's symbol name; `__function` for an anonymous function.
    pub name: String,
    /// End of the declaration node, in UTF-16 units: identifies anonymous functions.
    pub end: Option<usize>,
}

/// Binary source-file layout (`protocol.js`, `PROTOCOL_VERSION` 9).
const HEADER_OFFSET_NODES: usize = 40;
const NODE_LEN: usize = 28;
const NODE_OFFSET_END: usize = 8;

#[derive(Debug)]
pub enum TsgoError {
    Io(std::io::Error),
    Protocol(String),
    Server(String),
}

impl std::fmt::Display for TsgoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "tsc: {e}"),
            Self::Protocol(e) => write!(f, "tsc protocol: {e}"),
            Self::Server(e) => write!(f, "tsc: {e}"),
        }
    }
}

impl From<std::io::Error> for TsgoError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// The pinned compiler shipped for this platform in the dev tree, if installed.
/// The app bundles the same binary as a Tauri sidecar and passes its path instead.
#[must_use]
pub fn dev_binary(repo_root: &Path) -> Option<PathBuf> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    let exe = if cfg!(windows) { "tsc.exe" } else { "tsc" };
    let p = repo_root.join("sidecar/node_modules/@typescript").join(format!("typescript-{os}-{arch}")).join("lib").join(exe);
    p.is_file().then_some(p)
}

/// Whether tsc is told file names are case-insensitive (`--useCaseSensitiveFileNames`): on macOS and Windows.
pub const CASE_INSENSITIVE: bool = cfg!(any(windows, target_os = "macos"));

/// A path as tsc names it, for telling whether two paths are one file: `/`-separated, without
/// the verbatim prefix `canonicalize` gives Windows paths (`\\?\C:\…`), without a trailing `/`,
/// and lowercased when tsc is told file names are case-insensitive, since it returns them
/// lowercased then (`/users/me/…` for `/Users/me/…`).
fn path_key(path: &str, case_insensitive: bool) -> String {
    let slashed = path.replace('\\', "/");
    let plain = slashed.strip_prefix("//?/").unwrap_or(&slashed).trim_end_matches('/');
    if case_insensitive { plain.to_lowercase() } else { plain.to_owned() }
}

/// A path as tsc is given it: without the verbatim prefix `canonicalize` gives Windows paths
/// (`\\?\C:\…`, `\\?\UNC\server\share\…`), which tsc finds no project at
/// (`createSnapshot` returned none on Windows CI).
fn for_tsc(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{share}");
    }
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

/// Which of `files` (relative to `root`, `/`-separated) `path` names, `path` being a path tsc
/// returned. Paths are compared by `path_key`.
pub fn workspace_file<'a>(root: &Path, path: &Path, files: impl IntoIterator<Item = &'a str>, case_insensitive: bool) -> Option<usize> {
    let root = path_key(&root.to_string_lossy(), case_insensitive);
    let path = path_key(&path.to_string_lossy(), case_insensitive);
    let rel = path.strip_prefix(&root)?.strip_prefix('/')?;
    files.into_iter().position(|f| if case_insensitive { f.to_lowercase() == rel } else { f == rel })
}

/// UTF-16 offset of the UTF-8 byte offset `byte` in `text`.
#[must_use]
pub fn utf16_offset(text: &str, byte: usize) -> usize {
    text.char_indices().take_while(|(i, _)| *i < byte).map(|(_, c)| c.len_utf16()).sum()
}

impl Tsgo {
    /// Starts the compiler and opens the project described by `tsconfig`.
    ///
    /// # Errors
    ///
    /// When the compiler does not start or answer (`TsgoError::Io`, `TsgoError::Protocol`), or it
    /// opens no project for `tsconfig` (`TsgoError::Protocol`, `TsgoError::Server`).
    pub fn open(tsc: &Path, tsconfig: &Path) -> Result<Self, TsgoError> {
        let cwd = tsconfig.parent().unwrap_or_else(|| Path::new("."));
        let mut cmd = Command::new(tsc);
        cmd.arg("--api")
            .arg("--cwd")
            .arg(for_tsc(cwd))
            .arg(format!("--useCaseSensitiveFileNames={}", !CASE_INSENSITIVE))
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            /// No console for tsc: the app runs without one, and Windows opens a new console window
            /// for a console program started by a program that has none. tsc talks over a pipe.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let (child, reader, writer) = if cfg!(windows) {
            // On Windows the server talks over a named pipe it creates (`--pipe`).
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            let pipe = format!(r"\\.\pipe\flowmap-tsc-{}-{nanos}", std::process::id());
            let child = cmd.arg("--pipe").arg(&pipe).stdin(Stdio::null()).stdout(Stdio::null()).spawn()?;
            let mut file = None;
            for _ in 0..500 {
                match std::fs::OpenOptions::new().read(true).write(true).open(&pipe) {
                    Ok(f) => {
                        file = Some(f);
                        break;
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                }
            }
            let file = file.ok_or_else(|| TsgoError::Protocol("timed out opening the tsc pipe".into()))?;
            let reader: Box<dyn Read + Send> = Box::new(file.try_clone()?);
            let writer: Box<dyn Write + Send> = Box::new(file);
            (child, reader, writer)
        } else {
            let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
            let writer: Box<dyn Write + Send> = Box::new(child.stdin.take().ok_or_else(|| TsgoError::Protocol("no stdin".into()))?);
            let reader: Box<dyn Read + Send> = Box::new(child.stdout.take().ok_or_else(|| TsgoError::Protocol("no stdout".into()))?);
            (child, reader, writer)
        };
        let stdin = BufWriter::new(writer);
        let stdout = BufReader::new(reader);
        let mut t = Self { child, stdin, stdout, snapshot: 0, project: 0, files: std::collections::HashMap::new() };
        t.request("initialize", &Value::Null)?;
        let snap = t.request("createSnapshot", &json!({ "openProjects": [for_tsc(tsconfig)] }))?;
        t.snapshot =
            snap.get("snapshot").and_then(Value::as_u64).ok_or_else(|| TsgoError::Protocol("createSnapshot: no snapshot".into()))?;
        t.project = snap
            .pointer("/projects/0/handle")
            .and_then(Value::as_u64)
            .ok_or_else(|| TsgoError::Protocol("createSnapshot: no project".into()))?;
        Ok(t)
    }

    /// Moves to a new snapshot that sees the files that changed on disk since the last
    /// one; the compiler re-checks only what they affect. The old snapshot is released.
    ///
    /// # Errors
    ///
    /// When the compiler stops answering or refuses the update.
    pub fn update(&mut self, changes: &FileChanges) -> Result<(), TsgoError> {
        let list = |v: &[PathBuf]| v.iter().map(|p| for_tsc(p)).collect::<Vec<_>>();
        let snap = self.request(
            "updateSnapshot",
            &json!({
                "snapshot": self.snapshot,
                // The changed project is rebuilt now, not left dirty with its old program.
                "changes": { "ensurePrograms": true, "fileNotifications": {
                    "changed": list(&changes.changed),
                    "created": list(&changes.created),
                    "deleted": list(&changes.deleted),
                } }
            }),
        )?;
        let next = snap.get("snapshot").and_then(Value::as_u64).ok_or_else(|| TsgoError::Protocol("updateSnapshot: no snapshot".into()))?;
        // Only replaced projects come back; an empty list keeps the handle.
        if let Some(h) = snap.pointer("/projects/0/handle").and_then(Value::as_u64) {
            self.project = h;
        }
        if next != self.snapshot {
            let old = std::mem::replace(&mut self.snapshot, next);
            self.request("release", &json!({ "snapshot": old }))?;
        }
        for p in changes.changed.iter().chain(&changes.created).chain(&changes.deleted) {
            self.files.remove(&path_key(&p.to_string_lossy(), CASE_INSENSITIVE));
        }
        Ok(())
    }

    /// The declarations of the call signatures of the value at `position` (UTF-16 units).
    ///
    /// # Errors
    ///
    /// When the compiler stops answering or refuses the request.
    pub fn callee_declarations(&mut self, file: &Path, position: usize) -> Result<Vec<Declaration>, TsgoError> {
        let ty = self.request(
            "getTypeAtPosition",
            &json!({ "snapshot": self.snapshot, "project": self.project,
                    "file": for_tsc(file), "position": position }),
        )?;
        let Some(ty) = ty.get("id").and_then(Value::as_u64) else {
            return Ok(Vec::new());
        };
        let sigs =
            self.request("getSignaturesOfType", &json!({ "snapshot": self.snapshot, "project": self.project, "type": ty, "kind": 0 }))?;
        let mut out = Vec::new();
        for sig in sigs.as_array().into_iter().flatten() {
            // A declaration handle is `<index>.<kind>.<fileKey>.<path>`; requests take `<index>.<fileKey>`.
            let Some(handle) = sig["declaration"].as_str() else {
                continue;
            };
            let mut parts = handle.splitn(4, '.');
            let (Some(index), Some(_kind), Some(key), Some(path)) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
                continue;
            };
            let sym = self.request(
                "getSymbolOfNode",
                &json!({ "snapshot": self.snapshot, "project": self.project,
                        "location": format!("{index}.{key}") }),
            )?;
            let end = index.parse::<usize>().ok().and_then(|i| self.node_end(path, i).ok().flatten());
            if let Some(name) = sym.get("name").and_then(Value::as_str) {
                out.push(Declaration { path: PathBuf::from(path), name: name.to_owned(), end });
            }
        }
        Ok(out)
    }

    /// The type at `position` (UTF-16 units), as the checker prints it.
    ///
    /// # Errors
    ///
    /// When the compiler stops answering or refuses the request.
    pub fn type_string_at(&mut self, file: &Path, position: usize) -> Result<Option<String>, TsgoError> {
        let ty = self.request(
            "getTypeAtPosition",
            &json!({ "snapshot": self.snapshot, "project": self.project,
                    "file": for_tsc(file), "position": position }),
        )?;
        let Some(ty) = ty.get("id").and_then(Value::as_u64) else {
            return Ok(None);
        };
        let s = self.request("typeToString", &json!({ "snapshot": self.snapshot, "project": self.project, "type": ty }))?;
        Ok(s.as_str().map(str::to_owned))
    }

    /// The end offset of node `index` in `path`'s binary source file.
    fn node_end(&mut self, path: &str, index: usize) -> Result<Option<usize>, TsgoError> {
        let key = path_key(path, CASE_INSENSITIVE);
        if !self.files.contains_key(&key) {
            let bytes = self.request_raw("getSourceFile", &json!({ "snapshot": self.snapshot, "project": self.project, "file": path }))?;
            self.files.insert(key.clone(), bytes);
        }
        #[expect(clippy::indexing_slicing, reason = "the file's bytes were put in just above")]
        let b = &self.files[&key];
        let u32_at = |o: usize| b.get(o..o + 4).and_then(|x| <[u8; 4]>::try_from(x).ok()).map(|x| u32::from_le_bytes(x) as usize);
        let Some(nodes) = u32_at(HEADER_OFFSET_NODES) else {
            return Ok(None);
        };
        Ok(u32_at(nodes + index * NODE_LEN + NODE_OFFSET_END))
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, TsgoError> {
        let body = self.request_raw(method, params)?;
        if body.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&body).map_err(|e| TsgoError::Protocol(e.to_string()))
    }

    fn request_raw(&mut self, method: &str, params: &Value) -> Result<Vec<u8>, TsgoError> {
        let payload = serde_json::to_vec(&params).map_err(|e| TsgoError::Protocol(e.to_string()))?;
        self.stdin.write_all(&[0x93, MSG_REQUEST])?;
        write_bin(&mut self.stdin, method.as_bytes())?;
        write_bin(&mut self.stdin, &payload)?;
        self.stdin.flush()?;
        let mut head = [0_u8; 2];
        self.stdout.read_exact(&mut head)?;
        if head[0] != 0x93 {
            return Err(TsgoError::Protocol(format!("expected 0x93, got {:#x}", head[0])));
        }
        let kind = if head[1] == 0xcc { self.byte()? } else { head[1] };
        let name = self.read_bin()?;
        let body = self.read_bin()?;
        if name != method.as_bytes() {
            return Err(TsgoError::Protocol(format!("response for another method ({method})")));
        }
        match kind {
            MSG_RESPONSE => Ok(body),
            MSG_ERROR => Err(TsgoError::Server(String::from_utf8_lossy(&body).into_owned())),
            other => Err(TsgoError::Protocol(format!("unexpected message type {other}"))),
        }
    }

    fn byte(&mut self) -> Result<u8, TsgoError> {
        let mut b = [0_u8; 1];
        self.stdout.read_exact(&mut b)?;
        Ok(b[0])
    }

    fn read_bin(&mut self) -> Result<Vec<u8>, TsgoError> {
        let len = match self.byte()? {
            0xc4 => self.byte()? as usize,
            0xc5 => {
                let mut b = [0_u8; 2];
                self.stdout.read_exact(&mut b)?;
                u16::from_be_bytes(b) as usize
            }
            0xc6 => {
                let mut b = [0_u8; 4];
                self.stdout.read_exact(&mut b)?;
                u32::from_be_bytes(b) as usize
            }
            m => return Err(TsgoError::Protocol(format!("expected bin, got {m:#x}"))),
        };
        let mut buf = vec![0_u8; len];
        self.stdout.read_exact(&mut buf)?;
        Ok(buf)
    }
}

fn write_bin(w: &mut impl Write, data: &[u8]) -> std::io::Result<()> {
    let n = data.len();
    if let Ok(n) = u8::try_from(n) {
        w.write_all(&[0xc4, n])?;
    } else if let Ok(n) = u16::try_from(n) {
        w.write_all(&[0xc5])?;
        w.write_all(&n.to_be_bytes())?;
    } else {
        let n = u32::try_from(n)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("a MessagePack bin holds at most 4 GiB ({e})")))?;
        w.write_all(&[0xc6])?;
        w.write_all(&n.to_be_bytes())?;
    }
    w.write_all(data)
}

impl std::fmt::Debug for Tsgo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The pipes and the cached file bytes say nothing useful.
        f.debug_struct("Tsgo")
            .field("pid", &self.child.id())
            .field("snapshot", &self.snapshot)
            .field("project", &self.project)
            .finish_non_exhaustive()
    }
}

impl Drop for Tsgo {
    fn drop(&mut self) {
        drop(self.child.kill());
        drop(self.child.wait());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_count_code_units() {
        let text = "// Größe 🙂\nx";
        let byte = text.find('x').unwrap();
        assert_eq!(byte, 16);
        assert_eq!(utf16_offset(text, byte), 12);
    }

    #[test]
    fn watched_files_and_config_changes() {
        assert!(is_source(Path::new("/p/src/a.tsx")));
        assert!(is_source(Path::new("/p/tsconfig.json")));
        assert!(!is_source(Path::new("/p/node_modules/x/index.ts")));
        assert!(!is_source(Path::new("/p/dist/a.js")));
        assert!(!is_source(Path::new("/p/README.md")));
        let only = |p: &str| FileChanges { changed: vec![PathBuf::from(p)], ..FileChanges::default() };
        assert!(touches_config(&only("/p/tsconfig.base.json")));
        assert!(touches_config(&only("/p/packages/a/package.json")));
        assert!(!touches_config(&only("/p/src/config.json")));
        assert!(!touches_config(&only("/p/src/a.ts")));
    }

    #[test]
    fn declarations_map_back_to_workspace_files_as_tsc_compares_paths() {
        let root = Path::new("/Users/me/IdeaProjects/app/src");
        let files = ["App.ts", "ui/Modal.tsx"];
        let file = |path: &str, insensitive: bool| workspace_file(root, Path::new(path), files, insensitive);
        // Told file names are case-insensitive (macOS, Windows), tsc returns them lowercased.
        assert_eq!(file("/users/me/ideaprojects/app/src/app.ts", true), Some(0));
        assert_eq!(file("/users/me/ideaprojects/app/src/ui/modal.tsx", true), Some(1));
        assert_eq!(file("/Users/me/IdeaProjects/app/src/App.ts", true), Some(0));
        // Case-sensitive (Linux): paths come back as written, and case still tells files apart.
        assert_eq!(file("/Users/me/IdeaProjects/app/src/ui/Modal.tsx", false), Some(1));
        assert_eq!(file("/users/me/ideaprojects/app/src/app.ts", false), None);
        // Outside the project, or not one of its files.
        assert_eq!(file("/users/me/ideaprojects/app/other.ts", true), None);
        assert_eq!(file("/users/me/ideaprojects/app/src/gone.ts", true), None);
    }

    #[test]
    fn a_filesystem_root_or_a_verbatim_windows_root_still_contains_its_files() {
        let files = ["App.ts"];
        let file = |root: &str, path: &str| workspace_file(Path::new(root), Path::new(path), files, true);
        assert_eq!(file("/", "/app.ts"), Some(0));
        assert_eq!(file(r"C:\", "c:/app.ts"), Some(0));
        // `canonicalize` gives Windows roots a verbatim prefix; tsc's paths have none.
        assert_eq!(file(r"\\?\C:\Users\me\app", "c:/users/me/app/app.ts"), Some(0));
        assert_eq!(file("/", "app.ts"), None);
    }

    #[test]
    fn tsc_is_given_paths_without_the_verbatim_prefix() {
        assert_eq!(for_tsc(Path::new(r"\\?\D:\a\flowmap\tsconfig.json")), r"D:\a\flowmap\tsconfig.json");
        assert_eq!(for_tsc(Path::new(r"\\?\UNC\server\share\tsconfig.json")), r"\\server\share\tsconfig.json");
        assert_eq!(for_tsc(Path::new("/Users/me/app/tsconfig.json")), "/Users/me/app/tsconfig.json");
    }

    #[test]
    fn the_watcher_and_tsc_name_one_file_by_one_key() {
        // The source-file cache is filled with tsc's paths and emptied with the watcher's.
        assert_eq!(path_key("/Users/me/App/src/App.ts", true), path_key("/users/me/app/src/app.ts", true));
        assert_eq!(path_key(r"\\?\C:\Users\me\App.ts", true), path_key("c:/users/me/app.ts", true));
        assert_ne!(path_key("/Users/me/App.ts", false), path_key("/users/me/app.ts", false));
        assert_eq!(path_key("/Users/me/App.ts", false), "/Users/me/App.ts");
    }
}
