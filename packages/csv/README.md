# csv

Reads and writes CSV for [hd](https://herringtondarkholme.github.io/hd-lang/), as RFC 4180 describes it.

```hd
use dep.csv.{decode, encode}
use std.console.print
use std.encoding.{Deserialize, Serialize}

@derive(Serialize, Deserialize)
struct Order:
    id: u32
    customer: string
    discount: f64?

pub fn main() -> void $ Console:
    orders := decode::[Order]("id,customer,discount\n7,\"Lee, Ada\",0.5\n8,Bo,\n").unwrap()
    print(encode(orders.filter(fn(order): order.discount.is_none())).unwrap())
```

A row is a struct, whose fields the header row names, or a tuple or a list. `rows` and `Writer` take one
row at a time, and `records` gives the fields as plain text. An error names the line and the column.

Reading takes the files that other programs write: any line end, blank lines, a byte order mark and other
delimiters. It is strict where data could get lost: a quote that is never closed and a row of another
length are errors.
