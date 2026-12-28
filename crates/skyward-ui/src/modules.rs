//! The modules the data partition holds, read for the page that shows them:
//! the folders KernelSU and Magisk keep their modules in, and the zips in
//! internal storage that can be installed as one. Reading them is the page's
//! own, at the moment it is drawn, and writing them is the runtime's, which
//! is handed the place in this list the page names.

use std::fs;
use std::path::PathBuf;

/// Where the modules the system loads are, and where one installed while the
/// system runs waits for it to start.
pub const INSTALLED: &str = "/data/adb/modules";
pub const PENDING: &str = "/data/adb/modules_update";

/// One module the data partition holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    /// What the module is called in its folder, and what a switch says it
    /// is: its `id` in `module.prop`, or its folder's name.
    pub id: String,
    /// What the module calls itself, and its version.
    pub name: String,
    pub version: String,
    /// It is one the system takes in when it next starts, not one it has.
    pub update: bool,
    /// Its `disable` file is away, so the system loads it.
    pub enabled: bool,
    /// The folder it is in.
    pub dir: PathBuf,
}

/// The modules the data partition holds: the ones the system has, then the
/// ones it will take in when it next starts, each in the order their names
/// put them.
pub fn scan() -> Result<Vec<Module>, String> {
    let mut found = Vec::new();
    for (dir, update) in [(INSTALLED, false), (PENDING, true)] {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let prop = match fs::read_to_string(path.join("module.prop")) {
                Ok(prop) => prop,
                Err(_) => continue,
            };
            let field = |name: &str| {
                prop.lines()
                    .filter_map(|line| line.split_once('='))
                    .find(|(key, _)| key.trim() == name)
                    .map(|(_, value)| value.trim().to_string())
                    .unwrap_or_default()
            };
            let id = match field("id") {
                id if !id.is_empty() => id,
                _ => entry.file_name().to_string_lossy().into_owned(),
            };
            let name = match field("name") {
                name if !name.is_empty() => name,
                _ => id.clone(),
            };
            found.push(Module {
                id,
                name,
                version: field("version"),
                update,
                enabled: !path.join("disable").exists(),
                dir: path,
            });
        }
    }
    found.sort_by(|a, b| (a.update, &a.name).cmp(&(b.update, &b.name)));
    Ok(found)
}

/// The zips in internal storage that can be installed as a module: the ones
/// in `Download` first, as the phone's own file manager puts what the
/// browser downloads there, then the ones at the root of internal storage.
pub fn zips() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in ["/sdcard/Download", "/sdcard"] {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = path.file_name().map(|name| name.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            if !name.ends_with(".zip") {
                continue;
            }
            // A zip is offered only when it holds a module's own record at
            // its root: anything else in internal storage is not one.
            if dir == "/sdcard/Download" || !name.starts_with("skyward") {
                if holds_module(&path) {
                    found.push(path);
                }
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// Whether the zip holds a `module.prop` at its root, which every module
/// does and nothing else does.
fn holds_module(path: &PathBuf) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let Ok(archive) = zip::ZipArchive::new(file) else {
        return false;
    };
    archive.file_names().any(|name| name.trim_start_matches("./") == "module.prop")
}
