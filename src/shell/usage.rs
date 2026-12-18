//! How much the app itself uses, for the menu: processor time as Activity Monitor counts it (100 %
//! is one core), averaged since launch so one look costs nothing in between, and memory as Activity
//! Monitor's Memory column (the physical footprint).

use std::time::{Duration, Instant};

pub struct Usage {
    pub cpu_percent: f64,
    pub memory: u64,
}

/// Measures the process now; `started` is when it launched.
pub fn measure(started: Instant) -> Option<Usage> {
    Some(Usage { cpu_percent: percent(cpu_time()?, started.elapsed()), memory: footprint()? })
}

/// The two menu lines: processor, then memory.
pub fn describe(usage: &Usage) -> (String, String) {
    let cpu = format!("{:.1}", usage.cpu_percent);
    // A decimal comma in Ukrainian.
    let cpu = if crate::i18n::ukrainian() { cpu.replace('.', ",") } else { cpu };
    let memory = format!("{:.0}", usage.memory as f64 / (1024.0 * 1024.0));
    (
        crate::i18n::trf!("Процесор: {cpu} % (у середньому від запуску)", "CPU: {cpu}% (average since launch)"),
        crate::i18n::trf!("Пам'ять: {memory} МБ", "Memory: {memory} MB"),
    )
}

fn percent(cpu: Duration, wall: Duration) -> f64 {
    if wall.is_zero() { 0.0 } else { cpu.as_secs_f64() / wall.as_secs_f64() * 100.0 }
}

fn cpu_time() -> Option<Duration> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage fills the struct it is given and returns 0 when it did.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: filled above.
    let usage = unsafe { usage.assume_init() };
    let time = |t: libc::timeval| Duration::new(t.tv_sec as u64, t.tv_usec as u32 * 1000);
    Some(time(usage.ru_utime) + time(usage.ru_stime))
}

fn footprint() -> Option<u64> {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: the buffer is a rusage_info_v2, the struct the RUSAGE_INFO_V2 flavor fills.
    let filled = unsafe {
        libc::proc_pid_rusage(std::process::id() as i32, libc::RUSAGE_INFO_V2, info.as_mut_ptr().cast::<libc::rusage_info_t>())
    };
    // SAFETY: filled when the call returned 0.
    (filled == 0).then(|| unsafe { info.assume_init() }.ri_phys_footprint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor_time_is_a_share_of_one_core() {
        assert_eq!(percent(Duration::from_secs(1), Duration::from_secs(100)), 1.0);
        assert_eq!(percent(Duration::from_secs(3), Duration::from_secs(1)), 300.0);
        assert_eq!(percent(Duration::from_secs(1), Duration::ZERO), 0.0);
    }

    #[test]
    fn the_menu_lines_read_like_activity_monitor() {
        let (cpu, memory) = describe(&Usage { cpu_percent: 0.43, memory: 86 * 1024 * 1024 + 300_000 });
        assert_eq!(cpu, "Процесор: 0,4 % (у середньому від запуску)");
        assert_eq!(memory, "Пам'ять: 86 МБ");
    }

    #[test]
    fn this_process_can_be_measured() {
        let usage = measure(Instant::now() - Duration::from_secs(1)).unwrap();
        assert!(usage.memory > 1024 * 1024);
        assert!(usage.cpu_percent >= 0.0);
    }
}
