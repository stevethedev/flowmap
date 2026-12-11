//! Opening the code a box or a line stands for, in the person's editor (design: Jumping to
//! the code). The path is always one the analysis found inside the use case's source
//! folder, checked again here; the webview names boxes, never paths. The editor is reached
//! by its URL scheme, handed to the system's opener as one argument, never through a shell.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The editors Flowmap knows, by the id the webview and the settings use.
pub const EDITORS: &[(&str, &str)] = &[
    ("vscode", "VS Code"),
    ("cursor", "Cursor"),
    ("idea", "IntelliJ IDEA"),
    ("webstorm", "WebStorm"),
    ("zed", "Zed"),
    ("default", "The file's default app"),
];

pub fn known(editor: &str) -> bool {
    EDITORS.iter().any(|(id, _)| *id == editor)
}

/// `rel` inside `src`, as a file that is there and reached through no link.
pub fn inside(src: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() || rel.starts_with('/') || rel.split('/').any(|p| p == ".." || p.is_empty()) {
        return Err(format!("not a path inside the source folder: {rel}"));
    }
    let base = src.canonicalize().map_err(|e| e.to_string())?;
    let joined = base.join(rel);
    let real = joined.canonicalize().map_err(|e| format!("{rel}: {e}"))?;
    // Canonical and as joined are the same only when no part of it is a link.
    if real != joined || !real.starts_with(&base) {
        return Err(format!("{rel} is reached through a link"));
    }
    if !std::fs::symlink_metadata(&real)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err(format!("{rel} is not a file"));
    }
    Ok(real)
}

/// Bytes outside the unreserved set, and `/` in a query value, as `%XX`.
fn encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        let keep = b.is_ascii_alphanumeric() || b"-._~".contains(&b) || (keep_slash && b == b'/');
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What the system opener is handed for `editor`: a URL that opens `path` at `line`, or
/// the path itself for the default app.
pub fn target(editor: &str, path: &Path, line: u32) -> Result<String, String> {
    let p = path.to_str().ok_or("the path is not text")?;
    // On Windows a drive path is `/C:/…` in a URL.
    let url_path = if p.starts_with('/') {
        encode(p, true)
    } else {
        format!("/{}", encode(&p.replace('\\', "/"), true))
    };
    Ok(match editor {
        "vscode" | "cursor" | "zed" => format!("{editor}://file{url_path}:{line}"),
        "idea" | "webstorm" => format!("{editor}://open?file={}&line={line}", encode(p, false)),
        "default" => p.to_string(),
        other => return Err(format!("unknown editor {other}")),
    })
}

/// Hands `target` to the system's opener.
pub fn open(target: &str) -> Result<(), String> {
    let mut cmd = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(target_os = "windows") {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        Command::new("xdg-open")
    };
    // A target starting with `-` would read as an option.
    if target.starts_with('-') {
        return Err("not a path or URL".into());
    }
    cmd.arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open the editor: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_open_the_file_at_its_line() {
        let p = Path::new("/Users/me/my app/src/a#b.ts");
        assert_eq!(
            target("vscode", p, 12).unwrap(),
            "vscode://file/Users/me/my%20app/src/a%23b.ts:12"
        );
        assert_eq!(
            target("idea", p, 3).unwrap(),
            "idea://open?file=%2FUsers%2Fme%2Fmy%20app%2Fsrc%2Fa%23b.ts&line=3"
        );
        assert_eq!(
            target("default", p, 3).unwrap(),
            "/Users/me/my app/src/a#b.ts"
        );
        assert!(target("vim -c", p, 1).is_err());
    }

    #[test]
    fn only_files_inside_and_never_through_a_link() {
        let tmp = std::env::temp_dir().join(format!("flowmap-editor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("src/a")).unwrap();
        std::fs::write(tmp.join("src/a/x.ts"), "x").unwrap();
        std::fs::write(tmp.join("secret.ts"), "s").unwrap();
        let src = tmp.join("src");
        assert!(inside(&src, "a/x.ts").is_ok());
        assert!(inside(&src, "../secret.ts").is_err());
        assert!(inside(&src, "/etc/passwd").is_err());
        assert!(inside(&src, "a").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.join("secret.ts"), src.join("link.ts")).unwrap();
            assert!(inside(&src, "link.ts").is_err());
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
