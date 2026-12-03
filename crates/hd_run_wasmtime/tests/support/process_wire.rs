//! Process fixtures use the generated ABI, so new Command fields cannot silently
//! leave a second wire layout behind in a test binary.
#![allow(dead_code)]

use hd_run_wasmtime::internals::{
    abi::{Command, ProcessError, ProcessOutput},
    codec,
};

pub fn command(program: &str) -> Command {
    Command {
        program: program.into(),
        args: vec![],
        env: vec![],
        env_cleared: false,
        current_dir: None,
        stdin: String::new(),
        stdin_bytes: None,
        input: None,
        stdout: None,
        stderr: None,
    }
}

pub fn output(program: &str, stdout: &str, stderr: &str, status: i32) -> Vec<u8> {
    encode_output(ProcessOutput {
        program: program.into(),
        stdout: stdout.into(),
        stderr: stderr.into(),
        status,
        signal: None,
    })
}

/// An empty output with `status` and the signal that ended the child
/// (`std-process.output.signal`). Its caller is the Unix signal parity test.
#[cfg(unix)]
pub fn signaled(program: &str, status: i32, signal: Option<i32>) -> Vec<u8> {
    encode_output(ProcessOutput {
        program: program.into(),
        stdout: String::new(),
        stderr: String::new(),
        status,
        signal,
    })
}

fn encode_output(output: ProcessOutput) -> Vec<u8> {
    let result: Result<ProcessOutput, ProcessError> = Ok(output);
    codec::encode(&result).done().to_vec()
}

pub fn error(error: ProcessError) -> Vec<u8> {
    let result: Result<ProcessOutput, ProcessError> = Err(error);
    codec::encode(&result).done().to_vec()
}
