// closures: 650k items, 50 rounds of map/filter/fold through closures.
//
// Ported from main.hd: the same iterator chain, with each closure capturing
// the round number as main.hd's does.

const N: i32 = 650_000;

fn main() {
    let items: Vec<i32> = (0..N).map(|i| (i * 31 + 7) % 100_003).collect();
    let mut total = 0;
    for round in 0..50 {
        let r = round;
        let acc = items
            .iter()
            .map(|x| x * 3 + r)
            .filter(|y| y % 2 == 0)
            .fold(0, |a, y| (a + y) % 1_000_003);
        total = (total + acc) % 1_000_003;
    }
    println!("{total}");
}
