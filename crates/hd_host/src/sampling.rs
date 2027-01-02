//! Samples of what a program runs, as numbers, at each tick of the process's epoch
//! clock. The program `hd` makes the profile of them, and knows the functions'
//! names (`selfhost/src/diag/profile.hd`).

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Instant, SystemTime};

use hd_base::wire::Writer;

use crate::host::Host;
use crate::runtime::epochs;

/// The samples of a run, which the run that gets this adds to.
#[derive(Clone, Default)]
pub struct Samples(Arc<Mutex<Taken>>);

#[derive(Default)]
struct Taken {
    /// When sampling began, by this process's clock and by the calendar.
    start: Option<(Instant, SystemTime)>,
    /// For each sample its time since the start in nanoseconds, how many of its
    /// functions, from the outermost, are those of the sample before, how many
    /// follow, and those by index.
    samples: Writer,
    last: Vec<u32>,
}

impl Taken {
    fn elapsed(&self) -> u64 {
        let elapsed = self
            .start
            .map_or(0, |(start, _)| start.elapsed().as_nanos());
        u64::try_from(elapsed).unwrap_or(u64::MAX)
    }

    /// cost: the live stack, of which only what changed is kept.
    fn add(&mut self, trace: &hd_engine::WasmBacktrace) {
        let frames = trace.frames().iter().rev();
        let now: Vec<u32> = frames.map(hd_engine::FrameInfo::func_index).collect();
        let same = now.iter().zip(&self.last).take_while(|(a, b)| a == b);
        let same = same.count();
        self.samples.u64(self.elapsed());
        // ruled out: a count of functions, and no address; no stack has more.
        // ast-grep-ignore: wasm-address-class
        self.samples.u32(u32::try_from(same).unwrap_or(u32::MAX));
        self.samples.len_of(&now[same..]);
        for func in &now[same..] {
            self.samples.u32(*func);
        }
        self.last = now;
    }
}

impl Samples {
    /// Samples `store` at each tick, from before its module's start function. The
    /// deadline and the interrupt stay checked at every tick.
    pub(crate) fn attach(
        self,
        engine: &Arc<hd_engine::Engine>,
        store: &mut hd_engine::Store<Host>,
    ) -> Result<(), String> {
        epochs::register(engine)?;
        self.taken().start = Some((Instant::now(), SystemTime::now()));
        store.epoch_deadline_callback(move |context| {
            self.taken().add(&context.trace());
            context.data().check_deadline()?;
            Ok(hd_engine::UpdateDeadline::Continue(1))
        });
        store.set_epoch_deadline(1);
        Ok(())
    }

    fn taken(&self) -> std::sync::MutexGuard<'_, Taken> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes the time between two samples, when they began by the calendar, how
    /// long ago that was, each in nanoseconds, and the samples.
    pub fn write(&self, out: &mut Writer) {
        let taken = self.taken();
        let began = taken
            .start
            .and_then(|(_, at)| at.duration_since(SystemTime::UNIX_EPOCH).ok());
        for time in [epochs::INTERVAL, began.unwrap_or_default()] {
            out.u64(u64::try_from(time.as_nanos()).unwrap_or(u64::MAX));
        }
        out.u64(taken.elapsed());
        out.blob(&taken.samples.bytes);
    }
}
