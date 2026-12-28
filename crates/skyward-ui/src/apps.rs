//! The apps the system has installed, read for the page that shows them:
//! the package manager's own record of what is installed, where the system
//! keeps it, the apps turned off, and what the queue the next start runs
//! holds. Reading them is the page's own, at the moment it is drawn, and
//! writing to the queue is the runtime's.

use std::collections::BTreeMap;
use std::fs;

/// The package manager's record of what is installed. Builds past a certain
/// point keep it under a name of their own, and one written while the
/// package manager worked leaves the file it replaces behind, so each is
/// tried in turn.
pub const PACKAGES: [&str; 3] = [
    "/data/system/packages.xml",
    "/data/system/package_manager_settings.xml",
    "/data/system/packages.xml.bak",
];
/// The folders the apps the owner installed sit in, under `/data/app`: the
/// staging folder, then the app's own, which holds its `base.apk`.
pub const DATA_APP: &str = "/data/app";
/// The package manager's own list of what is installed: plain text, one line
/// a package, its name first. It sits beside the record, is written whatever
/// form the record is in, and unlike `/data/user/0` it is not locked while
/// the system is off.
pub const PACKAGES_LIST: &str = "/data/system/packages.list";
/// The apps turned off, kept by the package manager for the owner's user.
pub const RESTRICTIONS: &str = "/data/system/users/0/package-restrictions.xml";
/// The queue the system's own package manager is asked to work through when
/// it next starts, one `disable NAME` or `enable NAME` a line.
pub const QUEUE: &str = "/data/adb/skyward/pm-queue";

/// The folders the apps the system was built with stand in, so a package under
/// one of them is the system's own and is turned off rather than removed.
const SYSTEM_ROOTS: [&str; 6] = ["/system/", "/system_ext/", "/product/", "/vendor/", "/odm/", "/apex/"];

/// One app the system has installed.
#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    /// The package's name, as the system names it.
    pub name: String,
    /// Where its files are: its own folder under `/data/app`, or the
    /// system's image where it is one the system was built with.
    pub path: String,
    /// It came with the system, so the system has it even with its folder
    /// gone, and it is turned off rather than removed.
    pub system: bool,
    /// The system has it turned off.
    pub disabled: bool,
    /// The queue holds a line for it: `true` to turn it off, `false` to turn
    /// it on, once the system has started.
    pub queued: Option<bool>,
}

/// The apps the system has installed, the ones the owner installed first and
/// each in the order their names put them.
pub fn scan() -> Result<(Vec<Installed>, Option<String>), String> {
    let off = disabled();
    let queued = queued();
    let mut found = Vec::new();
    let mut beyond = None;
    match record() {
        Ok(rows) => {
            for (name, path) in rows {
                let system = SYSTEM_ROOTS.iter().any(|root| path.starts_with(root));
                found.push(Installed {
                    disabled: off.iter().any(|one| one == &name),
                    queued: queued.get(&name).copied(),
                    name,
                    path,
                    system,
                });
            }
        }
        // The record is not where the phone keeps it, or not to be read: the
        // folders the owner's apps sit in still say which are there, and
        // their `base.apk` is where each app's package is.
        Err(why) => {
            let known = names();
            for (name, path) in under_data_app(&known) {
                found.push(Installed {
                    disabled: off.iter().any(|one| one == &name),
                    queued: queued.get(&name).copied(),
                    name,
                    path,
                    system: false,
                });
            }
            if found.is_empty() {
                return Err(why);
            }
            // What the record could not be read from is handed back, so the
            // page can say it under the list it stands in for.
            beyond = Some(if known.is_empty() {
                format!("应用记录未能读取（{why}）；列表按 /data/app 目录整理，名称在第一个 - 处切分")
            } else {
                format!("应用记录未能读取（{why}）；列表按 /data/app 目录整理，名称取自 /data/system/packages.list")
            });
        }
    }
    Ok((sorted(found), beyond))
}

/// The apps in the order the page lists them: the owner's, then the
/// system's, each by name.
fn sorted(mut found: Vec<Installed>) -> Vec<Installed> {
    found.sort_by(|a, b| (a.system, a.name.to_lowercase()).cmp(&(b.system, b.name.to_lowercase())));
    found
}

/// The package manager's record, from the first place it is found in: the
/// name each package goes by and the path its files are at. The builds that
/// changed the record write it in the binary form, which carries the same
/// `<package>` elements as tokens rather than as lines of text.
fn record() -> Result<Vec<(String, String)>, String> {
    let mut why = String::new();
    for at in PACKAGES {
        let Ok(raw) = fs::read(at) else {
            why = format!("{at}: 读不到");
            continue;
        };
        if let Some(rows) = abx_packages(&raw) {
            if !rows.is_empty() {
                return Ok(rows);
            }
        }
        if let Ok(text) = std::str::from_utf8(&raw) {
            let rows = text_packages(text);
            if !rows.is_empty() {
                return Ok(rows);
            }
            why = format!("{at}: 里面没有应用记录");
            continue;
        }
        why = format!("{at}: 格式无法识别");
    }
    Err(why)
}

/// The `<package>` lines of a record kept as text.
fn text_packages(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for line in text.lines() {
        let line = line.trim_start();
        if !line.starts_with("<package ") {
            continue;
        }
        if let (Some(name), Some(path)) = (attr(line, "name"), attr(line, "codePath")) {
            found.push((name, path));
        }
    }
    found
}

/// The `<package>` elements of a record kept in the binary form.
fn abx_packages(raw: &[u8]) -> Option<Vec<(String, String)>> {
    let mut reader = abx::Reader::new(raw)?;
    let mut found = Vec::new();
    let mut depth = 0usize;
    let mut open: Option<(usize, String, String)> = None;
    loop {
        match reader.next()? {
            abx::Event::Done => break,
            abx::Event::Start(tag) => {
                depth += 1;
                if open.is_none() && tag == "package" {
                    open = Some((depth, String::new(), String::new()));
                }
            }
            abx::Event::End(_) => {
                if open.as_ref().map(|one| one.0) == Some(depth) {
                    let (_, name, path) = open.take().unwrap_or_default();
                    if !name.is_empty() {
                        found.push((name, path));
                    }
                }
                depth = depth.saturating_sub(1);
            }
            abx::Event::Attr { name, value } => {
                if let Some((at, held, path)) = open.as_mut() {
                    if *at == depth {
                        match name.as_str() {
                            "name" => *held = value,
                            "codePath" => *path = value,
                            _ => {}
                        }
                    }
                }
            }
            abx::Event::Skip => {}
        }
    }
    Some(found)
}

/// The package manager's record, read as far as the names and their folders.
/// It is the binary form under `/data/system` on every build that writes one.
mod abx {
    /// The four bytes a record in the binary form starts with: `ABX` and the
    /// version of the form, which is 0 so far.
    pub const MAGIC: [u8; 4] = [b'A', b'B', b'X', 0];

    /// One thing the record says, in the order it says it.
    pub enum Event {
        /// The start of the document, or text, which is not read here.
        Skip,
        /// An element opens: its name.
        Start(String),
        /// An element closes: its name.
        End(String),
        /// An attribute of the element that is open: its name and its value.
        Attr { name: String, value: String },
        /// The document ends.
        Done,
    }

    /// The record, read one token at a time. Each token starts with a byte
    /// whose lower half is the event and whose upper half is the type of the
    /// value that follows it; names are written once and then by their number.
    pub struct Reader<'a> {
        at: usize,
        raw: &'a [u8],
        names: Vec<String>,
    }

    impl<'a> Reader<'a> {
        pub fn new(raw: &'a [u8]) -> Option<Self> {
            if raw.len() < 4 || raw[..4] != MAGIC {
                return None;
            }
            Some(Self { at: 4, raw, names: Vec::new() })
        }

        fn u16(&mut self) -> Option<u16> {
            if self.at + 2 > self.raw.len() {
                return None;
            }
            let v = u16::from_be_bytes([self.raw[self.at], self.raw[self.at + 1]]);
            self.at += 2;
            Some(v)
        }

        fn take(&mut self, n: usize) -> Option<&'a [u8]> {
            if self.at + n > self.raw.len() {
                return None;
            }
            let one = &self.raw[self.at..self.at + n];
            self.at += n;
            Some(one)
        }

        /// A name, by its number, or written out where it is new.
        fn name(&mut self) -> Option<String> {
            let id = self.u16()?;
            if id != 0xFFFF {
                return self.names.get(id as usize).cloned();
            }
            let n = self.u16()? as usize;
            let one = String::from_utf8_lossy(self.take(n)?).into_owned();
            self.names.push(one.clone());
            Some(one)
        }

        /// The value that follows a token, as the type of it says.
        fn value(&mut self, kind: u8) -> Option<String> {
            match kind {
                1 => Some(String::new()),
                2 => {
                    let n = self.u16()? as usize;
                    Some(String::from_utf8_lossy(self.take(n)?).into_owned())
                }
                3 => self.name(),
                4 | 5 => {
                    let n = self.u16()? as usize;
                    let one = self.take(n)?;
                    Some(one.iter().map(|byte| format!("{byte:02x}")).collect())
                }
                6 => {
                    let one = self.take(4)?;
                    Some(i32::from_be_bytes([one[0], one[1], one[2], one[3]]).to_string())
                }
                7 => {
                    let one = self.take(4)?;
                    Some(u32::from_be_bytes([one[0], one[1], one[2], one[3]]).to_string())
                }
                8 => {
                    let one = self.take(8)?;
                    let mut at = [0u8; 8];
                    at.copy_from_slice(one);
                    Some(i64::from_be_bytes(at).to_string())
                }
                9 => {
                    let one = self.take(8)?;
                    let mut at = [0u8; 8];
                    at.copy_from_slice(one);
                    Some(format!("{:x}", u64::from_be_bytes(at)))
                }
                10 => {
                    let one = self.take(4)?;
                    Some(f32::from_be_bytes([one[0], one[1], one[2], one[3]]).to_string())
                }
                11 => {
                    let one = self.take(8)?;
                    let mut at = [0u8; 8];
                    at.copy_from_slice(one);
                    Some(f64::from_be_bytes(at).to_string())
                }
                12 => Some("true".to_string()),
                13 => Some("false".to_string()),
                _ => None,
            }
        }

        pub fn next(&mut self) -> Option<Event> {
            let token = *self.take(1)?.first()?;
            let (event, kind) = (token & 0xF, token >> 4);
            match event {
                15 => {
                    let name = self.name()?;
                    let value = self.value(kind)?;
                    Some(Event::Attr { name, value })
                }
                2 => Some(Event::Start(self.value(kind)?)),
                3 => Some(Event::End(self.value(kind)?)),
                0 => Some(Event::Skip),
                1 => Some(Event::Done),
                4..=10 => {
                    self.value(kind)?;
                    Some(Event::Skip)
                }
                _ => None,
            }
        }
    }
}

/// The packages the phone keeps a line for, longest first, so one whose name
/// is the start of another's is not taken for it. `/data/user/0` cannot serve
/// this: its content is encrypted until the system has started and the owner
/// has unlocked it, so a recovery finds it empty.
fn names() -> Vec<String> {
    let mut found = Vec::new();
    if let Ok(text) = fs::read_to_string(PACKAGES_LIST) {
        for line in text.lines() {
            if let Some(name) = line.split_whitespace().next() {
                if name.contains('.') && name.chars().all(|one| one.is_ascii_graphic()) {
                    found.push(name.to_string());
                }
            }
        }
    }
    found.sort_by(|a, b| b.len().cmp(&a.len()));
    found
}

/// The apps whose folders are under `/data/app`, by their package's name and
/// the folder holding it.
fn under_data_app(known: &[String]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let Ok(stages) = fs::read_dir(DATA_APP) else {
        return found;
    };
    for stage in stages.flatten() {
        let Ok(apps) = fs::read_dir(stage.path()) else {
            continue;
        };
        for app in apps.flatten() {
            let path = app.path();
            if !path.join("base.apk").exists() {
                continue;
            }
            let folder = app.file_name().to_string_lossy().into_owned();
            // The folder is `<package>-<hash>`, and the hash is base64 that
            // holds dashes and underscores of its own, so where the name ends
            // is not the last dash but the first: a package name has none.
            // The package manager's list says the name outright, and is
            // taken where it names the folder; it is only a check, since the
            // folders in `/data/app` outlive a record that lags behind.
            let name = known
                .iter()
                .find(|name| folder.starts_with(&format!("{name}-")))
                .cloned()
                .unwrap_or_else(|| folder.split_once('-').map_or_else(|| folder.clone(), |(name, _)| name.to_string()));
            found.push((name, path.to_string_lossy().into_owned()));
        }
    }
    // One app, one line: a folder left behind by an older install of the
    // same package would otherwise be listed as an app of its own.
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.dedup_by(|a, b| a.0 == b.0);
    found
}

/// What the queue holds, by package name: `true` to turn the app off, `false`
/// to turn it on.
pub fn queued() -> BTreeMap<String, bool> {
    let mut held = BTreeMap::new();
    let Ok(text) = fs::read_to_string(QUEUE) else {
        return held;
    };
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(op), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        match op {
            "disable" => {
                held.insert(name.to_string(), true);
            }
            "enable" => {
                held.insert(name.to_string(), false);
            }
            _ => continue,
        }
    }
    held
}

/// The apps the package manager keeps turned off for the owner's user: the
/// record says each package's state as a number, where 2 is turned off and 3
/// is turned off for the owner, so anything past 1 is off.
fn disabled() -> Vec<String> {
    let Ok(raw) = fs::read(RESTRICTIONS) else {
        return Vec::new();
    };
    let mut found = abx_disabled(&raw).unwrap_or_default();
    if found.is_empty() {
        if let Ok(text) = std::str::from_utf8(&raw) {
            found = text_disabled(text);
        }
    }
    found
}

/// The turned-off packages named by a record kept as text: the older form,
/// which keeps them under `<disabled-packages>`.
fn text_disabled(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("<disabled-packages>") {
            inside = true;
            continue;
        }
        if line.starts_with("</disabled-packages>") {
            inside = false;
            continue;
        }
        if inside {
            if let Some(name) = line.strip_prefix("<pkg name=\"") {
                if let Some(end) = name.find('"') {
                    found.push(name[..end].to_string());
                }
            }
        }
    }
    found
}

/// The turned-off packages named by a record kept in the binary form: each
/// `<pkg>` element carries the state in its `enabled` attribute.
fn abx_disabled(raw: &[u8]) -> Option<Vec<String>> {
    let mut reader = abx::Reader::new(raw)?;
    let mut found = Vec::new();
    let mut depth = 0usize;
    let mut open: Option<(usize, String, i32)> = None;
    loop {
        match reader.next()? {
            abx::Event::Done => break,
            abx::Event::Start(tag) => {
                depth += 1;
                if open.is_none() && tag == "pkg" {
                    open = Some((depth, String::new(), 0));
                }
            }
            abx::Event::End(_) => {
                if open.as_ref().map(|one| one.0) == Some(depth) {
                    let (_, name, state) = open.take().unwrap_or_default();
                    if (2..=4).contains(&state) && !name.is_empty() {
                        found.push(name);
                    }
                }
                depth = depth.saturating_sub(1);
            }
            abx::Event::Attr { name, value } => {
                if let Some((at, held, state)) = open.as_mut() {
                    if *at == depth {
                        match name.as_str() {
                            "name" => *held = value,
                            "enabled" => *state = value.parse().unwrap_or(0),
                            _ => {}
                        }
                    }
                }
            }
            abx::Event::Skip => {}
        }
    }
    Some(found)
}

/// What a line of the package manager's record says, for one of its names.
fn attr(line: &str, key: &str) -> Option<String> {
    let at = line.find(&format!(" {key}=\""))? + key.len() + 2;
    let rest = &line[at..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}
