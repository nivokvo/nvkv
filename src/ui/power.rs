//! Питание и видимость окна → как часто опрашивать и можно ли анимировать.
//! Вывод терминала и отклик на клавиши здесь не участвуют: экономим только то,
//! чего не видно (окно скрыто) или почти не заметно (покадровые анимации на батарее).

use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Ac,
    Battery,
    /// Режим энергосбережения macOS (в том числе от сети: так ставит nvkv-awake при закрытой
    /// крышке) или заряд на батарее меньше LOW_BATTERY_PCT: тут анимации гасим.
    Low,
}

/// Ниже этого заряда на батарее движение выключается (правило Глеба, 05.12).
pub const LOW_BATTERY_PCT: f64 = 20.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    /// Опрос ~/.claude/sessions и подчатов.
    pub chats_poll: Duration,
    /// Покадровые анимации: кольцо, «дыхание».
    pub animate: bool,
    /// Пульс «работает» раз в секунду.
    pub blink: bool,
}

pub fn policy(power: Power, visible: bool) -> Policy {
    match (visible, power) {
        // Скрытое окно не рисуем зря, но статусы и уведомления идут, просто реже.
        (false, _) => Policy {
            chats_poll: Duration::from_secs(5),
            animate: false,
            blink: false,
        },
        (true, Power::Low) => Policy {
            chats_poll: Duration::from_secs(1),
            animate: false,
            blink: true,
        },
        (true, Power::Ac | Power::Battery) => Policy {
            chats_poll: Duration::from_secs(1),
            animate: true,
            blink: true,
        },
    }
}

/// Политика на сейчас. Звать с главного потока: видимость читается у NSApp.
pub fn now() -> Policy {
    policy(power(), visible())
}

/// Питание кэшируется на 30 с: оно меняется редко, а спрашивают каждую секунду.
/// Режим энергосбережения кэшируется на 2 с отдельно: его включают и без смены питания.
pub fn power() -> Power {
    static CACHE: Mutex<Option<(Instant, Power)>> = Mutex::new(None);
    static LOW_MODE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let low_mode = {
        let mut cache = LOW_MODE.lock().unwrap_or_else(|e| e.into_inner());
        match *cache {
            Some((at, on)) if at.elapsed() < Duration::from_secs(2) => on,
            _ => {
                let on = low_power_mode();
                *cache = Some((Instant::now(), on));
                on
            }
        }
    };
    if low_mode {
        return Power::Low;
    }
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    match *cache {
        Some((at, p)) if at.elapsed() < Duration::from_secs(30) => p,
        _ => {
            let p = read_power();
            *cache = Some((Instant::now(), p));
            p
        }
    }
}

/// Системный «Режим энергосбережения» (NSProcessInfo.isLowPowerModeEnabled).
#[cfg(target_os = "macos")]
fn low_power_mode() -> bool {
    objc2_foundation::NSProcessInfo::processInfo().isLowPowerModeEnabled()
}

#[cfg(not(target_os = "macos"))]
fn low_power_mode() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn read_power() -> Power {
    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPSGetTimeRemainingEstimate() -> f64;
    }
    // kIOPSTimeRemainingUnlimited (-2) значит «от сети»; -1 и секунды значат батарею.
    match from_estimate(unsafe { IOPSGetTimeRemainingEstimate() }) {
        Power::Ac => Power::Ac,
        _ => on_battery(battery_pct()),
    }
}

/// Заряд в процентах по первому источнику с ёмкостью; нет данных: None.
#[cfg(target_os = "macos")]
fn battery_pct() -> Option<f64> {
    use core_foundation::array::{CFArray, CFArrayRef};
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
        fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFArrayRef;
        fn IOPSGetPowerSourceDescription(blob: CFTypeRef, ps: CFTypeRef) -> CFDictionaryRef;
    }
    unsafe {
        let blob = IOPSCopyPowerSourcesInfo();
        if blob.is_null() {
            return None;
        }
        let blob = CFType::wrap_under_create_rule(blob);
        let list = IOPSCopyPowerSourcesList(blob.as_CFTypeRef());
        if list.is_null() {
            return None;
        }
        let list: CFArray<CFType> = CFArray::wrap_under_create_rule(list);
        list.iter().find_map(|ps| {
            let d = IOPSGetPowerSourceDescription(blob.as_CFTypeRef(), ps.as_CFTypeRef());
            if d.is_null() {
                return None;
            }
            let d: CFDictionary<CFString, CFType> = CFDictionary::wrap_under_get_rule(d);
            let num = |k: &'static str| {
                d.find(CFString::from_static_string(k))
                    .and_then(|v| v.downcast::<CFNumber>())
                    .and_then(|n| n.to_f64())
            };
            match (num("Current Capacity"), num("Max Capacity")) {
                (Some(cur), Some(max)) if max > 0. => Some(cur * 100. / max),
                _ => None,
            }
        })
    }
}

/// Не знаем заряд: считаем, что его хватает, и не гасим.
fn on_battery(pct: Option<f64>) -> Power {
    match pct {
        Some(p) if p < LOW_BATTERY_PCT => Power::Low,
        _ => Power::Battery,
    }
}

#[cfg(not(target_os = "macos"))]
fn read_power() -> Power {
    Power::Ac
}

fn from_estimate(secs: f64) -> Power {
    if secs == -2.0 { Power::Ac } else { Power::Battery }
}

/// Когда последний раз строился элемент, которому нужны кадры «для красоты» (дыхание метки,
/// крутилка). Часы кадров тикают, только пока такой элемент был на прошлых кадрах: нет на экране
/// (сайдбар закрыт, чат уехал за край списка, другой экран): нет и кадров.
pub struct Seen(std::sync::atomic::AtomicU64);

impl Seen {
    pub const fn new() -> Self {
        Self(std::sync::atomic::AtomicU64::new(0))
    }

    pub fn touch(&self) {
        self.0.store(clock_ms(), std::sync::atomic::Ordering::Relaxed);
    }

    pub fn within(&self, span: Duration) -> bool {
        let at = self.0.load(std::sync::atomic::Ordering::Relaxed);
        at != 0 && clock_ms().saturating_sub(at) <= span.as_millis() as u64
    }
}

/// Миллисекунды с первого вопроса, плюс 1: ноль значит «ни разу».
fn clock_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// Доля оборота крутилки в этот миг: 0 до 1. Одни часы на все крутилки.
pub fn spin_turn(period: Duration) -> f32 {
    (clock_ms() % period.as_millis().max(1) as u64) as f32 / period.as_millis().max(1) as f32
}

/// Свёрнуто, перекрыто целиком, другой Space, экран погас: macOS снимает Visible.
/// Не главный поток или ошибка: считаем видимым, то есть ничего не экономим.
#[cfg(target_os = "macos")]
fn visible() -> bool {
    use objc2_app_kit::{NSApplication, NSApplicationOcclusionState};
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        return true;
    };
    #[allow(unused_unsafe)]
    let state = unsafe { NSApplication::sharedApplication(mtm).occlusionState() };
    state.contains(NSApplicationOcclusionState::Visible)
}

#[cfg(not(target_os = "macos"))]
fn visible() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table() {
        let s = Duration::from_secs;
        let ac = policy(Power::Ac, true);
        assert_eq!(ac, Policy { chats_poll: s(1), animate: true, blink: true });
        let bat = policy(Power::Battery, true);
        assert_eq!(bat, Policy { chats_poll: s(1), animate: true, blink: true });
        let low = policy(Power::Low, true);
        assert_eq!(low, Policy { chats_poll: s(1), animate: false, blink: true });
        for p in [Power::Ac, Power::Battery, Power::Low] {
            let hid = policy(p, false);
            assert!(!hid.animate && !hid.blink);
            assert!(hid.chats_poll >= s(5) && hid.chats_poll <= s(10));
        }
    }

    #[test]
    fn low_power_mode_beats_the_power_source() {
        // Режим энергосбережения macOS читается без паники, а когда он включён (в том числе от
        // сети), питание Low и анимации стоят.
        if low_power_mode() {
            assert_eq!(power(), Power::Low);
        }
        assert!(!policy(Power::Low, true).animate);
    }

    #[test]
    fn seen_expires() {
        let s = Seen::new();
        assert!(!s.within(Duration::from_secs(60)));
        s.touch();
        assert!(s.within(Duration::from_secs(60)));
        std::thread::sleep(Duration::from_millis(30));
        assert!(!s.within(Duration::from_millis(5)));
    }

    #[test]
    fn spin_stays_inside_one_turn() {
        let t = spin_turn(Duration::from_millis(900));
        assert!((0.0..1.0).contains(&t));
    }

    #[test]
    fn estimate() {
        assert_eq!(from_estimate(-2.0), Power::Ac);
        assert_eq!(from_estimate(-1.0), Power::Battery);
        assert_eq!(from_estimate(5400.0), Power::Battery);
    }

    #[test]
    fn only_a_low_battery_stills_the_motion() {
        assert_eq!(on_battery(Some(78.)), Power::Battery);
        assert_eq!(on_battery(Some(20.)), Power::Battery);
        assert_eq!(on_battery(Some(19.9)), Power::Low);
        assert_eq!(on_battery(None), Power::Battery);
    }
}
