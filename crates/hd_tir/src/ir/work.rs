//! A count of what a walk visits, for the tests that bound it.

/// Adds what a walk visited to the test that measures it.
#[inline]
pub(crate) fn charge(amount: usize) {
    #[cfg(test)]
    COUNT.with(|count| count.set(count.get().map(|n| n + amount)));
    #[cfg(not(test))]
    let _ = amount;
}

#[cfg(test)]
thread_local! {
    static COUNT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// What `run` gives, and the visits it charged.
#[cfg(test)]
pub(crate) fn measure<T>(run: impl FnOnce() -> T) -> (T, usize) {
    COUNT.set(Some(0));
    let out = run();
    (out, COUNT.take().unwrap_or(0))
}
