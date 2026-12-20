//! Bounded, process-local queue. Closing the file browser does not lose an
//! active transfer. The worker never touches GPUI or QuickJS.
use super::copy::{self, Transfer};
use crate::remote::tailnet::{self, Peer, Route};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Queued,
    Connecting,
    Scanning,
    Relay,
    Running,
    Cancelled,
    Failed,
    Done,
}

impl Phase {
    fn finished(self) -> bool {
        matches!(self, Self::Cancelled | Self::Failed | Self::Done)
    }
}

#[derive(Serialize)]
struct Progress {
    id: u64,
    phase: Phase,
    machine: String,
    direction: copy::Direction,
    name: String,
    current: String,
    route: Route,
    bytes: u64,
    total: u64,
    speed: u64,
    items: usize,
    completed: usize,
    skipped: usize,
    error: Option<String>,
    cancelling: bool,
    #[serde(skip)]
    allow_relay: bool,
    #[serde(skip)]
    started: Instant,
    #[serde(skip)]
    last_sample: Instant,
    #[serde(skip)]
    last_bytes: u64,
    #[serde(skip)]
    checked: Instant,
}

fn bytes_per_second(bytes: u64, elapsed: Duration) -> u64 {
    if bytes == 0 || elapsed.is_zero() {
        return 0;
    }
    ((bytes as f64 / elapsed.as_secs_f64()).round() as u64).max(1)
}

impl Progress {
    fn sample(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.last_sample);
        match self.phase {
            // Effective throughput from the start of copying until the last rename.
            // Queueing, connection setup, enumeration and relay prompts are excluded.
            Phase::Done => self.speed = bytes_per_second(self.bytes, now.saturating_duration_since(self.started)),
            Phase::Running if elapsed >= Duration::from_millis(300) => {
                self.speed = bytes_per_second(self.bytes - self.last_bytes, elapsed);
                self.last_bytes = self.bytes;
                self.last_sample = now;
            }
            Phase::Running => (),
            _ => self.speed = 0,
        }
    }
}

pub struct Job {
    pub spec: Transfer,
    progress: Mutex<Progress>,
    resume: Condvar,
}

impl Job {
    fn new(id: u64, spec: Transfer) -> Self {
        let now = Instant::now();
        let p = Progress {
            id,
            phase: Phase::Queued,
            machine: spec.endpoint.ip.to_string(),
            direction: spec.direction,
            name: spec.sources.first().and_then(|s| s.rsplit(['/', '\\']).next()).unwrap_or("").into(),
            current: String::new(),
            route: Route::Unknown,
            bytes: 0,
            total: 0,
            speed: 0,
            items: 0,
            completed: 0,
            skipped: 0,
            error: None,
            cancelling: false,
            allow_relay: spec.allow_relay,
            started: now,
            last_sample: now,
            last_bytes: 0,
            checked: now,
        };
        Self { spec, progress: Mutex::new(p), resume: Condvar::new() }
    }

    fn state(&self) -> MutexGuard<'_, Progress> {
        self.progress.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn route(&self, peer: Peer) -> Result<()> {
        let mut p = self.state();
        p.route = peer.route;
        p.machine = peer.name;
        let previous = p.phase;
        if matches!(p.route, Route::Derp | Route::PeerRelay) && !p.allow_relay {
            p.phase = Phase::Relay;
            p.speed = 0;
            let paused = Instant::now();
            while !p.allow_relay && !p.cancelling {
                p = self.resume.wait(p).unwrap_or_else(|e| e.into_inner());
            }
            let resumed = Instant::now();
            p.started += resumed.duration_since(paused);
            p.phase = previous;
            p.last_bytes = p.bytes;
            p.last_sample = resumed;
        }
        p.checked = Instant::now();
        ensure!(!p.cancelling, "Cancelled");
        Ok(())
    }

    pub fn check(&self) -> Result<()> {
        let p = self.state();
        ensure!(!p.cancelling, "Cancelled");
        if p.checked.elapsed() >= Duration::from_secs(5) {
            drop(p);
            self.route(self.spec.endpoint.resolve(&tailnet::list()?)?)?;
        }
        Ok(())
    }

    pub fn scanning(&self, peer: Peer) -> Result<()> {
        self.route(peer)?;
        self.state().phase = Phase::Scanning;
        Ok(())
    }

    pub fn begin(&self, items: usize, total: u64) {
        let mut p = self.state();
        p.items = items;
        p.total = total;
        p.phase = Phase::Running;
        p.started = Instant::now();
        p.last_sample = p.started;
    }

    pub fn item(&self, path: &str) -> Result<()> {
        self.check()?;
        self.state().current = path.into();
        Ok(())
    }

    pub fn bytes(&self, n: u64) -> Result<()> {
        self.check()?;
        let mut p = self.state();
        p.bytes += n;
        p.sample(Instant::now());
        Ok(())
    }

    pub fn complete(&self, skip: Option<u64>) {
        let mut p = self.state();
        if let Some(size) = skip {
            p.skipped += 1;
            p.total = p.total.saturating_sub(size);
        } else {
            p.completed += 1;
        }
    }

    fn run(&self) {
        {
            let mut p = self.state();
            if p.phase == Phase::Cancelled {
                return;
            }
            p.phase = Phase::Connecting;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| copy::run(self)))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Transfer interrupted")));
        let mut p = self.state();
        if let Err(e) = result {
            p.phase = if p.cancelling { Phase::Cancelled } else { Phase::Failed };
            if !p.cancelling || format!("{e:#}").contains(".part") {
                p.error = Some(format!("{e:#}").chars().take(600).collect());
            }
        } else {
            p.phase = Phase::Done;
            p.current.clear();
        }
        p.sample(Instant::now());
        p.cancelling = false;
    }
}

#[derive(Default)]
struct Queue {
    next: u64,
    list: VecDeque<Arc<Job>>,
    worker: bool,
}

static QUEUE: LazyLock<Mutex<Queue>> = LazyLock::new(Default::default);
fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

fn worker() {
    loop {
        let job = {
            let mut q = queue();
            let next = q.list.iter().find(|j| j.state().phase == Phase::Queued).cloned();
            if next.is_none() {
                q.worker = false;
            }
            next
        };
        let Some(job) = job else { return };
        job.run();
    }
}

fn enqueue(q: &mut Queue, spec: Transfer) -> Result<Value> {
    ensure!(!spec.sources.is_empty() && spec.sources.len() <= 10000, "Choose between 1 and 10,000 items.");
    ensure!(!spec.destination.is_empty(), "Select a destination folder.");
    while q.list.len() >= 32 {
        let i = q
            .list
            .iter()
            .position(|j| j.state().phase.finished())
            .context("Queue full. Finish or cancel a transfer first.")?;
        q.list.remove(i);
    }
    q.next += 1;
    q.list.push_back(Arc::new(Job::new(q.next, spec)));
    if !q.worker {
        if let Err(e) = std::thread::Builder::new().name("file-transfer".into()).spawn(worker) {
            q.list.pop_back();
            return Err(e.into());
        }
        q.worker = true;
    }
    Ok(json!({"id":q.next}))
}

pub fn busy() -> bool {
    queue().list.iter().any(|j| !j.state().phase.finished())
}

pub fn handle(action: &str, data: Value) -> Result<Value> {
    let mut q = queue();
    match action {
        "start" => return enqueue(&mut q, serde_json::from_value(data)?),
        "jobs" => {
            let now = Instant::now();
            return Ok(Value::Array(
                q.list
                    .iter()
                    .map(|j| {
                        let mut p = j.state();
                        // Sample a stalled connection too, so a stale peak is not left on screen.
                        if p.phase == Phase::Running {
                            p.sample(now);
                        }
                        json!(&*p)
                    })
                    .collect(),
            ));
        }
        "clear" => q.list.retain(|j| !j.state().phase.finished()),
        _ => {
            let id = data["id"].as_u64().context("Choose a task")?;
            let i = q.list.iter().position(|j| j.state().id == id).context("Task not found")?;
            let job = q.list[i].clone();
            let mut p = job.state();
            match action {
                "cancel" if !p.phase.finished() => {
                    if p.phase == Phase::Queued {
                        p.phase = Phase::Cancelled;
                    } else {
                        p.cancelling = true;
                    }
                    job.resume.notify_all();
                }
                "continue" if p.phase == Phase::Relay => {
                    p.allow_relay = true;
                    job.resume.notify_all();
                }
                "retry" if matches!(p.phase, Phase::Failed | Phase::Cancelled) => {
                    drop(p);
                    q.list.remove(i);
                    return enqueue(&mut q, job.spec.clone());
                }
                "cancel" | "continue" => {}
                _ => bail!("Task cannot perform this action"),
            }
        }
    }
    Ok(json!({"ok":true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_speed_reflects_idle_periods_then_becomes_an_average() {
        let spec = serde_json::from_value(json!({
            "endpoint":{"peer":"machine","ip":"100.70.1.2","port":22,"user":"dev","private_key":true},
            "sources":["/folder"],"destination":"/tmp","direction":"upload","conflict":"skip"
        }))
        .unwrap();
        let job = Job::new(1, spec);
        job.begin(1, 4096);
        let mut state = job.state();
        let start = state.started;
        state.bytes = 1024;
        state.sample(start + Duration::from_millis(500));
        assert_eq!(state.speed, 2048);
        state.sample(start + Duration::from_secs(1));
        assert_eq!(state.speed, 0);
        state.bytes = 4096;
        state.sample(start + Duration::from_millis(1500));
        assert_eq!(state.speed, 6144);
        state.phase = Phase::Done;
        state.sample(start + Duration::from_secs(2));
        assert_eq!(state.speed, 2048);
        assert_eq!(bytes_per_second(0, Duration::from_secs(1)), 0);
    }
}
