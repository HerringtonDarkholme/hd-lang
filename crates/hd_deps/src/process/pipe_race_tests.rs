#[test]
fn stdin_eof_does_not_depend_on_other_children() -> Result<(), String> {
    hd_testkit::pipe_race::run(
        "process::pipe_race_tests::stdin_eof_does_not_depend_on_other_children",
        || {
            // cost: one fixed cat/input operation in each isolated schedule.
            let mut command = std::process::Command::new("/bin/cat");
            command.env_remove("DYLD_INSERT_LIBRARIES");
            let output = super::run_bounded(
                command,
                std::time::Duration::from_secs(3),
                b"abc\n".to_vec(),
            )
            .map_err(|_| "cat gave no output".to_owned())?;
            if !output.status.success() || output.stdout != b"abc\n" {
                return Err(format!(
                    "cat failed: {:?}, {:?}",
                    output.status, output.stdout
                ));
            }
            Ok(())
        },
    )
}
