//! Helper threads for heavy songs. The audio thread hands out the tracks of one chunk, takes part
//! itself, and only waits for tracks that a helper has really begun. Helpers that wake up late are
//! simply not used. Nothing here allocates or locks after `new`.

use std::cell::UnsafeCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::thread::{JoinHandle, Thread};

type Job<'a> = dyn Fn(usize) + Sync + 'a;

struct Shared {
    /// Round (32 bits), number of jobs (16) and the next job (16). Taking a job by changing this
    /// number proves that the round is still running.
    ticket: AtomicU64,
    done: AtomicU32,
    /// The job of this round: a thin pointer to the fat one on the audio thread's stack.
    job: AtomicPtr<()>,
    awake: AtomicBool,
    quit: AtomicBool,
    ready: AtomicU32,
}

impl Shared {
    fn work(&self) -> bool {
        let mut ticket = self.ticket.load(Ordering::Acquire);
        loop {
            let (count, next) = ((ticket >> 16) as u16, ticket as u16);
            if next >= count {
                return false;
            }
            match self.ticket.compare_exchange_weak(ticket, ticket + 1, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => {
                    // SAFETY: this round cannot end before `done` counts the job just taken, and
                    // the pointer stays valid until the round ends.
                    let job = unsafe { *self.job.load(Ordering::Acquire).cast::<&Job<'_>>() };
                    // Counted even if the job panics, so that nobody waits for it forever.
                    struct Done<'a>(&'a AtomicU32);
                    impl Drop for Done<'_> {
                        fn drop(&mut self) {
                            self.0.fetch_add(1, Ordering::Release);
                        }
                    }
                    let _done = Done(&self.done);
                    job(usize::from(next));
                    return true;
                }
                Err(now) => ticket = now,
            }
        }
    }
}

pub struct Team {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
    handles: Vec<Thread>,
    /// Exports always want help; live playback only when the song is heavy.
    always: bool,
    helping: bool,
    round: u32,
}

impl Team {
    /// Start helpers. Each calls `prepare` first, and goes home if that returns false.
    pub fn new(helpers: usize, always: bool, prepare: fn() -> bool) -> Self {
        let shared = Arc::new(Shared {
            ticket: AtomicU64::new(0),
            done: AtomicU32::new(0),
            job: AtomicPtr::new(std::ptr::null_mut()),
            awake: AtomicBool::new(false),
            quit: AtomicBool::new(false),
            ready: AtomicU32::new(0),
        });
        let threads: Vec<_> = (0..helpers)
            .filter_map(|_| {
                let s = shared.clone();
                std::thread::Builder::new()
                    .name("anti-logic-dsp".into())
                    .spawn(move || {
                        if !prepare() {
                            return;
                        }
                        let _fast = crate::smoothing::NoDenormals::new();
                        s.ready.fetch_add(1, Ordering::Relaxed);
                        while !s.quit.load(Ordering::Relaxed) {
                            if s.work() {
                            } else if s.awake.load(Ordering::Acquire) {
                                std::hint::spin_loop();
                            } else {
                                std::thread::park();
                            }
                        }
                    })
                    .ok()
            })
            .collect();
        let handles = threads.iter().map(|t| t.thread().clone()).collect();
        Self { shared, threads, handles, always, helping: false, round: 0 }
    }

    /// Call at the start of every audio block. `load` is how much of its time the last one needed.
    pub fn begin(&mut self, load: f32) {
        self.helping = self.always || load > if self.helping { 0.06 } else { 0.25 };
        if self.helping && !self.shared.awake.swap(true, Ordering::AcqRel) {
            self.handles.iter().for_each(Thread::unpark);
        }
    }

    /// Call at the end of every audio block: lets the helpers sleep until the next one.
    pub fn end(&mut self) {
        if !self.always {
            self.shared.awake.store(false, Ordering::Release);
        }
    }

    /// Helpers in use right now.
    pub fn helping(&self) -> u32 {
        if self.helping { self.shared.ready.load(Ordering::Relaxed) } else { 0 }
    }

    /// Run `job(0)..job(count - 1)`, several at the same time, and return when all are done.
    pub fn run(&mut self, count: usize, job: &Job<'_>) {
        if count < 2 || self.helping() == 0 {
            (0..count).for_each(job);
            return;
        }
        let count = count.min(usize::from(u16::MAX)) as u16;
        let s = &self.shared;
        let fat = UnsafeCell::new(job);
        s.done.store(0, Ordering::Relaxed);
        s.job.store(fat.get().cast(), Ordering::Release);
        self.round = self.round.wrapping_add(1);
        s.ticket.store(u64::from(self.round) << 32 | u64::from(count) << 16, Ordering::Release);
        // Also waits if a job panics here: helpers may still be using the job.
        struct Wait<'a>(&'a Shared, u32);
        impl Drop for Wait<'_> {
            fn drop(&mut self) {
                while self.0.done.load(Ordering::Acquire) < self.1 {
                    std::hint::spin_loop();
                }
            }
        }
        let _wait = Wait(s, u32::from(count));
        while s.work() {}
    }
}

impl Drop for Team {
    fn drop(&mut self) {
        self.shared.quit.store(true, Ordering::Release);
        self.handles.iter().for_each(Thread::unpark);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_job_runs_exactly_once() {
        let mut team = Team::new(4, true, || true);
        while team.shared.ready.load(Ordering::Relaxed) < 4 {
            std::thread::yield_now();
        }
        let hits: Vec<AtomicU32> = (0..40).map(|_| AtomicU32::new(0)).collect();
        for round in 0..5_000u32 {
            team.begin(0.0);
            let count = 1 + round as usize % hits.len();
            team.run(count, &|i| {
                hits[i].fetch_add(1, Ordering::Relaxed);
            });
            for (i, h) in hits.iter().enumerate() {
                assert_eq!(h.swap(0, Ordering::Relaxed), u32::from(i < count), "round {round}, job {i}");
            }
            team.end();
        }
    }

    #[test]
    fn light_songs_do_not_wake_the_helpers() {
        let mut team = Team::new(1, false, || true);
        for (load, helps) in [(0.1, false), (0.3, true), (0.1, true), (0.05, false), (0.2, false)] {
            team.begin(load);
            assert_eq!(team.helping, helps, "{load}");
            team.end();
        }
    }
}
