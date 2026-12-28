use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{EngineEvent, EventSink};

/// CEF không báo hết mọi việc nó cần làm, nên phải ghé qua ít nhất từng này lâu một lần.
const MAX_INTERVAL: Duration = Duration::from_millis(33);

/// Ghép vòng lặp của CEF vào vòng lặp sự kiện của cửa sổ.
///
/// Một luồng nhỏ đóng vai đồng hồ: CEF hẹn giờ qua [`Scheduler`], tới giờ thì luồng này gửi
/// [`EngineEvent::WorkScheduled`] để luồng chính gọi `do_message_loop_work`.
pub struct Pump {
    scheduler: Scheduler,
    /// Đã gửi sự kiện mà luồng chính chưa xử lý, để không dồn ứ khi máy chậm.
    queued: Arc<AtomicBool>,
}

#[derive(Clone)]
pub struct Scheduler(mpsc::Sender<Duration>);

impl Scheduler {
    /// Lịch mới thay cho lịch cũ.
    pub fn schedule(&self, delay_ms: i64) {
        let delay = Duration::from_millis(u64::try_from(delay_ms).unwrap_or(0));
        // Lỗi nghĩa là trình duyệt đang thoát và không cần chạy nữa.
        let _ = self.0.send(delay.min(MAX_INTERVAL));
    }
}

impl Pump {
    pub fn start(sink: EventSink) -> Self {
        let (sender, receiver) = mpsc::channel::<Duration>();
        let queued = Arc::new(AtomicBool::new(false));
        let already_queued = queued.clone();
        thread::spawn(move || {
            let mut deadline = Instant::now();
            loop {
                match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(delay) => deadline = Instant::now() + delay,
                    Err(RecvTimeoutError::Timeout) => {
                        if !already_queued.swap(true, Ordering::AcqRel) {
                            sink(EngineEvent::WorkScheduled);
                        }
                        deadline = Instant::now() + MAX_INTERVAL;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Self {
            scheduler: Scheduler(sender),
            queued,
        }
    }

    pub fn scheduler(&self) -> Scheduler {
        self.scheduler.clone()
    }

    /// Gọi ngay trước khi chạy CEF, để việc phát sinh trong lượt này được hẹn lượt mới.
    pub fn begin_turn(&self) {
        self.queued.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_never_pile_up_while_the_main_thread_is_busy() {
        let (sender, turns) = mpsc::channel();
        let sender = std::sync::Mutex::new(sender);
        let pump = Pump::start(Arc::new(move |_| {
            let _ = sender.lock().unwrap().send(());
        }));
        let wait = Duration::from_millis(500);
        turns.recv_timeout(wait).unwrap();
        for _ in 0..50 {
            pump.scheduler().schedule(0);
        }
        assert!(turns.recv_timeout(MAX_INTERVAL * 3).is_err());
        pump.begin_turn();
        turns.recv_timeout(wait).unwrap();
    }
}
