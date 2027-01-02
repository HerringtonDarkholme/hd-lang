//! The child processes that a native program starts itself (`lib/std/process.hd`).
//! The program waits for them and reaps them. Two things need the host, which
//! outlives the program's code: an unhandled Ctrl-C kills their groups
//! (`hd_run::groups`, `cli.cancel.kill`), and so does the program's end, a
//! panic included (`std-process.child.panic`).

use hd_base::HashMap;

/// The groups that run, each by the process that leads it.
///
/// cost: one table entry for each, and a slot of `hd_run::groups`.
#[derive(Default)]
pub(crate) struct Children(HashMap<i32, hd_run::groups::Lease>);

impl Children {
    /// Takes note that `process`, which leads a group, has started.
    ///
    /// # Errors
    /// The signal actions failing to install.
    pub(crate) fn started(&mut self, process: i32) -> Result<(), String> {
        let lease = hd_run::groups::register(process)?;
        self.0.insert(process, lease);
        Ok(())
    }

    /// Takes note that the program has reaped `process`: its number may be
    /// another's from now on.
    pub(crate) fn ended(&mut self, process: i32) {
        self.0.remove(&process);
    }
}

impl Drop for Children {
    /// Kills what the program left, and reaps it on a thread of its own, since
    /// a killed process may take its time.
    fn drop(&mut self) {
        let left: Vec<_> = self
            .0
            .drain()
            .filter_map(|(process, lease)| {
                let process = rustix::process::Pid::from_raw(process)?;
                let _ = rustix::process::kill_process_group(process, rustix::process::Signal::KILL);
                Some((process, lease))
            })
            .collect();
        if left.is_empty() {
            return;
        }
        // Where no thread starts, the system reaps them when this process ends.
        let reaper = std::thread::Builder::new().name("hd-reap".into());
        // cost: one thread for a program that leaves children.
        let _ = reaper.spawn(move || {
            for (process, lease) in left {
                let _ =
                    rustix::process::waitpid(Some(process), rustix::process::WaitOptions::empty());
                drop(lease);
            }
        });
    }
}
