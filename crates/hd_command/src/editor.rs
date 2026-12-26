//! The editor's stage (`selfhost/src/lsp`), an hd program that this `hd` runs:
//! the language server for `hd lsp` (`crate::lsp_cmd`), and the rules of the
//! REPL (`crate::repl`). This is the side that gives it its jobs and answers
//! what a job asks (`selfhost/src/lsp/job.hd`).

use std::io::Write;

use hd_base::HashMap;
use hd_driver::diagnostics::Diag;
use hd_driver::ide::{Answered, Ask, Query, analyze};
use hd_driver::{Host, Packages, Reuse};
use hd_stages::fields::{Answer, Job};

use crate::stage_jobs::Jobs;

/// The stage, whose one instance takes every job of a session.
pub(crate) struct Stage(Jobs);

impl Default for Stage {
    fn default() -> Self {
        Stage(Jobs::new("editor's stage", crate::selfhost::start_editor))
    }
}

/// Answers a question of the stage: its kind, and its other fields.
pub(crate) type Serve<'a> = dyn FnMut(&str, &mut Answer<'_>) -> Result<Vec<u8>, String> + 'a;

impl Stage {
    /// The answer to `job`, during which `serve` answers what it asks.
    pub(crate) fn run(&mut self, job: Vec<u8>, serve: &mut Serve<'_>) -> Result<Vec<u8>, String> {
        let mut wrong = None;
        let answered = self.0.serve(job, &mut |asked| {
            let mut fields = Answer::new(asked.as_bytes());
            let reply = fields.text().and_then(|kind| serve(kind, &mut fields));
            // An empty reply lacks the fields the stage reads, so it ends.
            reply.unwrap_or_else(|why| {
                wrong.get_or_insert(why);
                Vec::new()
            })
        });
        match (wrong, answered) {
            (Some(why), _) => Err(self.0.failed(&why)),
            (None, answered) => {
                let [answer, ..] = answered?;
                answer.ok_or_else(|| self.0.failed("it gave no answer"))
            }
        }
    }
}

/// A reply, as `write` writes it.
pub(crate) fn reply(write: impl FnOnce(&mut Job)) -> Vec<u8> {
    let mut reply = Job::default();
    write(&mut reply);
    reply.finish()
}

/// A value, or why there is none.
pub(crate) fn outcome<T>(value: Result<T, String>, write: impl FnOnce(&mut Job, T)) -> Vec<u8> {
    reply(|reply| match value {
        Ok(value) => {
            reply.maybe(None);
            write(reply, value);
        }
        Err(why) => reply.maybe(Some(&why)),
    })
}

/// A question about a name, by the word the stage has for it.
pub(crate) fn ask_of(name: &str) -> Result<Ask, String> {
    match name {
        "refers" => Ok(Ask::Refers),
        "uses" => Ok(Ask::Uses),
        "complete" => Ok(Ask::Complete),
        _ => Err(format!("no question `{name}`")),
    }
}

/// One loaded project, as a host gives it for one run.
pub(crate) struct Project<'a> {
    pub(crate) host: Host<'a>,
    /// The root package's name.
    pub(crate) package: &'a str,
    /// The packages around the root, as `hd check` passes them.
    pub(crate) packages: Packages<'a>,
    /// What loading found, such as a manifest's errors. An error among them
    /// stops the run, as it stops `hd check`.
    pub(crate) problems: &'a [Diag],
}

/// Where the server's projects are. A project has a key, which the stage
/// gives back unread.
pub(crate) trait Projects {
    /// The project that holds the file at `path`, an absolute path, and the
    /// file as the project lists it; `None` when it can load none.
    fn locate(&self, path: &str) -> Option<(String, String)>;
    /// Loads project `root` as it is now and runs `run` over it, or over why
    /// it cannot load.
    fn load(&self, root: &str, run: &mut dyn FnMut(Result<Project<'_>, String>));
    /// The absolute path of `file` as the project loaded last lists it;
    /// `None` for one that has none.
    fn path_of(&self, file: &str) -> Option<String>;
}

/// The language server over `projects`, writing to `out`.
pub(crate) struct Server<P, W> {
    stage: Stage,
    client: Client<P, W>,
}

struct Client<P, W> {
    projects: P,
    out: W,
    /// Whether the client reads no more.
    gone: bool,
    /// What the runs of each project with an open document decoded, for its
    /// next run.
    reuse: HashMap<String, Reuse>,
    /// The last completion's run, and the last other one, each with its
    /// project.
    completed: Option<(String, Answered)>,
    refers: Option<(String, Answered)>,
}

impl<P: Projects, W: Write> Server<P, W> {
    pub(crate) fn new(projects: P, out: W) -> Self {
        Server {
            stage: Stage::default(),
            client: Client {
                projects,
                out,
                gone: false,
                reuse: HashMap::default(),
                completed: None,
                refers: None,
            },
        }
    }

    /// Takes bytes of the client's, none at their end: the exit status once
    /// the server ends (`cli.lsp.lifecycle.exit`).
    ///
    /// # Errors
    /// The stage failed.
    pub(crate) fn take(&mut self, bytes: &[u8]) -> Result<Option<u8>, String> {
        let mut job = Job::new(if bytes.is_empty() { "end" } else { "bytes" });
        if !bytes.is_empty() {
            job.bytes(bytes);
        }
        let client = &mut self.client;
        let answer =
            (self.stage).run(job.finish(), &mut |kind, asked| client.answer(kind, asked))?;
        let mut answer = Answer::new(&answer);
        if bytes.is_empty() {
            return answer.number().map(Some);
        }
        let status = answer.list(Answer::number)?.pop();
        // A client that reads no answer sends no `shutdown` either.
        Ok(status.or(self.client.gone.then_some(1)))
    }
}

impl<P: Projects, W: Write> Client<P, W> {
    fn answer(&mut self, kind: &str, asked: &mut Answer<'_>) -> Result<Vec<u8>, String> {
        Ok(match kind {
            "version" => reply(|r| r.text(crate::disk::TOOLCHAIN)),
            "write" => {
                let bytes = asked.bytes()?;
                self.gone |= self.out.write_all(bytes).is_err() || self.out.flush().is_err();
                Vec::new()
            }
            "locate" => {
                let found: Vec<_> = self.projects.locate(asked.text()?).into_iter().collect();
                reply(|r| r.pairs(&found))
            }
            "analyze" => {
                let root = asked.text()?;
                let query = Query {
                    ask: ask_of(asked.text()?)?,
                    file: asked.text()?.to_owned(),
                    offset: asked.number()?,
                };
                let open = asked.list(|a| Ok((a.text()?, a.text()?)))?;
                outcome(self.analyze(root, &query, &open), Job::bytes)
            }
            "source" => {
                let (root, run) = (asked.text()?, asked.text()?);
                let ran = match ask_of(run)? {
                    Ask::Complete => &self.completed,
                    _ => &self.refers,
                };
                let ran = ran.as_ref().filter(|(of, _)| of == root);
                let module = asked.text()?;
                let found = ran.and_then(|(_, ran)| ran.file(module));
                reply(|r| {
                    r.list(found, |r, (file, text)| {
                        r.text(file);
                        r.maybe(self.projects.path_of(file).as_deref());
                        r.text(text);
                    });
                })
            }
            "close" => {
                let root = asked.text()?;
                self.reuse.remove(root);
                self.completed.take_if(|(of, _)| of == root);
                self.refers.take_if(|(of, _)| of == root);
                Vec::new()
            }
            _ => return Err(format!("no answer to `{kind}`")),
        })
    }

    /// The front stage's answer to `query` about project `root`, with the
    /// texts of its open documents; or why the project does not load.
    fn analyze(
        &mut self,
        root: &str,
        query: &Query,
        open: &[(&str, &str)],
    ) -> Result<&[u8], String> {
        let complete = query.ask == Ask::Complete;
        let reuse = self.reuse.entry(root.to_owned()).or_default();
        let mut ran = Err("the project was not loaded".to_owned());
        self.projects.load(root, &mut |project| {
            ran = project.and_then(|project| {
                if let Some(d) = project.problems.iter().find(|d| d.is_error()) {
                    return Err(match &d.file {
                        Some(file) => format!("{file}: {}", d.message),
                        None => d.message.clone(),
                    });
                }
                let packages = Packages {
                    reuse: Some(reuse),
                    ..project.packages
                };
                let query = query.clone();
                Ok(analyze(
                    &project.host,
                    project.package,
                    packages,
                    open,
                    query,
                ))
            });
        });
        let kept = if complete {
            &mut self.completed
        } else {
            &mut self.refers
        };
        Ok(&kept.insert((root.to_owned(), ran?)).1.answer)
    }
}

#[cfg(all(test, feature = "wasmtime"))]
#[path = "editor_tests.rs"]
mod tests;
