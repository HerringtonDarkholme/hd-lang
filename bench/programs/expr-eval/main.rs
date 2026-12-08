// Parse and evaluate arithmetic: recursive enum trees, match, and Result
// propagation.
//
// Ported from main.hd: the same recursive-descent parser over a `Vec<char>`,
// boxed `Expr` nodes, and `?` on every step. An error is a static string,
// as main.hd's are string literals.

enum Expr {
    Number(i64),
    Binary(char, Box<Expr>, Box<Expr>),
}

struct Parser {
    chars: Vec<char>,
    at: usize,
}

impl Parser {
    fn whitespace(&mut self) {
        while self.at < self.chars.len() && self.chars[self.at].is_whitespace() {
            self.at += 1;
        }
    }

    fn atom(&mut self) -> Result<Box<Expr>, &'static str> {
        self.whitespace();
        if self.at == self.chars.len() {
            return Err("expected a value");
        }
        let c = self.chars[self.at];
        if c == '(' {
            self.at += 1;
            let value = self.expression()?;
            self.whitespace();
            if self.at == self.chars.len() || self.chars[self.at] != ')' {
                return Err("expected a closing parenthesis");
            }
            self.at += 1;
            return Ok(value);
        }
        if c == '-' {
            self.at += 1;
            return Ok(Box::new(Expr::Binary(
                '-',
                Box::new(Expr::Number(0)),
                self.atom()?,
            )));
        }
        if !c.is_ascii_digit() {
            return Err("expected a number");
        }
        let mut value: i64 = 0;
        while self.at < self.chars.len() && self.chars[self.at].is_ascii_digit() {
            value = value * 10 + self.chars[self.at].to_digit(10).expect("ASCII digit") as i64;
            self.at += 1;
        }
        Ok(Box::new(Expr::Number(value)))
    }

    fn term(&mut self) -> Result<Box<Expr>, &'static str> {
        let mut left = self.atom()?;
        loop {
            self.whitespace();
            if self.at == self.chars.len() {
                break;
            }
            let op = self.chars[self.at];
            if op != '*' && op != '/' {
                break;
            }
            self.at += 1;
            let right = self.atom()?;
            left = Box::new(Expr::Binary(op, left, right));
        }
        Ok(left)
    }

    fn expression(&mut self) -> Result<Box<Expr>, &'static str> {
        let mut left = self.term()?;
        loop {
            self.whitespace();
            if self.at == self.chars.len() {
                break;
            }
            let op = self.chars[self.at];
            if op != '+' && op != '-' {
                break;
            }
            self.at += 1;
            let right = self.term()?;
            left = Box::new(Expr::Binary(op, left, right));
        }
        Ok(left)
    }
}

fn parse(text: &str) -> Result<Box<Expr>, &'static str> {
    let mut parser = Parser {
        chars: text.chars().collect(),
        at: 0,
    };
    let root = parser.expression()?;
    parser.whitespace();
    if parser.at != parser.chars.len() {
        return Err("unexpected trailing input");
    }
    Ok(root)
}

fn evaluate(node: &Expr) -> Result<i64, &'static str> {
    match node {
        Expr::Number(value) => Ok(*value),
        Expr::Binary(op, left, right) => {
            let a = evaluate(left)?;
            let b = evaluate(right)?;
            match op {
                '+' => Ok(a + b),
                '-' => Ok(a - b),
                '*' => Ok(a * b),
                '/' => {
                    if b == 0 {
                        Err("division by zero")
                    } else {
                        Ok(a / b)
                    }
                }
                _ => Err("unknown operator"),
            }
        }
    }
}

fn main() {
    let inputs = [
        "(12 + 7) * (31 - 4) / 3",
        "91 - (8 * 7) + 6 * (5 + 4)",
        "-(17 + 9) * 3 + 400 / 8",
        "3 * (2 + (11 - 4) * 5) - 18",
        "100 / (3 - 3)",
        "7 + (2 * 9",
    ];
    let mut total: i64 = 0;
    let mut errors: usize = 0;
    for round in 0..252000 {
        let text = if round % 1000 == 0 {
            inputs[5]
        } else if round % 1000 == 1 {
            inputs[4]
        } else {
            inputs[round % 4]
        };
        match parse(text) {
            Ok(tree) => {
                for _ in 0..16 {
                    match evaluate(&tree) {
                        Ok(value) => total += value,
                        Err(_) => errors += 1,
                    }
                }
            }
            Err(_) => errors += 1,
        }
    }
    println!("{total} {errors}");
}
