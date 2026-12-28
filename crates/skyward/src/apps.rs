//! Writing what an app is to be: turned off or on, which only the system's
//! own package manager can do and so goes into a queue the next start works
//! through, its package taken out of internal storage, or removed.
//!
//! `pm` is `app_process` under the running system, so a recovery cannot call
//! it: the queue is a file here, and the shell script below reads it once the
//! system has started, from a folder KernelSU or Magisk runs scripts in.

use anyhow::{bail, Context, Result};
use skyward_ui::apps::{self as held, Installed};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The folders a root manager runs the scripts it finds in, at the three
/// points of a start; the script steps aside when it is run more than once.
const DIRS: [&str; 3] = ["/data/adb/service.d", "/data/adb/post-fs-data.d", "/data/adb/boot-completed.d"];

/// Where the queue, what became of it, and what it logged are kept.
const STATE: &str = "/data/adb/skyward";

/// The script the next start runs, as the version that was checked on a
/// phone running the system itself: it waits for the package service to
/// answer, and keeps `pm`'s standard input away from the queue, which broke
/// every line when it did not.
const SCRIPT: &str = r#"#!/system/bin/sh
# Skyward：应用的停用/启用队列。Skyward 在 recovery 里写队列，这里由系统启动
# 后执行 —— 包管理器的状态只有系统自己能改。
Q=/data/adb/skyward/pm-queue
S=/data/adb/skyward/pm-state
L=/data/adb/skyward/pm.log
D=/data/adb/skyward/pm.lock
[ -s "$Q" ] || exit 0
# 三个位置会各跑一次，只让先到的那一个动手。
mkdir "$D" 2>/dev/null || exit 0
(
  export PATH=/system/bin:/system/xbin:/sbin:$PATH
  PM=/system/bin/pm
  [ -x "$PM" ] || PM=pm
  i=0
  while [ "$(getprop sys.boot_completed)" != "1" ]; do
    i=$((i+1))
    if [ $i -gt 600 ]; then
      echo "$(date) gave up waiting for boot completed" >> "$L" 2>/dev/null
      rmdir "$D" 2>/dev/null
      exit 0
    fi
    sleep 1
  done
  # `pm` 会从 stdin 读东西，循环用 `read ... done < "$Q"` 时它继承到的就是队列
  # 文件，于是 binder 事务失败；队列走 fd 3，pm 的 stdin 一律指 /dev/null。
  # 系统把 sys.boot_completed 设得比包服务就绪早，再等到 `pm list packages`
  # 真能应答为止，最多四分钟。
  i=0
  until "$PM" list packages < /dev/null >/dev/null 2>&1; do
    i=$((i+1))
    if [ $i -gt 120 ]; then
      echo "$(date) package service never answered" >> "$L" 2>/dev/null
      rmdir "$D" 2>/dev/null
      exit 0
    fi
    sleep 2
  done
  sleep 3
  T="$S.new"
  if [ -f "$S" ]; then cat "$S" > "$T"; else : > "$T"; fi
  while IFS=' ' read -r op pkg rest <&3; do
    [ -n "$pkg" ] || continue
    grep -v " $pkg\$" "$T" > "$T.1" 2>/dev/null
    [ -f "$T.1" ] && mv "$T.1" "$T"
    n=0
    ok=1
    out=""
    while [ $n -lt 12 ]; do
      if [ "$op" = "disable" ]; then
        out=$("$PM" disable-user --user 0 "$pkg" < /dev/null 2>&1) && { ok=0; break; }
      elif [ "$op" = "enable" ]; then
        out=$("$PM" enable --user 0 "$pkg" < /dev/null 2>&1) && { ok=0; break; }
      else
        out="unknown op $op"
        ok=2
        break
      fi
      n=$((n+1))
      sleep 5
    done
    case "$ok" in
      0) if [ "$op" = "disable" ]; then echo "disabled $pkg" >> "$T"; else echo "enabled $pkg" >> "$T"; fi ;;
      2) ;;
      *) echo "failed $pkg" >> "$T" ;;
    esac
    echo "$(date) $op $pkg -> $ok ${out}" >> "$L" 2>/dev/null
  done 3< "$Q"
  mv "$T" "$S"
  rm -f "$Q"
  rmdir "$D" 2>/dev/null
) &
"#;

/// The app the page named: its place in the list the page showed.
fn named(index: usize) -> Result<Installed> {
    let (list, _) = held::scan().map_err(|why| anyhow::anyhow!("the data partition is not open: {why}"))?;
    match list.get(index) {
        Some(app) => Ok(app.clone()),
        None => bail!("the {index}th app is not there any more"),
    }
}

/// Queue the app to be turned off, or on, when the system next starts, and
/// put the script that does it where a root manager runs it.
pub fn queue(index: usize, off: bool) -> Result<String> {
    let app = named(index)?;
    if !Path::new("/data/adb").is_dir() {
        bail!("there is no KernelSU or Magisk under /data/adb for the queue to be run from");
    }
    let state = Path::new(STATE);
    fs::create_dir_all(state).with_context(|| format!("make {}", state.display()))?;
    let mut line = String::from(if off { "disable " } else { "enable " });
    line.push_str(&app.name);
    line.push('\n');
    let queue = PathBuf::from(held::QUEUE);
    let mut held_now = fs::read_to_string(&queue).unwrap_or_default();
    held_now.push_str(&line);
    fs::write(&queue, held_now).with_context(|| format!("write {}", queue.display()))?;
    let mut placed = 0;
    for dir in DIRS {
        let dir = Path::new(dir);
        if !dir.is_dir() {
            continue;
        }
        let at = dir.join("50-skyward-pm.sh");
        fs::write(&at, SCRIPT).with_context(|| format!("write {}", at.display()))?;
        fs::set_permissions(&at, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("make {} runnable", at.display()))?;
        placed += 1;
    }
    if placed == 0 {
        bail!("there is no startup folder under /data/adb for the queue to be run from");
    }
    Ok(format!(
        "{} is queued: the system turns it {} the next time it starts",
        app.name,
        if off { "off" } else { "on" }
    ))
}

/// Save the app's package to internal storage, keeping its name.
pub fn export(index: usize) -> Result<String> {
    let app = named(index)?;
    let source = Path::new(&app.path).join("base.apk");
    if !source.is_file() {
        bail!("{} holds no base.apk to save", app.path);
    }
    let dir = Path::new("/sdcard/Skyward/apk");
    fs::create_dir_all(dir).with_context(|| format!("make {}", dir.display()))?;
    let at = dir.join(format!("{}.apk", app.name));
    io::copy(&mut fs::File::open(&source)?, &mut fs::File::create(&at)?)
        .with_context(|| format!("copy {} to {}", source.display(), at.display()))?;
    Ok(format!("{} is saved to {}", app.name, at.display()))
}

/// Remove the app's files, and the data it kept: the system drops it from
/// its record as it next starts and finds nothing there.
pub fn remove(index: usize) -> Result<String> {
    let app = named(index)?;
    if app.system {
        bail!("{} came with the system: turn it off rather than remove it", app.name);
    }
    if !app.path.starts_with("/data/app/") {
        bail!("{} is not in /data/app", app.path);
    }
    fs::remove_dir_all(&app.path).with_context(|| format!("remove {}", app.path))?;
    let data = Path::new("/data/data").join(&app.name);
    if data.is_dir() {
        let _ = fs::remove_dir_all(&data);
    }
    Ok(format!("{} is removed", app.name))
}
