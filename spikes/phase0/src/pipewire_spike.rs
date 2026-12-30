//! Phase 0 Spike: PipeWire stream via `cpal 0.18.2` (`pipewire`, `realtime-dbus`).
//! Logs backend name, device info, negotiated sample rate / channels, callback buffer sizes,
//! actual OS scheduling policy & RT priority inside the audio callback, and callback jitter.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, StreamConfig};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

fn policy_name(policy: i32) -> &'static str {
    match policy {
        libc::SCHED_OTHER => "SCHED_OTHER",
        libc::SCHED_FIFO => "SCHED_FIFO",
        libc::SCHED_RR => "SCHED_RR",
        libc::SCHED_BATCH => "SCHED_BATCH",
        libc::SCHED_IDLE => "SCHED_IDLE",
        _ => "UNKNOWN",
    }
}

fn query_thread_sched_unused() {}

fn run_stream_probe(label: &str, requested_buffer: BufferSize, duration_secs: u64) {
    println!("\n--- Probe: {label} (requested buffer: {requested_buffer:?}) ---");
    let available = cpal::available_hosts();
    println!("Available cpal hosts: {available:?}");

    let host = cpal::host_from_id(cpal::HostId::PipeWire).unwrap_or_else(|e| {
        eprintln!("PipeWire host unavailable ({e}), falling back to default_host");
        cpal::default_host()
    });
    println!("Selected host: {:?}", host.id());

    let device = host.default_output_device().expect("no default output device");
    println!("Output device: {}", device.description().map(|d| d.to_string()).unwrap_or_else(|_| "<unknown>".into()));
    let default_cfg = device.default_output_config().expect("no default output config");
    println!("Default output config: {default_cfg:?}");

    let channels = default_cfg.channels().min(2);
    let sample_rate = 48_000u32;
    let config = StreamConfig {
        channels,
        sample_rate,
        buffer_size: requested_buffer,
    };

    let callbacks = Arc::new(AtomicU64::new(0));
    let min_frames = Arc::new(AtomicU64::new(u64::MAX));
    let max_frames = Arc::new(AtomicU64::new(0));
    let last_cb_frames = Arc::new(AtomicU64::new(0));
    let sched_captured = Arc::new(AtomicBool::new(false));
    let sched_policy = Arc::new(AtomicI32::new(-1));
    let sched_prio = Arc::new(AtomicI32::new(0));
    let sched_nice = Arc::new(AtomicI32::new(0));
    let max_gap_us = Arc::new(AtomicU64::new(0));
    let xrun_est = Arc::new(AtomicU64::new(0));
    let error_count = Arc::new(AtomicU64::new(0));

    let start = Instant::now();
    let prev_ns = Arc::new(AtomicU64::new(0));

    let cb_count = callbacks.clone();
    let min_f = min_frames.clone();
    let max_f = max_frames.clone();
    let last_f = last_cb_frames.clone();
    let cap = sched_captured.clone();
    let sp = sched_policy.clone();
    let spr = sched_prio.clone();
    let sn = sched_nice.clone();
    let mg = max_gap_us.clone();
    let xe = xrun_est.clone();
    let pn = prev_ns.clone();
    let err_c = error_count.clone();

    let mut phase = 0.0f32;
    let phase_inc = 220.0 / sample_rate as f32;

    let stream = match default_cfg.sample_format() {
        SampleFormat::F32 => device.build_output_stream(
            config,
            move |data: &mut [f32], _| {
                if !cap.swap(true, Ordering::Relaxed) {
                    unsafe {
                        let policy = libc::sched_getscheduler(0);
                        let mut param = std::mem::zeroed::<libc::sched_param>();
                        let _ = libc::sched_getparam(0, &mut param);
                        let nice = libc::getpriority(libc::PRIO_PROCESS, 0);
                        sp.store(policy, Ordering::Relaxed);
                        spr.store(param.sched_priority, Ordering::Relaxed);
                        sn.store(nice, Ordering::Relaxed);
                    }
                }
                let frames = (data.len() / channels as usize) as u64;
                cb_count.fetch_add(1, Ordering::Relaxed);
                last_f.store(frames, Ordering::Relaxed);
                min_f.fetch_min(frames, Ordering::Relaxed);
                max_f.fetch_max(frames, Ordering::Relaxed);

                let now_ns = start.elapsed().as_nanos() as u64;
                let prev = pn.swap(now_ns, Ordering::Relaxed);
                if prev > 0 {
                    let gap_us = (now_ns.saturating_sub(prev)) / 1000;
                    mg.fetch_max(gap_us, Ordering::Relaxed);
                    let expected_us = frames * 1_000_000 / sample_rate as u64;
                    if expected_us > 0 && gap_us > expected_us.saturating_mul(2) + 2000 {
                        xe.fetch_add(1, Ordering::Relaxed);
                    }
                }

                // Very quiet -48 dBFS sine so the speaker test isn't jarring.
                for frame in data.chunks_mut(channels as usize) {
                    let s = (phase * std::f32::consts::TAU).sin() * 0.004;
                    phase = (phase + phase_inc).fract();
                    for ch in frame.iter_mut() {
                        *ch = s;
                    }
                }
            },
            move |err| {
                err_c.fetch_add(1, Ordering::Relaxed);
                eprintln!("stream error: {err}");
            },
            None,
        ),
        other => panic!("unexpected sample format: {other:?}"),
    }
    .expect("build_output_stream failed");

    stream.play().expect("stream.play failed");
    std::thread::sleep(Duration::from_secs(duration_secs));
    drop(stream);

    let total_cb = callbacks.load(Ordering::Relaxed);
    let min_v = min_frames.load(Ordering::Relaxed);
    let max_v = max_frames.load(Ordering::Relaxed);
    let last_v = last_cb_frames.load(Ordering::Relaxed);
    let pol = sched_policy.load(Ordering::Relaxed);
    let prio = sched_prio.load(Ordering::Relaxed);
    let nice = sched_nice.load(Ordering::Relaxed);
    let max_gap = max_gap_us.load(Ordering::Relaxed);
    let xruns = xrun_est.load(Ordering::Relaxed);
    let errs = error_count.load(Ordering::Relaxed);

    println!("Callbacks: {total_cb} in {duration_secs}s");
    println!("Buffer frames: min={min_v}, max={max_v}, last={last_v}");
    println!(
        "Audio thread scheduling: policy={} ({pol}), rt_priority={prio}, nice={nice}",
        policy_name(pol)
    );
    println!("Max inter-callback gap: {:.2} ms", max_gap as f64 / 1000.0);
    println!("Estimated late callbacks (possible xruns): {xruns}, stream errors: {errs}");
}

fn main() {
    let duration_secs: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    let _ = query_thread_sched_unused;
    run_stream_probe("default", BufferSize::Default, duration_secs);
    run_stream_probe("fixed-128", BufferSize::Fixed(128), duration_secs);
    run_stream_probe("fixed-256", BufferSize::Fixed(256), duration_secs);
}
