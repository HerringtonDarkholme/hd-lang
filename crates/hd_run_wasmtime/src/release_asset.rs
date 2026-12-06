//! Streaming release-asset transport for the CLI, using the Http client's ureq.
//! Integrity and content-addressed publication belong to the caller.

use std::io::Write;
use std::time::Duration;

/// Copies a release response to `output`, bounded by one request deadline.
/// No package code or native library is loaded by this operation.
pub fn download(url: &str, output: &mut dyn Write) -> Result<(), String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .build();
    let agent: ureq::Agent = config.into();
    let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
    // cost: one streaming pass over N response bytes, with bounded copy storage.
    std::io::copy(&mut response.body_mut().as_reader(), output)
        .map(|_| ())
        .map_err(|e| e.to_string())
}
