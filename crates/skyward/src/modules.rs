//! Writing the modules the data partition holds: turning one off or on,
//! removing one, and installing one from a zip in internal storage. The page
//! reads them for itself, and names the one it works on by its place in that
//! list; the list is read again here, the same way, to find the folder again.

use anyhow::{bail, Context, Result};
use skyward_ui::modules::{self as held, Module};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The module the page named: its place in the list the page showed.
fn named(index: usize) -> Result<Module> {
    let list = held::scan().map_err(|why| anyhow::anyhow!("the data partition is not open: {why}"))?;
    match list.get(index) {
        Some(module) => Ok(module.clone()),
        None => bail!("the {index}th module is not there any more"),
    }
}

/// Turn `index` off, by putting a `disable` file in its folder for the
/// system to find when it starts, or on, by taking it away.
pub fn toggle(index: usize) -> Result<String> {
    let module = named(index)?;
    let disable = module.dir.join("disable");
    match disable.exists() {
        true => {
            fs::remove_file(&disable).with_context(|| format!("take {} away", disable.display()))?;
            Ok(format!("{} is turned on: the system loads it when it next starts", module.name))
        }
        false => {
            fs::write(&disable, "disabled by Skyward\n").with_context(|| format!("write {}", disable.display()))?;
            Ok(format!("{} is turned off: the system leaves it out when it next starts", module.name))
        }
    }
}

/// Remove the module the page asked about, and what it left in its folder.
pub fn remove(index: usize) -> Result<String> {
    let module = named(index)?;
    fs::remove_dir_all(&module.dir).with_context(|| format!("remove {}", module.dir.display()))?;
    Ok(format!("{} is removed", module.name))
}

/// Install the zip the page named as a module: its files go into the folder
/// the system takes modules in when it next starts, and the system finds
/// them there by itself.
pub fn install(index: usize) -> Result<String> {
    let zips = held::zips();
    let zip = zips.get(index).ok_or_else(|| anyhow::anyhow!("the {index}th zip is not there any more"))?;
    let file = fs::File::open(zip).with_context(|| format!("read {}", zip.display()))?;
    let mut archive = zip::ZipArchive::new(file).with_context(|| format!("read {} as a zip", zip.display()))?;
    let root = PathBuf::from(held::PENDING);
    fs::create_dir_all(&root).with_context(|| format!("make {}", root.display()))?;
    // The module's own name is in the `module.prop` at the zip's root, which
    // has to be read before its files can be put anywhere.
    let mut id = String::new();
    let mut prop = String::new();
    for at in 0..archive.len() {
        let mut entry = archive.by_index(at)?;
        let name = entry.name().to_string();
        if name.trim_start_matches("./") != "module.prop" {
            continue;
        }
        let mut text = String::new();
        entry.read_to_string(&mut text)?;
        prop = text;
        break;
    }
    for line in prop.lines() {
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "id"
        {
            id = value.trim().to_string();
        }
    }
    if id.is_empty() {
        bail!("{} holds no module.prop with an id, so it is no module", zip.display());
    }
    let id = id.replace(['/', '\\', '.'], "_");
    let folder = root.join(&id);
    fs::create_dir_all(&folder).with_context(|| format!("make {}", folder.display()))?;
    for at in 0..archive.len() {
        let mut entry = archive.by_index(at)?;
        let name = entry.name().to_string();
        let name = name.trim_start_matches("./");
        if name.is_empty() || name.starts_with("META-INF/") || name.ends_with('/') {
            continue;
        }
        let target = folder.join(name);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = fs::File::create(&target).with_context(|| format!("write {}", target.display()))?;
        std::io::copy(&mut entry, &mut out)?;
        // A shell script the system runs has to be one it can run.
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&target, fs::Permissions::from_mode(mode));
        }
        out.flush()?;
    }
    // The folder the system takes modules in when it starts holds this one
    // from now on, and the system's own manager reads it then.
    fs::write(folder.join("update"), "installed by Skyward\n")?;
    Ok(format!("{} is installed: the system takes it in when it next starts", id))
}

/// What a folder holds, for the note a page says beside it.
#[allow(dead_code)]
pub fn say(path: &Path) -> String {
    path.display().to_string()
}
