use std::ffi::OsString;
use std::process::ExitCode;

use laravel::config::app::Environment;

// mimalloc handles a server's many small, short-lived allocations across threads faster than the system allocator...
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    app::configure()
        .booted(|_| async {
            if laravel::config().app.env == Environment::Production
                && handles_workspace_work(std::env::args_os().skip(1))
            {
                app::tenancy::require_rls_login().await?;
            }
            Ok::<_, laravel::Error>(())
        })
        .run()
}

/// Whether the arguments start the HTTP server, the default command, a queue worker, or the scheduler. Deploy
/// commands such as `migrate` run with a privileged login on purpose.
fn handles_workspace_work(arguments: impl IntoIterator<Item = OsString>) -> bool {
    let command = arguments
        .into_iter()
        .map(|argument| argument.to_string_lossy().into_owned())
        .find(|argument| !is_global_option(argument));
    match command.as_deref() {
        None | Some("serve" | "queue:work" | "schedule:run" | "schedule:work") => true,
        Some("-h" | "--help" | "-V" | "--version") => false,
        Some(argument) => argument.starts_with('-'),
    }
}

/// The framework accepts these before a command's name, but keeps its own list private.
fn is_global_option(argument: &str) -> bool {
    matches!(argument, "--no-interaction" | "--quiet" | "--verbose")
        || argument
            .strip_prefix('-')
            .is_some_and(|flags| !flags.is_empty() && flags.chars().all(|flag| matches!(flag, 'n' | 'q' | 'v')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_long_running_work_needs_the_runtime_login() {
        let needs = |line: &str| handles_workspace_work(line.split_whitespace().map(OsString::from));

        for line in [
            "",
            "serve",
            "--port 8080",
            "queue:work --queue ai",
            "-v queue:work",
            "schedule:run",
        ] {
            assert!(needs(line), "`books {line}` must be checked");
        }
        for line in ["migrate --force", "-n migrate", "key:generate --show", "--help"] {
            assert!(!needs(line), "`books {line}` must not be checked");
        }
    }
}
