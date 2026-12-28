//! The phone's own charging services, which its recovery starts none of:
//! Xiaomi's charging service, which answers the charger with the fast
//! charging protocols it knows, and the program that makes charging the
//! fastest the phone goes. Started and stopped as the settings page's
//! charging section asks, and held to a battery temperature as it is asked
//! for.

use anyhow::Result;
use skyward_ui::app::{Charge, State, CHARGE_TEMPS};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Xiaomi's charging service, a HAL the phone's init starts as the system
/// runs, and its own recovery does not.
const SERVICE: &str = "/vendor/bin/hw/vendor.xiaomi.hardware.micharge-service";
/// The program that makes charging the fastest the phone goes: the system's
/// init starts it once the system has started, or on the charger.
const SUPER_FAST: &str = "/vendor/bin/batterysecret";
/// The battery's temperature, in tenths of a degree Celsius.
const TEMP: &str = "/sys/class/power_supply/battery/temp";
/// How often the battery's temperature is read against the limit.
const EVERY: Duration = Duration::from_secs(5);
/// How far below the limit the battery cools before the fastest charging
/// starts again, so that it does not start and stop around the limit.
const COOL: i32 = 30;

/// The programs this recovery started, and so has to stop.
struct Running {
    service: Option<Child>,
    super_fast: Option<Child>,
}

fn running() -> &'static Mutex<Running> {
    static RUNNING: OnceLock<Mutex<Running>> = OnceLock::new();
    RUNNING.get_or_init(|| Mutex::new(Running { service: None, super_fast: None }))
}

/// The battery temperature the charger is held to, in °C.
static CEILING: AtomicU8 = AtomicU8::new(50);
/// The fastest charging was asked for, so it starts again once the battery
/// has cooled after being held back.
static WANTED: AtomicBool = AtomicBool::new(false);
/// The guard thread runs.
static GUARDED: AtomicBool = AtomicBool::new(false);

/// Start or stop the charging services as `w` asks, and hold the charger to
/// the temperature it asks for.
pub fn apply(w: Charge) -> Result<()> {
    CEILING.store(w.temp, Ordering::Relaxed);
    // The service that makes charging the fastest needs the fast one.
    let fastest = w.fast && w.super_fast;
    WANTED.store(fastest, Ordering::Relaxed);
    let Ok(mut running) = running().lock() else {
        return Ok(());
    };
    if w.fast && running.service.is_none() {
        match Command::new(SERVICE).spawn() {
            Ok(child) => {
                running.service = Some(child);
                skyward_sys::kmsg("the charging service is started")?;
            }
            Err(e) => skyward_sys::kmsg(&format!("the charging service did not start: {e}"))?,
        }
    }
    if !w.fast && let Some(mut child) = running.service.take() {
        let _ = child.kill();
        let _ = child.wait();
        skyward_sys::kmsg("the charging service is stopped")?;
    }
    let now_fast = running.service.is_some();
    if fastest && now_fast && running.super_fast.is_none() {
        match Command::new(SUPER_FAST).spawn() {
            Ok(child) => {
                running.super_fast = Some(child);
                skyward_sys::kmsg("the fastest charging is started")?;
            }
            Err(e) => skyward_sys::kmsg(&format!("the fastest charging did not start: {e}"))?,
        }
    }
    if !fastest && let Some(mut child) = running.super_fast.take() {
        let _ = child.kill();
        let _ = child.wait();
        skyward_sys::kmsg("the fastest charging is stopped")?;
    }
    Ok(())
}

/// What the settings page holds, as the charging services are asked it.
pub fn apply_state(state: &State) -> Result<()> {
    let at = state.charge_temp.min(CHARGE_TEMPS.len() - 1);
    apply(Charge { fast: state.charge_fast, super_fast: state.charge_fast && state.charge_super, temp: CHARGE_TEMPS[at] })
}

/// Read the battery's temperature against the limit every [`EVERY`], and
/// hold the fastest charging back while it is at or over it, starting it
/// again once the battery has cooled.
pub fn guard() -> Result<()> {
    if GUARDED.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    std::thread::spawn(|| loop {
        std::thread::sleep(EVERY);
        let ceiling = CEILING.load(Ordering::Relaxed) as i32;
        let Ok(tenths) = temperature() else {
            continue;
        };
        let Ok(mut running) = running().lock() else {
            continue;
        };
        if running.super_fast.is_some() && tenths >= ceiling * 10 {
            if let Some(mut child) = running.super_fast.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            let _ = skyward_sys::kmsg(&format!(
                "the fastest charging is held back: the battery is {}.{} degrees, and its limit {ceiling}",
                tenths / 10,
                tenths % 10
            ));
        } else if running.super_fast.is_none() && running.service.is_some() && WANTED.load(Ordering::Relaxed) && tenths + COOL <= ceiling * 10 {
            match Command::new(SUPER_FAST).spawn() {
                Ok(child) => {
                    running.super_fast = Some(child);
                    let _ = skyward_sys::kmsg("the fastest charging starts again: the battery has cooled");
                }
                Err(e) => {
                    let _ = skyward_sys::kmsg(&format!("the fastest charging did not start again: {e}"));
                }
            }
        }
    });
    Ok(())
}

/// The battery's temperature, in tenths of a degree Celsius.
fn temperature() -> Result<i32> {
    let text = std::fs::read_to_string(TEMP)?;
    Ok(text.trim().parse()?)
}
