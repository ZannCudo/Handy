//! Temporary changes to the system output (mute or lower) for the length of a
//! recording, and putting the output back afterwards.
//!
//! The restore can be delayed, so every "is this still wanted?" check runs
//! under the same lock as the change it guards. A late apply or restore from an
//! earlier recording therefore can't undo what a newer one has done.

use log::debug;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The system's default output device.
pub trait OutputControl: Send + Sync + 'static {
    /// `None` when the state can't be read.
    fn muted(&self) -> Option<bool>;
    fn set_muted(&self, muted: bool);
    /// One level per channel (or a single master level), each in `0.0..=1.0`.
    fn volume(&self) -> Option<Vec<f32>>;
    fn set_volume(&self, levels: &[f32]);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OverrideRequest {
    Mute,
    /// Lower to this level, `0.0..=1.0`. Never raises a quieter output.
    Lower {
        level: f32,
    },
}

/// What we changed, with what is needed to undo it.
#[derive(Debug)]
enum Applied {
    Muted { prev_muted: Option<bool> },
    Lowered { previous: Vec<f32> },
}

#[derive(Debug, Default)]
struct State {
    applied: Option<Applied>,
    /// Bumped to cancel a delayed restore that hasn't run yet.
    restore_epoch: u64,
}

struct Inner<C> {
    control: C,
    state: Mutex<State>,
}

pub struct OutputOverride<C: OutputControl> {
    inner: Arc<Inner<C>>,
}

impl<C: OutputControl> Clone for OutputOverride<C> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<C: OutputControl> Inner<C> {
    fn restore(&self, state: &mut State) {
        match state.applied.take() {
            // A system that was already muted stays muted. Unknown (`None`)
            // unmutes, so audio is never left stranded muted by us.
            Some(Applied::Muted { prev_muted }) => {
                if prev_muted != Some(true) {
                    self.control.set_muted(false);
                }
                debug!("Mute removed (restored prev_muted={prev_muted:?})");
            }
            Some(Applied::Lowered { previous }) => {
                self.control.set_volume(&previous);
                debug!("Output volume restored to {previous:?}");
            }
            None => {}
        }
    }
}

impl<C: OutputControl> OutputOverride<C> {
    pub fn new(control: C) -> Self {
        Self {
            inner: Arc::new(Inner {
                control,
                state: Mutex::new(State::default()),
            }),
        }
    }

    /// Mutes or lowers the output. Does nothing if a change is already in
    /// place, so our own change is never mistaken for the user's setting.
    pub fn apply(&self, request: OverrideRequest, still_wanted: impl FnOnce() -> bool) {
        let mut state = self.inner.state.lock().unwrap();
        if !still_wanted() || state.applied.is_some() {
            return;
        }
        let control = &self.inner.control;
        state.applied = match request {
            OverrideRequest::Mute => {
                let prev_muted = control.muted();
                control.set_muted(true);
                debug!("Mute applied (prev_muted={prev_muted:?})");
                Some(Applied::Muted { prev_muted })
            }
            OverrideRequest::Lower { level } => {
                // A muted system is already silent: leave it alone.
                if control.muted() == Some(true) {
                    return;
                }
                // Without the current volume there is nothing to restore to.
                let Some(previous) = control.volume() else {
                    debug!("Output volume can't be read; not lowering it");
                    return;
                };
                let loudest = previous.iter().copied().fold(0.0_f32, f32::max);
                if loudest <= level {
                    return;
                }
                // Scale every channel alike to keep the left/right balance.
                let lowered: Vec<f32> = previous.iter().map(|v| v / loudest * level).collect();
                control.set_volume(&lowered);
                debug!("Output volume lowered from {previous:?} to {lowered:?}");
                Some(Applied::Lowered { previous })
            }
        };
    }

    /// Whether the output is currently muted or lowered by us.
    pub fn is_active(&self) -> bool {
        self.inner.state.lock().unwrap().applied.is_some()
    }

    /// A new recording is starting: leave the output as it is, and drop any
    /// delayed restore left over from the previous one.
    pub fn cancel_pending_restore(&self) {
        self.inner.state.lock().unwrap().restore_epoch += 1;
    }

    /// Restores after `delay`, then calls `done`. Returns at once. If a newer
    /// recording takes over first, neither happens.
    pub fn restore_after(
        &self,
        delay: Duration,
        still_wanted: impl FnOnce() -> bool,
        done: impl FnOnce() + Send + 'static,
    ) {
        let mut state = self.inner.state.lock().unwrap();
        if !still_wanted() {
            return;
        }
        state.restore_epoch += 1;
        let epoch = state.restore_epoch;

        if state.applied.is_none() || delay.is_zero() {
            self.inner.restore(&mut state);
            drop(state);
            done();
            return;
        }
        drop(state);

        let inner = Arc::clone(&self.inner);
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            {
                let mut state = inner.state.lock().unwrap();
                if state.restore_epoch != epoch {
                    return;
                }
                inner.restore(&mut state);
            }
            done();
        });
    }

    /// Restores immediately if `still_wanted`.
    pub fn restore_now_if(&self, still_wanted: impl FnOnce() -> bool) {
        let mut state = self.inner.state.lock().unwrap();
        if still_wanted() {
            state.restore_epoch += 1;
            self.inner.restore(&mut state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;

    #[derive(Clone)]
    struct FakeOutput(Arc<Mutex<(bool, Vec<f32>)>>);

    impl OutputControl for FakeOutput {
        fn muted(&self) -> Option<bool> {
            Some(self.0.lock().unwrap().0)
        }
        fn set_muted(&self, muted: bool) {
            self.0.lock().unwrap().0 = muted;
        }
        fn volume(&self) -> Option<Vec<f32>> {
            Some(self.0.lock().unwrap().1.clone())
        }
        fn set_volume(&self, levels: &[f32]) {
            self.0.lock().unwrap().1 = levels.to_vec();
        }
    }

    const LOWER: OverrideRequest = OverrideRequest::Lower { level: 0.2 };
    const DELAY: Duration = Duration::from_millis(100);

    fn setup(muted: bool, volume: &[f32]) -> (FakeOutput, OutputOverride<FakeOutput>) {
        let fake = FakeOutput(Arc::new(Mutex::new((muted, volume.to_vec()))));
        (fake.clone(), OutputOverride::new(fake))
    }

    fn restore_now(output: &OutputOverride<FakeOutput>) {
        output.restore_now_if(|| true);
    }

    #[test]
    fn mute_restores_the_users_own_mute_state() {
        for was_muted in [false, true] {
            let (fake, output) = setup(was_muted, &[0.8]);
            output.apply(OverrideRequest::Mute, || true);
            assert_eq!(fake.muted(), Some(true));
            restore_now(&output);
            assert_eq!(fake.muted(), Some(was_muted));
        }
    }

    #[test]
    fn lowering_keeps_the_balance_and_restores_it() {
        let (fake, output) = setup(false, &[0.8, 0.4]);
        output.apply(LOWER, || true);
        assert_eq!(fake.volume(), Some(vec![0.2, 0.1]));
        // A second apply must not snapshot the lowered volume.
        output.apply(LOWER, || true);
        restore_now(&output);
        assert_eq!(fake.volume(), Some(vec![0.8, 0.4]));
    }

    #[test]
    fn lowering_leaves_a_quieter_or_muted_output_alone() {
        for (muted, volume) in [(false, 0.1), (true, 0.9)] {
            let (fake, output) = setup(muted, &[volume]);
            output.apply(LOWER, || true);
            assert!(!output.is_active());
            assert_eq!(fake.volume(), Some(vec![volume]));
        }
    }

    #[test]
    fn the_restore_waits_for_the_delay() {
        let (fake, output) = setup(false, &[0.8]);
        output.apply(OverrideRequest::Mute, || true);
        let (tx, rx) = mpsc::channel();
        let started = Instant::now();
        output.restore_after(DELAY, || true, move || tx.send(()).unwrap());
        assert_eq!(fake.muted(), Some(true));
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(started.elapsed() >= DELAY);
        assert_eq!(fake.muted(), Some(false));
    }

    #[test]
    fn a_new_recording_cancels_the_pending_restore() {
        let (fake, output) = setup(false, &[0.8]);
        output.apply(LOWER, || true);
        let (tx, rx) = mpsc::channel();
        output.restore_after(DELAY, || true, move || tx.send(()).unwrap());
        output.cancel_pending_restore();
        // The sender is dropped without sending once the thread gives up.
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_err());
        assert_eq!(fake.volume(), Some(vec![0.2]));
    }

    #[test]
    fn stale_requests_are_ignored() {
        let (fake, output) = setup(false, &[0.8]);
        output.apply(OverrideRequest::Mute, || false);
        assert_eq!(fake.muted(), Some(false));

        output.apply(OverrideRequest::Mute, || true);
        output.restore_after(Duration::ZERO, || false, || panic!("stale restore"));
        output.restore_now_if(|| false);
        assert_eq!(fake.muted(), Some(true));
    }

    #[test]
    fn with_nothing_to_restore_done_runs_at_once() {
        let (_, output) = setup(false, &[0.8]);
        let (tx, rx) = mpsc::channel();
        output.restore_after(
            Duration::from_secs(60),
            || true,
            move || tx.send(()).unwrap(),
        );
        assert!(rx.try_recv().is_ok());
    }
}
