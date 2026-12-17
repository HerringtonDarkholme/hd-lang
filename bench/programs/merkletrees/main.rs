// merkletrees in the Go/hd shape: a trait object per node, Leaf and Branch.
trait Node {
    fn cal_hash(&mut self);
    fn hash(&self) -> i64;
    fn check(&self) -> bool;
}

struct Leaf {
    value: i64,
    cached: Option<i64>,
}

impl Node for Leaf {
    fn cal_hash(&mut self) {
        if self.cached.is_none() {
            self.cached = Some(self.value);
        }
    }
    fn hash(&self) -> i64 {
        self.cached.unwrap_or(-1)
    }
    fn check(&self) -> bool {
        self.cached.is_some()
    }
}

struct Branch {
    left: Box<dyn Node>,
    right: Box<dyn Node>,
    cached: Option<i64>,
}

impl Node for Branch {
    fn cal_hash(&mut self) {
        if self.cached.is_none() {
            self.left.cal_hash();
            self.right.cal_hash();
            self.cached = Some(self.left.hash() + self.right.hash());
        }
    }
    fn hash(&self) -> i64 {
        self.cached.unwrap_or(-1)
    }
    fn check(&self) -> bool {
        self.cached.is_some() && self.left.check() && self.right.check()
    }
}

fn create(depth: i32) -> Box<dyn Node> {
    if depth > 0 {
        Box::new(Branch {
            left: create(depth - 1),
            right: create(depth - 1),
            cached: None,
        })
    } else {
        Box::new(Leaf {
            value: 1,
            cached: None,
        })
    }
}

const MIN_DEPTH: i32 = 4;

fn main() {
    let n = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    let max_depth = if MIN_DEPTH + 2 > n { MIN_DEPTH + 2 } else { n };
    {
        let depth = max_depth + 1;
        let mut stretch = create(depth);
        stretch.cal_hash();
        println!(
            "stretch tree of depth {}\t root hash: {} check: {}",
            depth,
            stretch.hash(),
            stretch.check()
        );
    }
    let mut long_lived = create(max_depth);
    let mut d = MIN_DEPTH;
    while d <= max_depth {
        let iterations = 1 << ((max_depth - d + MIN_DEPTH) as u32);
        let mut sum = 0;
        for _ in 0..iterations {
            let mut tree = create(d);
            tree.cal_hash();
            sum += tree.hash();
        }
        println!(
            "{}\t trees of depth {}\t root hash sum: {}",
            iterations, d, sum
        );
        d += 2;
    }
    long_lived.cal_hash();
    println!(
        "long lived tree of depth {}\t root hash: {} check: {}",
        max_depth,
        long_lived.hash(),
        long_lived.check()
    );
}
