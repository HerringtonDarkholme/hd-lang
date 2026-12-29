//! Samples of what a program runs, in Firefox's processed profile format,
//! which <https://profiler.firefox.com/> shows.

use std::time::{Duration, Instant, SystemTime};

use fxprof_processed_profile::{
    CategoryHandle, Frame, FrameFlags, FrameInfo, ProcessHandle, Profile, ReferenceTimestamp,
    StringHandle, ThreadHandle, Timestamp,
};

use crate::{AsContext, Engine, Module, Result};

/// A profile that samples are added to.
#[derive(Debug)]
pub struct GuestProfiler {
    profile: Profile,
    /// The modules whose functions are in the profile.
    modules: Vec<Module>,
    process: ProcessHandle,
    thread: ThreadHandle,
    start: Instant,
}

impl GuestProfiler {
    /// Starts the profile of a program that is sampled each `interval`.
    pub fn new(
        engine: &Engine,
        name: &str,
        interval: Duration,
        modules: impl IntoIterator<Item = (String, Module)>,
    ) -> Result<GuestProfiler> {
        let _ = engine;
        let zero = ReferenceTimestamp::from_millis_since_unix_epoch(0.0);
        let mut profile = Profile::new(name, zero, interval.into());
        profile.set_reference_timestamp(SystemTime::now().into());
        let start = Timestamp::from_nanos_since_reference(0);
        let process = profile.add_process(name, 0, start);
        let thread = profile.add_thread(process, 0, start, true);
        Ok(GuestProfiler {
            profile,
            modules: modules.into_iter().map(|(_, module)| module).collect(),
            process,
            thread,
            start: Instant::now(),
        })
    }

    fn now(&self) -> Timestamp {
        let nanos = u64::try_from(self.start.elapsed().as_nanos()).unwrap_or(u64::MAX);
        Timestamp::from_nanos_since_reference(nanos)
    }

    /// Adds what runs now, which left its code to call the host. A function
    /// is named by its index among those that its module defines.
    pub fn sample(&mut self, store: impl AsContext, delta: Duration) {
        let now = self.now();
        let trace = store.as_context().0.core.trace_call();
        // The profile has the outermost function first.
        let mut frames: Vec<StringHandle> = Vec::with_capacity(trace.frames().len());
        for frame in trace.frames().iter().rev() {
            let module = frame.module();
            if self
                .modules
                .iter()
                .any(|own| std::sync::Arc::ptr_eq(&own.0, &module.0))
            {
                let defined = frame.func_index() - module.0.meta.imported_funcs;
                frames.push(
                    self.profile
                        .intern_string(&format!("<wasm function {defined}>")),
                );
            }
        }
        let frames = frames.into_iter().map(|name| FrameInfo {
            frame: Frame::Label(name),
            category_pair: CategoryHandle::OTHER.into(),
            flags: FrameFlags::empty(),
        });
        let stack = self.profile.intern_stack_frames(self.thread, frames);
        self.profile
            .add_sample(self.thread, now, stack, delta.into(), 1);
    }

    /// Writes the profile as JSON.
    pub fn finish(mut self, output: impl std::io::Write) -> Result<()> {
        let now = self.now();
        self.profile.set_thread_end_time(self.thread, now);
        self.profile.set_process_end_time(self.process, now);
        serde_json::to_writer(output, &self.profile)?;
        Ok(())
    }
}
