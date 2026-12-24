//! `hd help`, `hd --help`, `hd help COMMAND` and `hd COMMAND --help`
//! (`cli.command.help`, `cli.command.help.command`): the command list of
//! the Commands table, and each command's usage line and flags.

use std::fmt::Write as _;

/// One command's help.
struct Command {
    name: &'static str,
    /// Its line in the command list.
    summary: &'static str,
    usage: &'static str,
    about: &'static [&'static str],
    flags: &'static [(&'static str, &'static str)],
}

const RELEASE: (&str, &str) = (
    "--release",
    "build for release: integer overflow wraps instead of panicking",
);
/// `hd test --release` keeps the test profile (`cli.profile.test.release`).
const TEST_RELEASE: (&str, &str) = (
    "--release",
    "select the optimizing pipeline; integer overflow still panics",
);
const PACKAGE: (&str, &str) = (
    "-p, --package NAME",
    "act on the workspace member NAME only; may be repeated",
);
const CAP: (&str, &str) = (
    "--cap NAME=VALUE",
    "grant the capability NAME: true, false, or a comma-separated list, as in Http=api.example.com",
);
const TIME_LIMIT: (&str, &str) = (
    "--time-limit DURATION",
    "limit how long the program runs, as 30s; past it the program panics",
);
const DURABLE: (&str, &str) = (
    "--durable",
    "run on wasmtime as a durable run, which hd resume continues after Ctrl-C, its time limit or a crash",
);
const SAMPLING: (&str, &str) = (
    "--profile[=FILE]",
    "record Wasmtime guest samples as Firefox profiler JSON; default profile.json",
);
const ENGINE: (&str, &str) = (
    "--engine NAME",
    "run on the engine NAME; the default is HD_ENGINE, else the implementation's own",
);
const TARGET: (&str, &str) = (
    "--target NAME",
    "build for the Wasm target NAME, wasm32 or wasm64; the default is [build] target, else wasm32",
);
const FORMAT: (&str, &str) = (
    "--format FORMAT",
    "print diagnostics as text (the default) or as JSON lines",
);
const JOBS: (&str, &str) = (
    "--jobs N",
    "use N threads; the default is HD_JOBS, else the cores, at most 8",
);

/// The commands of the Commands table, in its order.
const COMMANDS: &[Command] = &[
    Command {
        name: "FILE",
        summary: "run FILE as a single-file program, which may use only std",
        usage: "hd [--release] [--engine NAME] [--target NAME] [--durable] [--profile[=FILE]] [--cap NAME=VALUE] [--time-limit DURATION] FILE [-- ARGS]",
        about: &[
            "Run FILE as a single-file program. Outside a package it may use only std;",
            "words after -- are the program's arguments.",
        ],
        flags: &[
            RELEASE, ENGINE, TARGET, DURABLE, SAMPLING, CAP, TIME_LIMIT, FORMAT, JOBS,
        ],
    },
    Command {
        name: "FILE.wasm",
        summary: "run a module that hd build wrote",
        usage: "hd [--engine NAME] [--profile[=FILE]] [--cap NAME=VALUE] [--time-limit DURATION] FILE.wasm [-- ARGS]",
        about: &[
            "Run a module that hd build wrote. Package host providers also need the app manifest above the module.",
            "The module records its optimization level; older modules use dev. --release is not accepted for this form.",
        ],
        flags: &[ENGINE, SAMPLING, CAP, TIME_LIMIT],
    },
    Command {
        name: "FILE.cwasm",
        summary: "run a native release artifact that hd build wrote",
        usage: "hd [--engine wasmtime] [--profile[=FILE]] [--cap NAME=VALUE] [--time-limit DURATION] FILE.cwasm [-- ARGS]",
        about: &[
            "Run a native release artifact with Wasmtime, without translating Wasm.",
            "Rebuild incompatible artifacts with hd build --release; use --format wasm for portable output.",
            "--release is not accepted for an already built artifact.",
        ],
        flags: &[ENGINE, SAMPLING, CAP, TIME_LIMIT],
    },
    Command {
        name: "--repl",
        summary: "run a REPL session whose inputs are the lines of FILE",
        usage: "hd --repl [--engine NAME] FILE",
        about: &[
            "Run a REPL session whose inputs are the lines of FILE, as a user would type them.",
            "The transcript goes to standard output: each input line after its prompt,",
            "then what the input writes. The session ends at the end of FILE or at :quit.",
        ],
        flags: &[ENGINE],
    },
    Command {
        name: "build",
        summary: "build the package's executables, or the module of one FILE in the package",
        usage: "hd build [--release] [--engine NAME] [--target NAME] [--format wasm] [-p NAME] [FILE]",
        about: &[
            "Build each executable NAME of the package to build/debug/NAME.wasm, or to",
            "build/release/ with --release. With FILE, a file of the package, build its module",
            "to build/debug/files/STEM.wasm, or to build/release/files/ with --release.",
            "Release Wasmtime builds use .cwasm; --format wasm requests portable output.",
            "Dev and Node builds use .wasm. A package without an executable is only checked.",
            "Outside a package, hd build is an error.",
        ],
        flags: &[
            RELEASE,
            ENGINE,
            TARGET,
            PACKAGE,
            FORMAT,
            JOBS,
            (
                "--format wasm",
                "write portable Wasm, including for release Wasmtime builds",
            ),
        ],
    },
    Command {
        name: "run",
        summary: "run the package's executable, or the executable or task named NAME",
        usage: "hd run [--release] [--engine NAME] [--target NAME] [--durable] [--profile[=FILE]] [-p NAME] [--cap NAME=VALUE] [NAME] [-- ARGS]",
        about: &[
            "Run the package's executable, or the executable or task named NAME.",
            "",
            "The package is the one whose hd.toml is nearest above the current directory; at a workspace root, every member.",
            "Without NAME, the package must have exactly one executable: src/main.hd, or",
            "one [[executable]] table of hd.toml. Words after -- are the program's arguments.",
        ],
        flags: &[
            RELEASE, ENGINE, TARGET, DURABLE, SAMPLING, PACKAGE, CAP, TIME_LIMIT, FORMAT, JOBS,
        ],
    },
    Command {
        name: "resume",
        summary: "continue a stopped durable run, or list or cancel the runs",
        usage: "hd resume [ID] [--time-limit DURATION] | hd resume --list | hd resume --cancel ID",
        about: &[
            "Continue the durable run ID, or the stopped one that started last, under .hd/runs",
            "of the package, or of the current directory outside one. The run replays what it",
            "already did without repeating it, then goes on, and hd resume exits with its status.",
            "It keeps the program, arguments, grants and directory it started with; only",
            "--time-limit may change. A run that cannot resume is refused with status 1.",
        ],
        flags: &[
            TIME_LIMIT,
            FORMAT,
            (
                "--list",
                "list the runs: id, program, start, status and rows",
            ),
            (
                "--cancel ID",
                "end the stopped run ID without running its cleanup",
            ),
        ],
    },
    Command {
        name: "test",
        summary: "run the test cases of the package, or of FILE",
        usage: "hd test [--release] [--engine NAME] [--target NAME] [-p NAME] [--filter PATTERN] [--seed N] [--shrink-fresh] [--durable] [--affected] [--update] [FILE]",
        about: &[
            "Run the test cases of the package, or of FILE's module. Test builds are",
            "always checked; --release only selects the optimizing pipeline.",
        ],
        flags: &[
            TEST_RELEASE,
            ENGINE,
            TARGET,
            PACKAGE,
            (
                "--filter PATTERN",
                "run only the cases whose name contains PATTERN",
            ),
            ("--seed N", "give every property test the base seed N"),
            (
                "--shrink-fresh",
                "run every shrink attempt in a fresh instance",
            ),
            (
                "--durable",
                "run each step in its own instance, as a durable run does; needs wasmtime",
            ),
            (
                "--affected",
                "run only the test programs whose fingerprint changed since they last passed",
            ),
            ("--update", "rewrite each failing snapshot's expected text"),
            CAP,
            TIME_LIMIT,
            FORMAT,
            JOBS,
        ],
    },
    Command {
        name: "check",
        summary: "type-check the package, or FILE, without running it",
        usage: "hd check [--target NAME] [-p NAME] [--tests | --all] [--fix] [--max-errors N] [--summary] [FILE]",
        about: &[
            "Check the package's library and executables, or FILE's module and the modules",
            "it uses, without building or running anything.",
        ],
        flags: &[
            TARGET,
            PACKAGE,
            (
                "--tests",
                "also check the test code: tests: blocks, test modules, integration tests",
            ),
            ("--all", "also check the test code and the tasks"),
            (
                "--fix",
                "apply safe checker fix-its to the whole package and report what remains",
            ),
            (
                "--max-errors N",
                "stop printing diagnostics after the Nth error",
            ),
            (
                "--summary",
                "print one line per severity, file and code instead of each diagnostic",
            ),
            FORMAT,
            JOBS,
        ],
    },
    Command {
        name: "lint",
        summary: "report optional advice; --fix applies behavior-preserving edits",
        usage: "hd lint [-p NAME] [--tests | --all] [--allow CODE] [--warn CODE] [--deny CODE] [--fix] [FILE]",
        about: &[
            "Check prerequisites, then report selected lint findings. unbound-disposable defaults",
            "to error; unsigned-comparison-always defaults to warning.",
        ],
        flags: &[
            PACKAGE,
            ("--tests", "also inspect test code"),
            ("--all", "also inspect test code and tasks"),
            ("--allow CODE", "suppress the named lint"),
            ("--warn CODE", "report the named lint as a warning"),
            ("--deny CODE", "report the named lint as an error"),
            (
                "--fix",
                "apply behavior-preserving lint fixes to the whole package and report what remains",
            ),
            (
                "--max-errors N",
                "stop printing diagnostics after the Nth error",
            ),
            ("--summary", "print counts per file and diagnostic code"),
            FORMAT,
            JOBS,
        ],
    },
    Command {
        name: "doc",
        summary: "write the package's documentation, or print one item's",
        usage: "hd doc [--std | --private] [--out DIR] [--site-nav FILE] [--open] [--all] [NAME]",
        about: &[
            "Write the package's documentation as HTML and Markdown under build/doc, or",
            "with NAME list one level or print a member. Try hd doc std.",
        ],
        flags: &[
            (
                "--std",
                "document the standard library, cached per hd version",
            ),
            ("--all", "print complete documentation for a module or type"),
            ("--private", "also document the private items and members"),
            ("--out DIR", "write the documentation to DIR"),
            (
                "--site-nav FILE",
                "start each page's top bar with the HTML in FILE",
            ),
            ("--open", "open the entry page after writing it"),
            FORMAT,
        ],
    },
    Command {
        name: "new",
        summary: "create a package in PATH, or in the current directory",
        usage: "hd new [--app | --lib | -t TEMPLATE[@QUERY]] [--pages] [--vcs none] [PATH]",
        about: &[
            "Create an application or a library package in PATH, or in the current directory.",
            "With --template, copy the files of the package TEMPLATE names instead, and name it after PATH.",
            "TEMPLATE is OWNER/REPO[/DIR] on github.com, a host path, or a repository URL; QUERY is as in hd add, and none means the newest release.",
        ],
        flags: &[
            (
                "--app",
                "create an application, whose src/main.hd prints hello, world",
            ),
            (
                "--lib",
                "create a library, whose src/lib.hd declares one sample function",
            ),
            (
                "--pages",
                "also write a workflow that publishes the documentation to GitHub Pages",
            ),
            (
                "-t, --template TEMPLATE[@QUERY]",
                "copy a template package's files; its code never runs",
            ),
            ("--vcs none", "run no git init and write no .gitignore"),
        ],
    },
    Command {
        name: "add",
        summary: "require each TARGET, fetch it, and record its hash",
        usage: "hd add [--dev] [--name NAME] TARGET[@QUERY]...",
        about: &[
            "Require each TARGET in [dependencies] under its package's name, fetch it, and record its hash in hd.sum.",
            "TARGET is OWNER/REPO[/DIR] on github.com, a host path, a repository URL, or a path that starts with ./ or ../.",
            "QUERY is a version (2.1.0), a partial one (2 or 2.1), latest, a branch, or a commit; none means the newest release.",
        ],
        flags: &[
            ("--dev", "set them in [dev-dependencies] instead"),
            ("--name NAME", "use the key NAME for the one TARGET"),
            FORMAT,
        ],
    },
    Command {
        name: "update",
        summary: "move dependencies to the newest release on their compatibility line",
        usage: "hd update [NAME[@QUERY]]",
        about: &[
            "Move every dependency, or NAME, to the newest release on its compatibility line.",
            "NAME@QUERY sets NAME to the version QUERY selects, as hd add's queries do.",
        ],
        flags: &[FORMAT],
    },
    Command {
        name: "remove",
        summary: "delete the dependency NAME and its hd.sum entries",
        usage: "hd remove NAME",
        about: &["Delete the requirement NAME from hd.toml, and tidy hd.sum."],
        flags: &[FORMAT],
    },
    Command {
        name: "fetch",
        summary: "fetch every selected dependency version the cache lacks, as CI does",
        usage: "hd fetch",
        about: &["Fetch every selected version the cache lacks, and record missing hashes."],
        flags: &[FORMAT],
    },
    Command {
        name: "release",
        summary: "tag the package version locally, without building or publishing",
        usage: "hd release VERSION",
        about: &[
            "Create the package's version tag at HEAD, prefixed by its repository subdirectory.",
            "No native checksum check, build, download, upload or push is performed.",
        ],
        flags: &[FORMAT],
    },
    Command {
        name: "install",
        summary: "install a package's executables as commands on PATH",
        usage: "hd install [--root DIR] [--engine NAME] [--target NAME] [--format wasm] [--deny CAP]... SOURCE | hd install [--root DIR] --list",
        about: &[
            "Build each executable for release and install a launcher using hd from PATH.",
            "Wasmtime uses .cwasm; Node or --format wasm uses portable .wasm.",
            "SOURCE uses hd add's path, git and version-query syntax; repeating it updates the same source.",
            "Use ~/.hd/bin, or --root then HD_INSTALL_ROOT. Print PATH guidance without editing shell files.",
        ],
        flags: &[
            ENGINE,
            TARGET,
            (
                "--format wasm",
                "install portable Wasm instead of a native artifact",
            ),
            ("--root DIR", "override the installation root"),
            (
                "--deny CAP",
                "refuse this install if the manifest grants CAP; repeatable and not stored",
            ),
            (
                "--list",
                "list each installed executable, source and revision",
            ),
        ],
    },
    Command {
        name: "uninstall",
        summary: "remove one installed executable",
        usage: "hd uninstall [--root DIR] NAME",
        about: &[
            "Remove the managed launcher and its unreferenced payload; refuse modified launchers.",
        ],
        flags: &[("--root DIR", "override the installation root")],
    },
    Command {
        name: "clean",
        summary: "remove the package's build directory, or with --cache the dependency cache",
        usage: "hd clean [--cache]",
        about: &["Remove the package's build directory, or every fetched dependency version."],
        flags: &[(
            "--cache",
            "remove the fetched versions from the cache instead",
        )],
    },
    Command {
        name: "fmt",
        summary: "format the selected packages' source files, or FILEs",
        usage: "hd fmt [--check] [FILE...]",
        about: &["Format every .hd file of the selected packages in place, or each named FILE."],
        flags: &[
            (
                "--check",
                "write nothing; print each file that formatting would change",
            ),
            PACKAGE,
            JOBS,
        ],
    },
    Command {
        name: "lsp",
        summary: "run the language server over standard input and output",
        usage: "hd lsp [--stdio]",
        about: &[
            "Serve the Language Server Protocol over standard input and output, for",
            "an editor: hover, go-to-definition, completion and find-references over",
            "the open documents, saved or not.",
        ],
        flags: &[(
            "--stdio",
            "the transport, standard input and output; the only one",
        )],
    },
    Command {
        name: "cache gc",
        summary: "evict compiled entries down to the size cap",
        usage: "hd cache gc",
        about: &[
            "Evict the least recently used entries of the compiled cache down to its",
            "size cap, and print its size before and after. The cap is 10 GiB, or",
            "HD_CACHE_MAX_SIZE as a SIZE. Works anywhere; reads no manifest.",
        ],
        flags: &[],
    },
    Command {
        name: "--version",
        summary: "print the compiler version",
        usage: "hd --version",
        about: &["Print the compiler release version and exit."],
        flags: &[],
    },
    Command {
        name: "help",
        summary: "print the commands, or one command's flags",
        usage: "hd help [COMMAND]",
        about: &["Print the commands, or one command's usage and flags."],
        flags: &[],
    },
];

/// The command list (`cli.command.help`).
pub(crate) fn list() -> String {
    let width = COMMANDS.iter().map(|c| c.name.len()).max().unwrap_or(0) + 2;
    let mut out = String::from("usage: hd COMMAND [FLAGS] [ARGS]\n\ncommands:\n");
    let _ = writeln!(
        out,
        "  {:width$}open the REPL, or run standard input when it is not a terminal",
        "(none)"
    );
    for c in COMMANDS {
        let _ = writeln!(out, "  {:width$}{}", c.name, c.summary);
    }
    let _ = write!(
        out,
        "\nglobal flag:\n  {}  {}\n\nRun 'hd help COMMAND' for a command's flags.\n",
        FORMAT.0, FORMAT.1
    );
    out
}

/// One command's usage line and flags (`cli.command.help.command`), or
/// `None` for a word that names no command.
pub(crate) fn command(name: &str) -> Option<String> {
    let c = COMMANDS
        .iter()
        .find(|c| c.name == name || (name == "cache" && c.name == "cache gc"))?;
    let mut out = format!("usage: {}\n\n", c.usage);
    for line in c.about {
        let _ = writeln!(out, "{line}");
    }
    if !c.flags.is_empty() {
        let width = c.flags.iter().map(|(f, _)| f.len()).max().unwrap_or(0) + 2;
        out.push_str("\nflags:\n");
        for (flag, text) in c.flags {
            let _ = writeln!(out, "  {flag:width$}{text}");
        }
    }
    Some(out)
}
