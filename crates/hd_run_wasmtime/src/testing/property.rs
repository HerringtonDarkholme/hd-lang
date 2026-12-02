//! Bounded choice-stream shrinking; the plan of a property's cases is
//! the property engine's (`std.testing.engine`).

/// Shortlex over the keys, each an unsigned node key that the `i64`
/// exchange carries as its bit pattern.
fn simpler(a: &[i64], b: &[i64]) -> bool {
    a.len() < b.len()
        || (a.len() == b.len()
            && a.iter()
                .map(|k| k.cast_unsigned())
                .lt(b.iter().map(|k| k.cast_unsigned())))
}

pub enum Trial<T> {
    Candidate(T),
    NotFailed,
    /// Initialization/deadline failure before a replay began is not a new
    /// counterexample. Stop shrinking without replacing the recorded best.
    Unavailable,
}

/// Matches Node's deletion/zeroing/halving order. Only a failing replay
/// with an actually simpler recorded stream becomes the new best.
pub fn shrink<T>(
    mut best: T,
    budget: u32,
    draws: impl Fn(&T) -> &[i64],
    mut attempt: impl FnMut(&[i64]) -> Result<Trial<T>, String>,
) -> Result<T, String> {
    let mut left = budget;
    let mut try_stream = |stream: &[i64], best: &mut T, left: &mut u32| -> Result<bool, String> {
        if *left == 0 {
            return Ok(false);
        }
        *left -= 1;
        match attempt(stream)? {
            Trial::Candidate(got) if simpler(draws(&got), draws(best)) => {
                *best = got;
                return Ok(true);
            }
            Trial::Unavailable => *left = 0,
            Trial::Candidate(_) | Trial::NotFailed => {}
        }
        Ok(false)
    };
    let mut improved = true;
    while improved && left > 0 {
        improved = false;
        for width in [8, 4, 2, 1] {
            let mut index = 0;
            while index + width <= draws(&best).len() && left > 0 {
                let mut stream = draws(&best).to_vec();
                stream.drain(index..index + width);
                if try_stream(&stream, &mut best, &mut left)? {
                    improved = true;
                } else {
                    index += 1;
                }
            }
        }
        for width in [8, 4, 2, 1] {
            let mut index = 0;
            while index + width <= draws(&best).len() && left > 0 {
                let mut stream = draws(&best).to_vec();
                if stream[index..index + width].iter().any(|draw| *draw != 0) {
                    stream[index..index + width].fill(0);
                    if try_stream(&stream, &mut best, &mut left)? {
                        improved = true;
                    }
                }
                index += 1;
            }
        }
        // Moves each key toward 0 by bisection among the keys of its
        // parity, which keeps an integer key's sign (Hegel's zigzag index,
        // `core/choices.rs:144`), then tries the key just below it once.
        let mut index = 0;
        while index < draws(&best).len() && left > 0 {
            let mut low = 0u64;
            while left > 0 {
                let stream = draws(&best);
                let Some(value) = stream
                    .get(index)
                    .map(|value| value.cast_unsigned())
                    .filter(|value| *value > low)
                else {
                    break;
                };
                let mut middle = low + (value - low) / 2;
                middle += (middle ^ value) & 1;
                let last = middle >= value;
                if last {
                    middle = value - 1;
                }
                let mut stream = stream.to_vec();
                stream[index] = middle.cast_signed();
                if try_stream(&stream, &mut best, &mut left)? {
                    improved = true;
                } else if last {
                    break;
                } else {
                    low = middle + 1;
                }
            }
            index += 1;
        }
    }
    Ok(best)
}
