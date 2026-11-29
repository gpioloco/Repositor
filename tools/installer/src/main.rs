use std::{
    env,
    path::Path,
    process::{Command, ExitCode},
};

const USAGE: &str = "cargo installer [--target <x64 Windows triple>]";

fn run() -> Result<(), String> {
    let args: Vec<_> = env::args().skip(1).collect();
    let target = match args.as_slice() {
        [] => "x86_64-pc-windows-msvc",
        [arg] if arg == "--help" || arg == "-h" => {
            println!("{USAGE}");
            return Ok(());
        }
        [arg, target]
            if arg == "--target"
                && matches!(
                    target.as_str(),
                    "x86_64-pc-windows-msvc"
                        | "x86_64-pc-windows-gnu"
                        | "x86_64-pc-windows-gnullvm"
                ) =>
        {
            target
        }
        _ => return Err(USAGE.into()),
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    // cargo-packager reads Cargo's target_directory from metadata. Passing the
    // same explicit triple and profile gives both commands the same binary path.
    for args in [
        &[
            "build",
            "--locked",
            "--release",
            "--package",
            "repositor",
            "--bin",
            "repositor",
            "--target",
            target,
        ][..],
        &[
            "packager",
            "--release",
            "--formats",
            "nsis",
            "--target",
            target,
        ],
    ] {
        let status = Command::new(&cargo)
            .current_dir(&root)
            .args(args)
            .status()
            .map_err(|e| format!("Could not start cargo {}: {e}", args[0]))?;
        if !status.success() {
            return Err(format!("cargo {} exited with {status}", args[0]));
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
