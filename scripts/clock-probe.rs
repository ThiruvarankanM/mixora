// Standalone control for the hosted 60 Hz test. No GPU, media or async runtime.
use std::time::{Duration, Instant};

fn sample(method: &str, sleep: impl Fn(Duration)) {
    let start = Instant::now();
    let mut frame = 0_u64;
    let mut offsets = Vec::new();
    let mut missed = 0;
    const TOTAL: u64 = 480;
    while frame < TOTAL {
        let deadline = start + Duration::from_nanos((frame * 1_000_000_000).div_ceil(60));
        let remaining = deadline.saturating_duration_since(Instant::now());
        if let Some(delay) = remaining.checked_sub(Duration::from_millis(1)) {
            sleep(delay);
        }
        while Instant::now() < deadline {
            std::hint::spin_loop();
        }
        let now = Instant::now();
        offsets.push((now - deadline).as_micros());
        let current = ((now - start).as_nanos() * 60 / 1_000_000_000) as u64;
        let next = (frame + 1).max(current).min(TOTAL);
        missed += next - frame - 1;
        frame = next;
    }
    offsets.sort_unstable();
    let n = offsets.len();
    println!(
        "clock={method} slots={TOTAL} missed={missed} median_us={} p95_us={} max_us={}",
        offsets[n / 2],
        offsets[n * 95 / 100],
        offsets[n - 1]
    );
}

fn main() {
    sample("sleep", std::thread::sleep);
    sample("park", std::thread::park_timeout);
    sample("sliced", |delay| {
        let end = Instant::now() + delay;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            std::thread::sleep(left.min(Duration::from_millis(2)));
        }
    });
    sample("yield", |delay| {
        let end = Instant::now() + delay;
        while Instant::now() < end {
            std::thread::yield_now();
        }
    });
    // This intentionally occupies a single hosted core for the control interval.
    sample("spin", |_| {});
    sample("sleep-repeat", std::thread::sleep);
}
