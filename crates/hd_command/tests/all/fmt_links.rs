//! Formatting a package must leave its source links in place (#3175).
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::symlink;

use hd_testkit::Scratch;

use super::hd;

const INPUT: &str = include_str!("../../../../spec/conformance/cli/fmt-files/want/input.hd");
#[cfg(unix)]
const FORMATTED: &str = include_str!("../../../../spec/conformance/cli/fmt-files/want/value.hd");

fn package(name: &str) -> std::io::Result<Scratch> {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), name);
    fs::create_dir_all(root.join("pkg/src"))?;
    fs::write(root.join("pkg/hd.toml"), "[package]\nname = \"example\"\n")?;
    fs::create_dir(root.join("shared"))?;
    Ok(root)
}

#[cfg(unix)]
#[test]
fn format_through_a_file_or_directory_link_outside_the_package() -> std::io::Result<()> {
    let root = package("fmt-links")?;
    let pkg = root.join("pkg");
    let file = pkg.join("src/lib.hd");
    let dir = pkg.join("src/sub");
    let target = root.join("shared/lib.hd");
    fs::create_dir(root.join("shared/sub"))?;
    let nested = root.join("shared/sub/other.hd");
    fs::write(&target, INPUT)?;
    fs::write(&nested, INPUT)?;
    symlink("../../shared/lib.hd", &file)?;
    symlink("../../shared/sub", &dir)?;

    let check = hd(&pkg, &["fmt", "--check"]);
    assert_eq!(check.status.code(), Some(1), "{check:?}");
    assert_eq!(
        String::from_utf8_lossy(&check.stdout),
        format!(
            "{}\n{}\n",
            hd_run::canonicalize(&target)?.display(),
            hd_run::canonicalize(&nested)?.display()
        )
    );
    assert_eq!(fs::read_to_string(&target)?, INPUT);
    assert_eq!(fs::read_to_string(&nested)?, INPUT);
    let result = hd(&pkg, &["fmt"]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        fs::read_link(&file)?,
        std::path::Path::new("../../shared/lib.hd")
    );
    assert_eq!(
        fs::read_link(&dir)?,
        std::path::Path::new("../../shared/sub")
    );
    assert_eq!(fs::read_to_string(&target)?, FORMATTED);
    assert_eq!(fs::read_to_string(&nested)?, FORMATTED);
    assert!(hd(&pkg, &["fmt", "--check"]).status.success());

    fs::write(&target, INPUT)?;
    assert!(hd(&pkg, &["fmt", "src/lib.hd"]).status.success());
    assert!(file.is_symlink());
    assert_eq!(fs::read_to_string(&target)?, FORMATTED);
    Ok(())
}

#[cfg(unix)]
#[test]
fn dangling_source_links_are_errors_in_package_and_file_mode() -> std::io::Result<()> {
    let root = package("fmt-dangling")?;
    let pkg = root.join("pkg");
    let link = pkg.join("src/gone.hd");
    symlink("../../shared/gone.hd", &link)?;
    for args in [&["fmt"][..], &["fmt", "--check"], &["fmt", "src/gone.hd"]] {
        let output = hd(&pkg, args);
        assert_eq!(output.status.code(), Some(101), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("gone.hd"));
        assert!(link.is_symlink());
        assert!(!root.join("shared/gone.hd").exists());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_staging_collision_keeps_the_link_and_both_files() -> std::io::Result<()> {
    let root = package("fmt-collision")?;
    let pkg = root.join("pkg");
    let link = pkg.join("src/lib.hd");
    let target = root.join("shared/source");
    let neighbor = root.join("shared/source.fmt-tmp");
    fs::write(&target, INPUT)?;
    fs::write(&neighbor, "keep")?;
    symlink("../../shared/source", &link)?;
    let result = hd(&pkg, &["fmt"]);
    assert_eq!(result.status.code(), Some(101), "{result:?}");
    assert!(link.is_symlink());
    assert_eq!(fs::read_to_string(&target)?, INPUT);
    assert_eq!(fs::read_to_string(&neighbor)?, "keep");
    Ok(())
}

#[test]
fn check_keeps_the_spelling_of_a_plain_relative_file() -> std::io::Result<()> {
    let root = package("fmt-relative")?;
    let pkg = root.join("pkg");
    let path = pkg.join("src/lib.hd");
    fs::write(&path, INPUT)?;
    let check = hd(&pkg, &["fmt", "--check", "src/lib.hd"]);
    assert_eq!(check.status.code(), Some(1), "{check:?}");
    assert_eq!(check.stdout, b"src/lib.hd\n");
    assert_eq!(fs::read_to_string(path)?, INPUT);
    Ok(())
}
