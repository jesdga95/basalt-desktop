//! Small spin-then-park thread pool for the matmul tiles. rayon's workers go to sleep during the short
//! single-threaded stretches between matmuls and cost tens of microseconds each to wake, which at decode
//! (about 170 matmuls per token) is a large share of a token. These workers spin for a couple of milliseconds
//! after a job before parking.
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

struct Job {
    next: AtomicUsize,
    done: AtomicUsize,
    total: usize,
    f: usize, // *const (dyn Fn(usize) + Sync), valid until `done == total`
}

struct Shared {
    gen: AtomicU64,
    cur: Mutex<Option<Arc<Job>>>,
    cv: Condvar,
    park: Mutex<()>,
}

pub struct Pool {
    sh: Arc<Shared>,
    workers: usize,
    busy: Mutex<()>,
}

const SPIN: Duration = Duration::from_micros(200);

fn work(job: &Job) {
    loop {
        let i = job.next.fetch_add(1, Ordering::Relaxed);
        if i >= job.total {
            break;
        }
        // SAFETY: only a claimed index (i < total) may touch `f`: `run` does not return before every claimed index has
        // finished, so the pointer is valid here. A worker holding a finished job must never read `f` (the thread that
        // owned it may be gone), which is why this is not hoisted above the claim.
        let f: &(dyn Fn(usize) + Sync) = unsafe { *(job.f as *const &(dyn Fn(usize) + Sync)) };
        f(i);
        job.done.fetch_add(1, Ordering::Release);
    }
}

impl Pool {
    fn new(threads: usize) -> Pool {
        let sh = Arc::new(Shared {
            gen: AtomicU64::new(0),
            cur: Mutex::new(None),
            cv: Condvar::new(),
            park: Mutex::new(()),
        });
        let workers = threads.saturating_sub(1);
        for k in 0..workers {
            let sh = sh.clone();
            std::thread::Builder::new()
                .name(format!("salty-mm-{k}"))
                .spawn(move || {
                    let mut seen = 0;
                    loop {
                        let t0 = Instant::now();
                        let mut spins = 0u32;
                        loop {
                            let g = sh.gen.load(Ordering::Acquire);
                            if g != seen {
                                seen = g;
                                break;
                            }
                            spins += 1;
                            if spins.is_multiple_of(256) && t0.elapsed() > SPIN {
                                let guard = sh.park.lock().unwrap();
                                if sh.gen.load(Ordering::Acquire) == seen {
                                    let _guard = sh.cv.wait(guard).unwrap();
                                }
                                continue;
                            }
                            if spins.is_multiple_of(64) {
                                std::thread::yield_now();
                            }
                            std::hint::spin_loop();
                        }
                        let job = sh.cur.lock().unwrap().clone();
                        if let Some(job) = job {
                            work(&job);
                        }
                    }
                })
                .expect("spawn matmul worker");
        }
        Pool { sh, workers, busy: Mutex::new(()) }
    }

    /// Run `f(0..n)` across the pool and the calling thread; returns when every call has finished.
    pub fn run(&self, n: usize, f: &(dyn Fn(usize) + Sync)) {
        if n == 0 {
            return;
        }
        let _one_at_a_time = self.busy.lock().unwrap();
        if self.workers == 0 || n == 1 {
            (0..n).for_each(f);
            return;
        }
        let fp: *const &(dyn Fn(usize) + Sync) = &f;
        let job = Arc::new(Job { next: AtomicUsize::new(0), done: AtomicUsize::new(0), total: n, f: fp as usize });
        *self.sh.cur.lock().unwrap() = Some(job.clone());
        self.sh.gen.fetch_add(1, Ordering::Release);
        {
            let _g = self.sh.park.lock().unwrap();
            self.sh.cv.notify_all();
        }
        work(&job);
        let mut spins = 0u32;
        while job.done.load(Ordering::Acquire) < n {
            spins += 1;
            if spins.is_multiple_of(1024) {
                std::thread::yield_now();
            }
            std::hint::spin_loop();
        }
    }
}

static POOL: OnceLock<Pool> = OnceLock::new();

/// Size the global pool (call once, before the first matmul); later calls are ignored.
pub fn init(threads: usize) {
    POOL.get_or_init(|| Pool::new(threads.max(1)));
}

pub fn global() -> &'static Pool {
    POOL.get_or_init(|| Pool::new(std::thread::available_parallelism().map_or(8, |n| n.get()).min(16)))
}

pub fn threads() -> usize {
    global().workers + 1
}

/// Disjoint mutable rows of a buffer, handed out by index to concurrent tasks.
pub struct Rows {
    ptr: *mut f32,
    width: usize,
    n: usize,
}
unsafe impl Sync for Rows {}
unsafe impl Send for Rows {}

impl Rows {
    pub fn new(buf: &mut [f32], width: usize) -> Rows {
        Rows { ptr: buf.as_mut_ptr(), width, n: buf.len() / width }
    }
    /// SAFETY of the aliasing: callers (`par_rows`) give each index to exactly one task.
    #[allow(clippy::mut_from_ref)]
    pub fn row(&self, i: usize) -> &mut [f32] {
        assert!(i < self.n);
        unsafe { std::slice::from_raw_parts_mut(self.ptr.add(i * self.width), self.width) }
    }
}

/// Run `f(i)` for i in 0..n, `block` consecutive indices per task.
pub fn par_rows(n: usize, block: usize, f: &(dyn Fn(usize) + Sync)) {
    global().run(n.div_ceil(block), &|t| {
        for i in t * block..((t + 1) * block).min(n) {
            f(i);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Many short-lived caller threads, each running a few jobs and exiting while the workers are still spinning on
    /// their last job: workers must never touch a finished job's closure (its thread's stack may already be gone).
    #[test]
    fn workers_survive_exited_callers() {
        init(4);
        let hs: Vec<_> = (0..16)
            .map(|k| {
                std::thread::spawn(move || {
                    for r in 0..20 {
                        let sum = AtomicUsize::new(0);
                        global().run(32, &|i| {
                            sum.fetch_add(i + k + r, Ordering::Relaxed);
                        });
                        assert_eq!(sum.load(Ordering::Relaxed), (0..32).map(|i| i + k + r).sum::<usize>());
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
