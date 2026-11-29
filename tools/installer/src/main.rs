#[cfg(windows)]
mod user_path;

use std::{
    env,
    path::Path,
    process::{Command, ExitCode, Stdio},
};

const USAGE: &str = "cargo installer [--target <x64 Windows triple>]";

fn run() -> Result<(), String> {
    let args: Vec<_> = env::args().skip(1).collect();
    #[cfg(windows)]
    if let [action, directory] = args.as_slice()
        && matches!(action.as_str(), "--add-user-path" | "--remove-user-path")
    {
        return user_path::update(directory, action == "--add-user-path")
            .map_err(|e| format!("Could not update the user PATH: {e}"));
    }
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
    let build = Command::new(&cargo)
        .current_dir(&root)
        .args([
            "build",
            "--locked",
            "--release",
            "--package",
            "repositor",
            "--package",
            "repositor-installer",
            "--bins",
            "--target",
            target,
            "--message-format=json-render-diagnostics",
        ])
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("Could not start cargo build: {e}"))?;
    if !build.status.success() {
        return Err(format!("cargo build exited with {}", build.status));
    }
    // Cargo reports the actual path even when its target directory is redirected.
    let helper = build
        .stdout
        .split(|&b| b == b'\n')
        .filter_map(|line| serde_json::from_slice::<serde_json::Value>(line).ok())
        .find(|msg| {
            msg["reason"] == "compiler-artifact" && msg["target"]["name"] == "repositor-installer"
        })
        .and_then(|msg| msg["executable"].as_str().map(str::to_owned))
        .ok_or("Cargo did not report the Windows installer helper")?;
    let hooks = Path::new(env!("CARGO_MANIFEST_DIR")).join("user-path.nsh");
    let status = Command::new(&cargo)
        .current_dir(&root)
        .env("REPOSITOR_PATH_HELPER", helper)
        .env("REPOSITOR_NSIS_HOOKS", hooks)
        .args([
            "packager",
            "--release",
            "--formats",
            "nsis",
            "--target",
            target,
        ])
        .status()
        .map_err(|e| format!("Could not start cargo packager: {e}"))?;
    if !status.success() {
        return Err(format!("cargo packager exited with {status}"));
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
