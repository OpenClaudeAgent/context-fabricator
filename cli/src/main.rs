use std::process::ExitCode;

mod command;
mod output;
mod request;

use command::{Command, ParseError, USAGE};

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let words: Vec<_> = arguments.iter().map(String::as_str).collect();
    let arguments = words.strip_prefix(&["--trace"]);
    let operation = match Command::parse(arguments.unwrap_or(&words)) {
        Ok(Command::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(operation) => operation,
        Err(ParseError::RequestId) => return invalid_request_id(),
        Err(ParseError::Usage) => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let actions_summary = matches!(operation, Command::GitHubActions(_));
    match request::call(operation, arguments.is_some()) {
        Ok(value) => output::write(value, actions_summary),
        Err(error) => output::report(&error),
    }
}

fn invalid_request_id() -> ExitCode {
    eprintln!("ctxfab: supply a UUID for the answer request");
    ExitCode::from(2)
}
