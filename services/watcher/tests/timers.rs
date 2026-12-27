//! The kernel's timers on processor time. A program of its own, because the signal of a timer would end a test that has threads
//! which don't hold it back.

use std::time::Duration;

use doma_watcher::timers::{Alarms, Timer, hold_signal};

/// Uses a twentieth of a second of one processor.
fn main() {
    hold_signal().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut alarms = Alarms::new().unwrap();
        let pid = std::process::id() as i32;
        let timer = Timer::new(pid, Duration::from_millis(50)).unwrap();
        let quiet = tokio::time::timeout(Duration::from_millis(100), alarms.next()).await;
        assert!(quiet.is_err(), "nobody has used a processor");
        // Time on a processor. On a computer that has much to do, that is less than what a clock says.
        let used = || rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
        let nanos = |time: rustix::time::Timespec| time.tv_sec * 1_000_000_000 + time.tv_nsec;
        let start = nanos(used());
        while nanos(used()) - start < 60_000_000 {
            std::hint::spin_loop();
        }
        let told = tokio::time::timeout(Duration::from_secs(10), alarms.next()).await;
        assert_eq!(told.expect("the timer goes off").unwrap(), pid);
        timer.set(Duration::from_secs(3600)).unwrap();
        // No process has such a number.
        assert!(Timer::new(1 << 24, Duration::from_secs(1)).is_err());
    });
    println!("test a_timer_goes_off_once_a_process_has_had_its_time ... ok");
}
