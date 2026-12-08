//! Tier 2: type queries answered by TypeScript 7's native compiler, `tsc --api`.
//!
//! The compiler speaks a synchronous protocol over stdin/stdout: each message is a
//! MessagePack array `[type, method, payload]` with `method` and `payload` as `bin`, and the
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
}

/// A function declaration the checker points to.
#[derive(Debug, PartialEq, Eq)]
pub struct Declaration {
    pub path: PathBuf,
    pub name: String,
}

#[derive(Debug)]
pub enum TsgoError {
    Io(std::io::Error),
    Protocol(String),
    Server(String),
}

impl std::fmt::Display for TsgoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TsgoError::Io(e) => write!(f, "tsc: {e}"),
            TsgoError::Protocol(e) => write!(f, "tsc protocol: {e}"),
            TsgoError::Server(e) => write!(f, "tsc: {e}"),
        }
    }
}

impl From<std::io::Error> for TsgoError {
    fn from(e: std::io::Error) -> Self {
        TsgoError::Io(e)
    }
}

/// The pinned compiler shipped for this platform in the dev tree, if installed.
/// The app bundles the same binary as a Tauri sidecar and passes its path instead.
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
    let p = repo_root
        .join("sidecar/node_modules/@typescript")
        .join(format!("typescript-{os}-{arch}"))
        .join("lib")
        .join(exe);
    p.is_file().then_some(p)
}

/// UTF-16 offset of the UTF-8 byte offset `byte` in `text`.
pub fn utf16_offset(text: &str, byte: usize) -> usize {
    text[..byte.min(text.len())].encode_utf16().count()
}

impl Tsgo {
    /// Starts the compiler and opens the project described by `tsconfig`.
    pub fn open(tsc: &Path, tsconfig: &Path) -> Result<Tsgo, TsgoError> {
        let cwd = tsconfig.parent().unwrap_or(Path::new("."));
        let mut cmd = Command::new(tsc);
        cmd.arg("--api")
            .arg("--cwd")
            .arg(cwd)
            .arg(format!(
                "--useCaseSensitiveFileNames={}",
                !cfg!(any(windows, target_os = "macos"))
            ))
            .stderr(Stdio::null());
        let (child, reader, writer) = if cfg!(windows) {
            // On Windows the server talks over a named pipe it creates (`--pipe`).
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let pipe = format!(r"\\.\pipe\flowmap-tsc-{}-{nanos}", std::process::id());
            let child = cmd
                .arg("--pipe")
                .arg(&pipe)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .spawn()?;
            let mut file = None;
            for _ in 0..500 {
                match std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&pipe)
                {
                    Ok(f) => {
                        file = Some(f);
                        break;
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                }
            }
            let file =
                file.ok_or_else(|| TsgoError::Protocol("timed out opening the tsc pipe".into()))?;
            let reader: Box<dyn Read + Send> = Box::new(file.try_clone()?);
            let writer: Box<dyn Write + Send> = Box::new(file);
            (child, reader, writer)
        } else {
            let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
            let writer: Box<dyn Write + Send> = Box::new(
                child
                    .stdin
                    .take()
                    .ok_or(TsgoError::Protocol("no stdin".into()))?,
            );
            let reader: Box<dyn Read + Send> = Box::new(
                child
                    .stdout
                    .take()
                    .ok_or(TsgoError::Protocol("no stdout".into()))?,
            );
            (child, reader, writer)
        };
        let stdin = BufWriter::new(writer);
        let stdout = BufReader::new(reader);
        let mut t = Tsgo {
            child,
            stdin,
            stdout,
            snapshot: 0,
            project: 0,
        };
        t.request("initialize", Value::Null)?;
        let snap = t.request(
            "createSnapshot",
            json!({ "openProjects": [tsconfig.to_string_lossy()] }),
        )?;
        t.snapshot = snap["snapshot"]
            .as_u64()
            .ok_or_else(|| TsgoError::Protocol("createSnapshot: no snapshot".into()))?;
        t.project = snap["projects"][0]["handle"]
            .as_u64()
            .ok_or_else(|| TsgoError::Protocol("createSnapshot: no project".into()))?;
        Ok(t)
    }

    /// The declarations of the call signatures of the value at `position` (UTF-16 units).
    pub fn callee_declarations(
        &mut self,
        file: &Path,
        position: usize,
    ) -> Result<Vec<Declaration>, TsgoError> {
        let ty = self.request(
            "getTypeAtPosition",
            json!({ "snapshot": self.snapshot, "project": self.project,
                    "file": file.to_string_lossy(), "position": position }),
        )?;
        let Some(ty) = ty["id"].as_u64() else {
            return Ok(Vec::new());
        };
        let sigs = self.request(
            "getSignaturesOfType",
            json!({ "snapshot": self.snapshot, "project": self.project, "type": ty, "kind": 0 }),
        )?;
        let mut out = Vec::new();
        for sig in sigs.as_array().into_iter().flatten() {
            // A declaration handle is `<index>.<kind>.<fileKey>.<path>`; requests take `<index>.<fileKey>`.
            let Some(handle) = sig["declaration"].as_str() else {
                continue;
            };
            let mut parts = handle.splitn(4, '.');
            let (Some(index), Some(_kind), Some(key), Some(path)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let sym = self.request(
                "getSymbolOfNode",
                json!({ "snapshot": self.snapshot, "project": self.project,
                        "location": format!("{index}.{key}") }),
            )?;
            if let Some(name) = sym["name"].as_str() {
                out.push(Declaration {
                    path: PathBuf::from(path),
                    name: name.to_string(),
                });
            }
        }
        Ok(out)
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, TsgoError> {
        let payload =
            serde_json::to_vec(&params).map_err(|e| TsgoError::Protocol(e.to_string()))?;
        self.stdin.write_all(&[0x93, MSG_REQUEST])?;
        write_bin(&mut self.stdin, method.as_bytes())?;
        write_bin(&mut self.stdin, &payload)?;
        self.stdin.flush()?;
        let mut head = [0u8; 2];
        self.stdout.read_exact(&mut head)?;
        if head[0] != 0x93 {
            return Err(TsgoError::Protocol(format!(
                "expected 0x93, got {:#x}",
                head[0]
            )));
        }
        let kind = if head[1] == 0xcc {
            self.byte()?
        } else {
            head[1]
        };
        let name = self.read_bin()?;
        let body = self.read_bin()?;
        if name != method.as_bytes() {
            return Err(TsgoError::Protocol(format!(
                "response for another method ({method})"
            )));
        }
        match kind {
            MSG_RESPONSE if body.is_empty() => Ok(Value::Null),
            MSG_RESPONSE => {
                serde_json::from_slice(&body).map_err(|e| TsgoError::Protocol(e.to_string()))
            }
            MSG_ERROR => Err(TsgoError::Server(
                String::from_utf8_lossy(&body).into_owned(),
            )),
            other => Err(TsgoError::Protocol(format!(
                "unexpected message type {other}"
            ))),
        }
    }

    fn byte(&mut self) -> Result<u8, TsgoError> {
        let mut b = [0u8; 1];
        self.stdout.read_exact(&mut b)?;
        Ok(b[0])
    }

    fn read_bin(&mut self) -> Result<Vec<u8>, TsgoError> {
        let len = match self.byte()? {
            0xc4 => self.byte()? as usize,
            0xc5 => {
                let mut b = [0u8; 2];
                self.stdout.read_exact(&mut b)?;
                u16::from_be_bytes(b) as usize
            }
            0xc6 => {
                let mut b = [0u8; 4];
                self.stdout.read_exact(&mut b)?;
                u32::from_be_bytes(b) as usize
            }
            m => return Err(TsgoError::Protocol(format!("expected bin, got {m:#x}"))),
        };
        let mut buf = vec![0u8; len];
        self.stdout.read_exact(&mut buf)?;
        Ok(buf)
    }
}

fn write_bin(w: &mut impl Write, data: &[u8]) -> std::io::Result<()> {
    let n = data.len();
    if n < 0x100 {
        w.write_all(&[0xc4, n as u8])?;
    } else if n < 0x1_0000 {
        w.write_all(&[0xc5])?;
        w.write_all(&(n as u16).to_be_bytes())?;
    } else {
        w.write_all(&[0xc6])?;
        w.write_all(&(n as u32).to_be_bytes())?;
    }
    w.write_all(data)
}

impl Drop for Tsgo {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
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
}
