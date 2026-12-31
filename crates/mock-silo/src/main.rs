//! `mock-silo`: the fake server on its own, for running the app without a real one.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use mock_silo::{Mock, Options, PASSWORD, USERNAME};

const USAGE: &str = "usage: mock-silo [--port 4300] [--media DIR] [--extra N] \
[--auto-approve SECONDS] [--access-ttl SECONDS] [--download-time SECONDS]";

fn options(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options { port: 4300, ..Options::default() };
    while let Some(flag) = args.next() {
        if matches!(flag.as_str(), "-h" | "--help") {
            return Err(USAGE.to_owned());
        }
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        let number = || value.parse::<u64>().map_err(|_| format!("{flag} needs a whole number"));
        match flag.as_str() {
            "--port" => {
                options.port = value.parse().map_err(|_| "--port runs from 0 to 65535")?;
            }
            "--media" => options.media_dir = PathBuf::from(value),
            "--extra" => options.extra_titles = usize::try_from(number()?).unwrap_or(0),
            "--auto-approve" => {
                options.auto_approve_after = Some(Duration::from_secs(number()?));
            }
            "--access-ttl" => options.access_ttl = Duration::from_secs(number()?),
            "--download-time" => options.download_time = Duration::from_secs(number()?),
            _ => return Err(format!("unknown option {flag}\n{USAGE}")),
        }
    }
    Ok(options)
}

fn main() -> ExitCode {
    let options = match options(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    match Mock::start(options) {
        Ok(mock) => {
            println!("{}  (user {USERNAME}, password {PASSWORD})", mock.url());
            loop {
                std::thread::park();
            }
        }
        Err(error) => {
            eprintln!("mock-silo: {error}");
            ExitCode::FAILURE
        }
    }
}
