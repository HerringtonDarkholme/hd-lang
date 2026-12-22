# Module `std.archive`

Archive formats: tar streams and zip files.

`tar` reads and writes tar streams in order, which suits `.tar` and, with
`std.compress`, `.tar.gz`. `zip` reads a zip file through its central
directory, so any entry can be read in any order, and writes one entry at a
time. Both unpack under a destination directory and refuse a name that would
land outside it, so a hostile archive cannot overwrite your files. Reading
checks sizes and checksums, and zip rejects entries that overlap.

Use `tar.Archive` to read a tar stream and `zip.Archive` to read a zip; use
`Builder` and `Writer` to create them.

## Examples

```hd
use std.archive.tar.{Builder, Header}
use std.io.Cursor

fn size_of_packed!() -> usize:
    let mut builder = Builder::new(Cursor::new([]))
    let mut body = Cursor::new("data".to_utf8())
    builder.append!(Header::new("a.txt", .File, 4), &mut body).unwrap()
    builder.finish!().unwrap().into_inner().len()

assert_equal(size_of_packed!() % 512, 0)
```

## Modules

- `std.archive.tar`: Tar streams, read and written in order.
- `std.archive.zip`: Zip archives, read through their central directory and written one entry at a time.
