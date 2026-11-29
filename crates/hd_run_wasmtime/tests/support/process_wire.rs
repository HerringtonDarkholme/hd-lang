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
        current_dir: None,
        stdin: String::new(),
        stdout: None,
        stderr: None,
    }
}

pub fn output(program: &str, stdout: &str, stderr: &str, status: i32) -> Vec<u8> {
    let result: Result<ProcessOutput, ProcessError> = Ok(ProcessOutput {
        program: program.into(),
        stdout: stdout.into(),
        stderr: stderr.into(),
        status,
    });
    codec::encode(&result).done().to_vec()
}

pub fn error(error: ProcessError) -> Vec<u8> {
    let result: Result<ProcessOutput, ProcessError> = Err(error);
    codec::encode(&result).done().to_vec()
}
