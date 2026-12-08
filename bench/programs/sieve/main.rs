// sieve of Eratosthenes below 36M. Prints the prime count.
//
// Ported from main.hd: one `bool` per number, as main.hd's list of flags.

const N: usize = 36_000_000;

fn main() {
    let n = N;
    let mut flags = vec![true; n];
    flags[0] = false;
    flags[1] = false;
    let mut i = 2;
    while i * i < n {
        if flags[i] {
            let mut j = i * i;
            while j < n {
                flags[j] = false;
                j += i;
            }
        }
        i += 1;
    }
    let count = flags.iter().filter(|&&flag| flag).count();
    println!("{count}");
}
