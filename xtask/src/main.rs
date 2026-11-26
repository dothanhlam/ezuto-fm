use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("ci") => run_ci(),
        Some("bench") => {
            println!("TODO: benchmark suite");
            ExitCode::SUCCESS
        }
        _ => {
            println!("usage: cargo xtask [ci|bench]");
            ExitCode::FAILURE
        }
    }
}

fn run_ci() -> ExitCode {
    let steps: &[(&str, &[&str])] = &[
        ("cargo", &["fmt", "--check"]),
        ("cargo", &["clippy", "--tests", "--", "-D", "warnings"]),
        ("cargo", &["test", "--workspace"]),
    ];

    for (cmd, args) in steps {
        print!("→ {cmd} {}  ", args.join(" "));
        let status = Command::new(cmd).args(*args).status();

        match status {
            Ok(s) if s.success() => println!("✓"),
            Ok(s) => {
                println!("✗ (exit {})", s.code().unwrap_or(-1));
                return ExitCode::FAILURE;
            }
            Err(e) => {
                println!("✗ (failed to run: {e})");
                return ExitCode::FAILURE;
            }
        }
    }

    println!("\n✓ CI passed");
    ExitCode::SUCCESS
}
