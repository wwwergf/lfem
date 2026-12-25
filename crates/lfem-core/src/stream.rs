//! 有界内存流式处理的基础设施：
//! - `CancelToken`：每处理一个分块检查一次，实现块级取消
//! - `Meter`：吞吐 EWMA + ETA（两级平滑）
//! - `spawn_job`：把重活（OpenPGP / 压缩 / 哈希 / 容器）放进独立工作线程，通过通道回传进度事件
//!   （工作线程 + 有界缓冲）。

use crate::error::{AppError, Code, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    #[inline]
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(AppError::new(Code::Cancel, "任务已按请求取消"))
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug)]
pub struct Progress {
    pub stage: &'static str,
    pub bytes: u64,
    pub total: Option<u64>,
    pub elapsed_ms: u128,
    pub rate_bps: f64,
    pub eta_ms: Option<u64>,
}

impl Progress {
    pub fn percent(&self) -> Option<f64> {
        self.total.filter(|t| *t > 0).map(|t| (self.bytes as f64 / t as f64 * 100.0).min(100.0))
    }
}

/// 进度节流器：默认 100ms 一次，结束强制输出一次。`total` 未知（管道输入）时只报速率不报 ETA。
pub struct Tracker<'a> {
    stage: &'static str,
    total: Option<u64>,
    start: Instant,
    last_emit: Instant,
    last_bytes: u64,
    cur: u64,
    rate: f64,
    emit_every: Duration,
    cb: &'a mut dyn FnMut(Progress),
}

impl<'a> Tracker<'a> {
    pub fn new(stage: &'static str, total: Option<u64>, cb: &'a mut dyn FnMut(Progress)) -> Self {
        let now = Instant::now();
        Tracker {
            stage,
            total,
            start: now,
            last_emit: now,
            last_bytes: 0,
            cur: 0,
            rate: 0.0,
            emit_every: Duration::from_millis(100),
            cb,
        }
    }

    fn build(&mut self, now: Instant) -> Progress {
        let dt = now.duration_since(self.last_emit).as_secs_f64();
        if dt > 0.0 && self.cur > self.last_bytes {
            let inst = (self.cur - self.last_bytes) as f64 / dt;
            self.rate = if self.rate == 0.0 { inst } else { 0.3 * inst + 0.7 * self.rate };
        }
        self.last_emit = now;
        self.last_bytes = self.cur;
        let eta_ms = match self.total {
            Some(t) if self.rate > 1.0 => Some(((t.saturating_sub(self.cur)) as f64 / self.rate * 1000.0) as u64),
            _ => None,
        };
        Progress {
            stage: self.stage,
            bytes: self.cur,
            total: self.total,
            elapsed_ms: now.duration_since(self.start).as_millis(),
            rate_bps: self.rate,
            eta_ms,
        }
    }

    /// 推进 `n` 字节；节流输出
    pub fn advance(&mut self, n: u64) {
        self.cur += n;
        let now = Instant::now();
        if now.duration_since(self.last_emit) >= self.emit_every {
            let p = self.build(now);
            (self.cb)(p);
        }
    }

    /// 结束：强制输出最终快照
    pub fn finish(&mut self) -> Progress {
        let p = self.build(Instant::now());
        (self.cb)(p.clone());
        p
    }
}

#[derive(Debug)]
pub enum Event<T> {
    Progress(Progress),
    Done(Result<T>),
}

/// 工作线程句柄。`cancel()` 是线程安全的；`wait_with` 在调用线程消费进度并等待结果。
pub struct JobHandle<T: Send + 'static> {
    pub cancel: CancelToken,
    rx: Receiver<Event<T>>,
    join: Option<JoinHandle<()>>,
}

impl<T: Send + 'static> JobHandle<T> {
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn wait_with(&mut self, mut on_progress: impl FnMut(&Progress)) -> Result<T> {
        let mut result: Option<Result<T>> = None;
        while let Ok(ev) = self.rx.recv() {
            match ev {
                Event::Progress(p) => on_progress(&p),
                Event::Done(r) => {
                    result = Some(r);
                    break;
                }
            }
        }
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
        match result {
            Some(r) => r,
            None => Err(AppError::new(Code::Internal, "工作线程异常终止，未返回结果")),
        }
    }

    pub fn wait(self) -> Result<T> {
        let mut this = self;
        this.wait_with(|_| {})
    }

    /// 非阻塞取事件（GUI 事件循环用）
    pub fn try_recv(&self) -> Option<Event<T>> {
        self.rx.try_recv().ok()
    }
}

/// 在独立工作线程执行 `f`；进度通过通道回传。闭包 panic 会被捕获并转成 `E_INTERNAL`。
pub fn spawn_job<T, F>(f: F) -> JobHandle<T>
where
    T: Send + 'static,
    F: FnOnce(CancelToken, &mut dyn FnMut(Progress)) -> Result<T> + Send + 'static,
{
    let cancel = CancelToken::new();
    let (tx, rx): (Sender<Event<T>>, Receiver<Event<T>>) = channel();
    let c2 = cancel.clone();
    let join = thread::Builder::new()
        .name("lfem-worker".into())
        .spawn(move || {
            let tx_progress = tx.clone();
            let mut emit = move |p: Progress| {
                let _ = tx_progress.send(Event::Progress(p));
            };
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(c2, &mut emit)));
            let res = match outcome {
                Ok(r) => r,
                Err(_) => Err(AppError::new(Code::Internal, "工作线程内部 panic（已被兜底捕获）")),
            };
            let _ = tx.send(Event::Done(res));
        })
        .expect("创建工作线程失败");
    JobHandle { cancel, rx, join: Some(join) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_stops_job_and_reports_code() {
        let h = spawn_job::<u64, _>(|cancel, emit| {
            let mut done = 0u64;
            let mut cb = |p: Progress| emit(p);
            let mut tk = Tracker::new("test", Some(100), &mut cb);
            for _ in 0..100 {
                cancel.check()?;
                done += 1;
                tk.advance(1);
            }
            tk.finish();
            Ok(done)
        });
        h.cancel();
        let e = h.wait().unwrap_err();
        assert_eq!(e.code, Code::Cancel);
    }

    #[test]
    fn job_reports_progress_and_result() {
        let mut h = spawn_job::<u64, _>(|_c, emit| {
            let mut cb = |p: Progress| emit(p);
            let mut tk = Tracker::new("test", Some(10), &mut cb);
            for _ in 0..10 {
                tk.advance(1);
            }
            let last = tk.finish();
            Ok(last.bytes)
        });
        let mut seen = 0u64;
        let r = h.wait_with(|p| seen = p.bytes).unwrap();
        assert_eq!(r, 10);
        assert_eq!(seen, 10);
    }

    #[test]
    fn panic_in_job_is_contained() {
        let h = spawn_job::<(), _>(|_c, _e| panic!("boom"));
        let e = h.wait().unwrap_err();
        assert_eq!(e.code, Code::Internal);
    }
}
