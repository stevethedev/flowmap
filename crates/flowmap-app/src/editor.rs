//! Opening the code a box or a line stands for, in the person's editor (design: Jumping to
//! the code). The path is always one the analysis found inside the use case's source
//! folder, checked again here; the webview names boxes, never paths. The editor is reached
//! by its URL scheme, handed to the system's opener as one argument, or on Windows, for a
//! `JetBrains` IDE, by running its launcher with the file and line as arguments; never
//! through a shell.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The editors Flowmap knows, by the id the webview and the settings use.
pub(crate) const EDITORS: &[(&str, &str)] = &[
    ("vscode", "VS Code"),
    ("cursor", "Cursor"),
    ("idea", "IntelliJ IDEA"),
    ("webstorm", "WebStorm"),
    ("zed", "Zed"),
    ("default", "The file's default app"),
];

pub(crate) fn known(editor: &str) -> bool {
    EDITORS.iter().any(|(id, _)| *id == editor)
}

/// `rel` inside `src`, as a file that is there and reached through no link.
pub(crate) fn inside(src: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() || rel.starts_with('/') || rel.split('/').any(|p| p == ".." || p.is_empty()) {
        return Err(format!("not a path inside the source folder: {rel}"));
    }
    let base = src.canonicalize().map_err(|e| e.to_string())?;
    let joined = base.join(rel);
    let canonical = joined.canonicalize().map_err(|e| format!("{rel}: {e}"))?;
    // Canonical and as joined are the same only when no part of it is a link.
    if canonical != joined || !canonical.starts_with(&base) {
        return Err(format!("{rel} is reached through a link"));
    }
    if !std::fs::symlink_metadata(&canonical).map_err(|e| e.to_string())?.is_file() {
        return Err(format!("{rel} is not a file"));
    }
    Ok(canonical)
}

/// Bytes outside the unreserved set, and `/` in a query value, as `%XX`.
fn encode(s: &str, keep_slash: bool) -> Result<String, std::fmt::Error> {
    let mut out = String::new();
    for b in s.bytes() {
        let keep = b.is_ascii_alphanumeric() || b"-._~".contains(&b) || (keep_slash && b == b'/');
        if keep {
            out.push(b as char);
        } else {
            write!(out, "%{b:02X}")?;
        }
    }
    Ok(out)
}

/// How code is opened: a URL (or, for the default app, a path) handed to the system's opener, or
/// an IDE's own launcher run with the file and line as separate arguments.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Launch {
    Url(String),
    Ide { exe: PathBuf, line: u32, path: String },
}

/// A `JetBrains` IDE as Windows installs it: no installer registers its URL scheme there, so
/// its launcher is found in the folders the standalone installer and Toolbox use.
struct JetBrains {
    product: &'static str,
    exe: &'static str,
    /// Old Toolbox's folders under `Toolbox\apps`.
    toolbox: &'static [&'static str],
}

const IDEA: JetBrains = JetBrains { product: "IntelliJ IDEA", exe: "idea64.exe", toolbox: &["IDEA-U", "IDEA-C"] };
const WEBSTORM: JetBrains = JetBrains { product: "WebStorm", exe: "webstorm64.exe", toolbox: &["WebStorm"] };

/// `path` as a person writes it: without the verbatim prefix `canonicalize` gives Windows
/// paths (`\\?\C:\…`, `\\?\UNC\server\share\…`), which editors do not read.
fn plain(text: &str) -> String {
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{share}");
    }
    text.strip_prefix(r"\\?\").unwrap_or(text).to_owned()
}

/// `path` as a URL's path: `/Users/…`, `/C:/Users/…` (the drive's colon kept), `//server/share/…`.
/// A Unix path keeps its backslashes, which are part of a file's name there (`%5C`).
fn url_path(path: &str) -> Result<String, std::fmt::Error> {
    if path.starts_with('/') {
        return encode(path, true);
    }
    let slashed = path.replace('\\', "/");
    if let [drive, b':', b'/', ..] = slashed.as_bytes()
        && drive.is_ascii_alphabetic()
    {
        let (head, rest) = slashed.split_at_checked(2).ok_or(std::fmt::Error)?;
        return Ok(format!("/{head}{}", encode(rest, true)?));
    }
    let encoded = encode(&slashed, true)?;
    Ok(if encoded.starts_with('/') { encoded } else { format!("/{encoded}") })
}

/// The URL that opens `path` at `line` in `editor`, or the path itself for the default app.
fn link(editor: &str, path: &str, line: u32) -> Result<String, String> {
    let fmt = |e: std::fmt::Error| e.to_string();
    Ok(match editor {
        "vscode" | "cursor" | "zed" => format!("{editor}://file{}:{line}", url_path(path).map_err(fmt)?),
        "idea" | "webstorm" => format!("{editor}://open?file={}&line={line}", encode(path, false).map_err(fmt)?),
        "default" => path.to_owned(),
        other => return Err(format!("unknown editor {other}")),
    })
}

/// How to open `path` at `line` in `editor`. On Windows a `JetBrains` IDE runs its launcher;
/// everywhere else, and for every other editor, the system's opener gets a URL.
pub(crate) fn target(editor: &str, path: &Path, line: u32) -> Result<Launch, String> {
    let path = plain(path.to_str().ok_or("the path is not text")?);
    let ide = match editor {
        "idea" => Some(IDEA),
        "webstorm" => Some(WEBSTORM),
        _ => None,
    };
    if let Some(ide) = ide.filter(|_| cfg!(target_os = "windows")) {
        let exe = find_ide(&install_roots(), &ide)
            .ok_or_else(|| format!("{} was not found in Program Files or JetBrains Toolbox's folders", ide.product))?;
        return Ok(Launch::Ide { exe, line, path });
    }
    link(editor, &path, line).map(Launch::Url)
}

/// The folders Windows installs programs under: Program Files for the standalone installer,
/// the user's local app data for Toolbox.
fn install_roots() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect()
}

/// The folders in `dir` reached through no link, with their names.
fn folders(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok().map(|name| (name, e.path())))
        .collect()
}

/// The newest launcher of `ide` under `roots` (by when it was written: an update rewrites it):
/// `JetBrains\<Product> <version>` (standalone installer), `Programs\<Product>…` (Toolbox 2),
/// `JetBrains\Toolbox\apps\<code>\<channel>\<build>` (older Toolbox), each with `bin\<exe>`. Only
/// an `.exe` file reached through no link below its root counts, never a script
/// (`scripts\idea.cmd` would run through `cmd.exe`).
fn find_ide(roots: &[PathBuf], ide: &JetBrains) -> Option<PathBuf> {
    let mut installs = Vec::new();
    for root in roots {
        for parent in [root.join("JetBrains"), root.join("Programs")] {
            installs.extend(folders(&parent).into_iter().filter(|(name, _)| name.starts_with(ide.product)).map(|(_, dir)| (root, dir)));
        }
        for code in ide.toolbox {
            for (_, channel) in folders(&root.join("JetBrains").join("Toolbox").join("apps").join(code)) {
                installs.extend(folders(&channel).into_iter().map(|(_, dir)| (root, dir)));
            }
        }
    }
    installs
        .into_iter()
        .map(|(root, dir)| (root, dir.join("bin").join(ide.exe)))
        .filter(|(root, exe)| linkless_below(root, exe))
        .filter_map(|(_, exe)| {
            let meta = std::fs::symlink_metadata(&exe).ok()?;
            meta.is_file().then_some(())?;
            Some((meta.modified().ok()?, exe))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, exe)| exe)
}

/// Whether `path`, under `root`, is reached through no link below the root. The root itself
/// may be one: some machines move Program Files or the user's app data.
fn linkless_below(root: &Path, path: &Path) -> bool {
    let (Ok(base), Ok(rel)) = (root.canonicalize(), path.strip_prefix(root)) else { return false };
    // Canonical and as joined are the same only when no part below the root is a link.
    path.canonicalize().is_ok_and(|real| real == base.join(rel))
}

/// Opens what `target` names: a URL through the system's opener, or an IDE's launcher.
pub(crate) fn open(target: Launch) -> Result<(), String> {
    match target {
        Launch::Url(url) => open_url(&url),
        Launch::Ide { exe, line, path } => run_ide(&exe, line, &path),
    }
}

/// Hands `target` to the system's opener.
fn open_url(target: &str) -> Result<(), String> {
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
    spawn(cmd.arg(target))
}

/// Runs a `JetBrains` launcher: `idea64.exe --line <line> <path>`, which hands the file to a
/// running IDE or starts one.
fn run_ide(exe: &Path, line: u32, path: &str) -> Result<(), String> {
    if path.starts_with('-') {
        return Err("not a path".into());
    }
    spawn(Command::new(exe).arg("--line").arg(line.to_string()).arg(path))
}

fn spawn(cmd: &mut Command) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        /// No console for a launcher that is a console program: the app runs without one, and
        /// Windows would open a new console window for it. GUI programs ignore the flag.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.stdin(std::process::Stdio::null())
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
        let p = "/Users/me/my app/src/a#b.ts";
        assert_eq!(link("vscode", p, 12).unwrap(), "vscode://file/Users/me/my%20app/src/a%23b.ts:12");
        assert_eq!(link("idea", p, 3).unwrap(), "idea://open?file=%2FUsers%2Fme%2Fmy%20app%2Fsrc%2Fa%23b.ts&line=3");
        assert_eq!(link("default", p, 3).unwrap(), "/Users/me/my app/src/a#b.ts");
        link("vim -c", p, 1).unwrap_err();
        target("vim -c", Path::new(p), 1).unwrap_err();
    }

    #[test]
    fn windows_paths_lose_the_verbatim_prefix() {
        let p = Path::new(r"\\?\C:\Users\me\my app\a#b.ts");
        assert_eq!(target("vscode", p, 12).unwrap(), Launch::Url("vscode://file/C:/Users/me/my%20app/a%23b.ts:12".into()));
        assert_eq!(target("default", p, 12).unwrap(), Launch::Url(r"C:\Users\me\my app\a#b.ts".into()));
        assert_eq!(link("cursor", r"C:\src\a.ts", 2).unwrap(), "cursor://file/C:/src/a.ts:2");
        assert_eq!(link("idea", r"C:\src\a.ts", 2).unwrap(), "idea://open?file=C%3A%5Csrc%5Ca.ts&line=2");
    }

    #[test]
    fn unix_paths_keep_their_backslashes() {
        assert_eq!(link("vscode", r"/tmp/a\b.ts", 3).unwrap(), "vscode://file/tmp/a%5Cb.ts:3");
    }

    #[test]
    fn unc_shares_keep_their_server() {
        assert_eq!(plain(r"\\?\UNC\server\share\a.ts"), r"\\server\share\a.ts");
        assert_eq!(link("zed", &plain(r"\\?\UNC\server\share\a.ts"), 4).unwrap(), "zed://file//server/share/a.ts:4");
        assert_eq!(plain("/Users/me/a.ts"), "/Users/me/a.ts");
    }

    fn exe_at(path: &Path, written: std::time::SystemTime) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(path).unwrap();
        file.set_modified(written).unwrap();
    }

    #[test]
    fn jetbrains_launchers_are_found_where_each_installer_puts_them() {
        let tmp = std::env::temp_dir().join(format!("flowmap-ide-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&tmp));
        let (program_files, local) = (tmp.join("Program Files"), tmp.join("Local"));
        let roots = [program_files.clone(), local.clone()];
        let day = std::time::Duration::from_hours(24);
        let old = std::time::SystemTime::UNIX_EPOCH + 1000 * day;
        assert_eq!(find_ide(&roots, &IDEA), None);

        // The standalone installer.
        let standalone = program_files.join("JetBrains/IntelliJ IDEA 2025.3/bin/idea64.exe");
        exe_at(&standalone, old);
        assert_eq!(find_ide(&roots, &IDEA).as_deref(), Some(standalone.as_path()));
        assert_eq!(find_ide(&roots, &WEBSTORM), None);

        // Old Toolbox, updated later: the newest launcher wins.
        let toolbox = local.join("JetBrains/Toolbox/apps/IDEA-U/ch-0/261.123.4/bin/idea64.exe");
        exe_at(&toolbox, old + day);
        assert_eq!(find_ide(&roots, &IDEA).as_deref(), Some(toolbox.as_path()));

        // Toolbox 2, newer still; its script is never what runs.
        let programs = local.join("Programs/IntelliJ IDEA Ultimate/bin/idea64.exe");
        exe_at(&programs, old + 2 * day);
        exe_at(&local.join("JetBrains/Toolbox/scripts/idea.cmd"), old + 3 * day);
        assert_eq!(find_ide(&roots, &IDEA).as_deref(), Some(programs.as_path()));

        // A launcher reached through a link is not run.
        #[cfg(unix)]
        {
            let linked = local.join("Programs/IntelliJ IDEA Community/bin");
            std::fs::create_dir_all(&linked).unwrap();
            std::os::unix::fs::symlink(&standalone, linked.join("idea64.exe")).unwrap();
            let other = tmp.join("elsewhere/bin");
            exe_at(&other.join("idea64.exe"), old + 4 * day);
            std::os::unix::fs::symlink(&other, program_files.join("JetBrains/IntelliJ IDEA 2026.1")).unwrap();
            assert_eq!(find_ide(&roots, &IDEA).as_deref(), Some(programs.as_path()));

            // A link above the install, below the root: a linked `Programs`.
            let moved = tmp.join("Moved");
            exe_at(&moved.join("Programs/IntelliJ IDEA Ultimate/bin/idea64.exe"), old + 5 * day);
            let linked_root = tmp.join("Linked");
            std::fs::create_dir_all(&linked_root).unwrap();
            std::os::unix::fs::symlink(moved.join("Programs"), linked_root.join("Programs")).unwrap();
            assert_eq!(find_ide(std::slice::from_ref(&linked_root), &IDEA), None);

            // The root itself may be a link: some machines move Program Files or AppData.
            let root_link = tmp.join("RootLink");
            std::os::unix::fs::symlink(&moved, &root_link).unwrap();
            let found = root_link.join("Programs/IntelliJ IDEA Ultimate/bin/idea64.exe");
            assert_eq!(find_ide(std::slice::from_ref(&root_link), &IDEA).as_deref(), Some(found.as_path()));
        }
        drop(std::fs::remove_dir_all(&tmp));
    }

    #[test]
    fn only_files_inside_and_never_through_a_link() {
        let tmp = std::env::temp_dir().join(format!("flowmap-editor-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&tmp));
        std::fs::create_dir_all(tmp.join("src/a")).unwrap();
        std::fs::write(tmp.join("src/a/x.ts"), "x").unwrap();
        std::fs::write(tmp.join("secret.ts"), "s").unwrap();
        let src = tmp.join("src");
        inside(&src, "a/x.ts").unwrap();
        inside(&src, "../secret.ts").unwrap_err();
        inside(&src, "/etc/passwd").unwrap_err();
        inside(&src, "a").unwrap_err();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.join("secret.ts"), src.join("link.ts")).unwrap();
            inside(&src, "link.ts").unwrap_err();
        }
        drop(std::fs::remove_dir_all(&tmp));
    }
}
