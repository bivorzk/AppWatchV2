use std::thread;

use crate::{
    common::config::{IDLE_THRESHOLD, POLL_INTERVAL},
    common::domain::Sample,
    common::ports::{Clock, ForegroundProbe, IdleProbe, RunRepository, RunningProbe, SessionRepository},
    activity::tracker::{RunTracker, Tracker},
};

/// Samples the system on a fixed interval and feeds the trackers.
pub struct Monitor<R> {
    foreground: Box<dyn ForegroundProbe + Send>,
    idle: Box<dyn IdleProbe + Send>,
    running: Box<dyn RunningProbe + Send>,
    clock: Box<dyn Clock + Send>,
    repository: R,
    tracker: Tracker,
    run_tracker: RunTracker,
}

impl<R: SessionRepository + RunRepository + Send + 'static> Monitor<R> {
    pub fn new(
        foreground: impl ForegroundProbe + Send + 'static,
        idle: impl IdleProbe + Send + 'static,
        running: impl RunningProbe + Send + 'static,
        clock: impl Clock + Send + 'static,
        repository: R,
    ) -> Self {
        Self {
            foreground: Box::new(foreground),
            idle: Box::new(idle),
            running: Box::new(running),
            clock: Box::new(clock),
            repository,
            tracker: Tracker::default(),
            run_tracker: RunTracker::default(),
        }
    }

    pub fn spawn(mut self) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            loop {
                self.tick();
                thread::sleep(POLL_INTERVAL);
            }
        })
    }

    fn tick(&mut self) {
        let sample = Sample {
            at: self.clock.now(),
            app: self.foreground.foreground_app(),
            idle: self.idle.idle_for() >= IDLE_THRESHOLD,
        };
        if let Err(error) = self.tracker.tick(&sample, &mut self.repository) {
            eprintln!("tracking failed: {error}");
        }
        let running = self.running.running_apps();
        if let Err(error) = self
            .run_tracker
            .tick(sample.at, &running, &mut self.repository)
        {
            eprintln!("run tracking failed: {error}");
        }
    }
}
