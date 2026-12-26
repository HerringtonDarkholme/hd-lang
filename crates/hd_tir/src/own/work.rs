//! Counts the steps of this module's walks, for the tests that hold their
//! cost to the body's length.

/// Counts `amount` steps.
#[inline]
pub(super) fn charge(amount: usize) {
    #[cfg(test)]
    COUNT.with(|count| count.set(count.get() + amount));
    #[cfg(not(test))]
    let _ = amount;
}

#[cfg(test)]
thread_local! {
    static COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What `run` gives, and the steps it took.
#[cfg(test)]
pub(super) fn measure<T>(run: impl FnOnce() -> T) -> (T, usize) {
    let before = COUNT.with(std::cell::Cell::get);
    let result = run();
    (result, COUNT.with(std::cell::Cell::get) - before)
}
