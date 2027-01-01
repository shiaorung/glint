//! The command table. Help text is generated from it.

use std::time::Instant;

use crate::crates;
use crate::run::{self, Outcome};

struct Command {
    name: &'static str,
    args: &'static str,
    about: &'static str,
    run: fn(&[String]) -> Outcome,
}

const COMMANDS: &[Command] = &[
    Command {
        name: "check",
        args: "",
        about: "fmt, clippy (warnings are errors), portable build, functional-core purity, copies, unused items, tests, schema fixtures",
        run: check,
    },
    Command {
        name: "test",
        args: "[cargo test args]",
        about: "tests only; the whole workspace when no args are given",
        run: test,
    },
    Command {
        name: "snapshot",
        args: "",
        about: "headless UI render to PNG, compared with goldens",
        run: snapshot,
    },
    Command {
        name: "motion-sheet",
        args: "<name|all>",
        about: "headless filmstrip PNG + per-frame numbers for a named motion",
        run: motion_sheet,
    },
    Command {
        name: "sfx-check",
        args: "[--earshot]",
        about: "deterministic checks on every synthesized sound cue",
        run: sfx_check,
    },
    Command {
        name: "doctor",
        args: "[args]",
        about: "same as `glint doctor`",
        run: doctor,
    },
    Command {
        name: "package",
        args: "",
        about: "per-user installer",
        run: package,
    },
];

/// Runs the command named by the first argument.
pub(crate) fn dispatch(args: &[String]) -> Outcome {
    let Some((name, rest)) = args.split_first() else {
        return Outcome::Usage(usage());
    };
    if matches!(name.as_str(), "help" | "-h" | "--help") {
        println!("{}", usage());
        return Outcome::Success;
    }
    match COMMANDS.iter().find(|command| command.name == name) {
        Some(command) => (command.run)(rest),
        None => Outcome::Usage(format!("unknown command `{name}`\n\n{}", usage())),
    }
}

fn usage() -> String {
    let heads: Vec<String> = COMMANDS
        .iter()
        .map(|command| {
            format!("{} {}", command.name, command.args)
                .trim_end()
                .to_owned()
        })
        .collect();
    let width = heads.iter().map(String::len).max().unwrap_or(0);
    let mut text = String::from("usage: cargo xtask <command>\n\n");
    for (head, command) in heads.iter().zip(COMMANDS) {
        text.push_str(&format!("  {head:width$}  {}\n", command.about));
    }
    text.push_str("\nexit codes: 0 ok, 1 failed, 2 usage error, 3 not implemented yet");
    text
}

fn reject_args(command: &str, args: &[String]) -> Option<Outcome> {
    args.first()
        .map(|extra| Outcome::Usage(format!("`{command}` takes no arguments, got `{extra}`")))
}

// ---- check ----------------------------------------------------------------------

enum Status {
    Pass,
    Fail(String),
}

type Step = (&'static str, fn() -> Status);

/// Runs every step even after a failure, so one run shows everything that is wrong.
fn check(args: &[String]) -> Outcome {
    if let Some(usage) = reject_args("check", args) {
        return usage;
    }
    let steps: [Step; 8] = [
        ("fmt", fmt),
        ("clippy", clippy),
        ("portable", portable),
        ("purity", purity),
        ("copies", copies),
        ("unused", unused),
        ("test", test_workspace),
        ("schemas", schemas),
    ];

    let mut results = Vec::with_capacity(steps.len());
    for (name, step) in steps {
        println!("\n== {name}");
        let started = Instant::now();
        let status = step();
        results.push((name, status, started.elapsed()));
    }

    println!("\n== check summary");
    let mut failed = false;
    for (name, status, elapsed) in &results {
        let (label, note) = match status {
            Status::Pass => ("PASS", ""),
            Status::Fail(why) => {
                failed = true;
                ("FAIL", why.as_str())
            }
        };
        let seconds = elapsed.as_secs_f64();
        println!("  {label}  {name:<8} {seconds:>6.1}s  {note}");
    }
    if failed {
        Outcome::Failed
    } else {
        Outcome::Success
    }
}

fn cargo_step(args: &[&str]) -> Status {
    match run::cargo(args) {
        Some(0) => Status::Pass,
        Some(code) => Status::Fail(format!("exit code {code}")),
        None => Status::Fail("cargo did not run to completion".to_owned()),
    }
}

fn fmt() -> Status {
    cargo_step(&["fmt", "--all", "--", "--check"])
}

fn clippy() -> Status {
    cargo_step(&[
        "clippy",
        "--workspace",
        "--all-targets",
        "--locked",
        "--",
        "-D",
        "warnings",
    ])
}

/// Proves the platform seam: portable crates (tests included) build for a target
/// without Windows. Type-checks only, so no cross linker is needed.
fn portable() -> Status {
    let target = crates::PORTABLE_TARGET;
    if !run::target_installed(target) {
        return Status::Fail(format!(
            "std for {target} is missing; fix: rustup target add {target}"
        ));
    }
    println!("host only: {}", crates::WINDOWS_ONLY.join(", "));
    let mut args = vec!["check", "--target", target, "--all-targets", "--locked"];
    for name in crates::PORTABLE {
        args.extend(["-p", name]);
    }
    cargo_step(&args)
}

/// The functional core takes data and returns data.
fn purity() -> Status {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    match crate::purity::check(&root) {
        Ok(violations) if violations.is_empty() => Status::Pass,
        Ok(violations) => {
            for v in &violations {
                println!("{}:{}: {} in the functional core", v.file, v.line, v.found);
            }
            println!(
                "move the I/O to the shell, list the file as an adapter in xtask/src/purity.rs, \
                 or end the line with `// edge: <reason>`"
            );
            Status::Fail(format!("{} impure lines", violations.len()))
        }
        Err(error) => Status::Fail(error),
    }
}

/// A helper written twice instead of shared: copied product lines may not
/// grow past the budget.
fn copies() -> Status {
    use crate::lean::{COPIED_LINES_BUDGET, RUN, copies, files};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let found = copies(&files(&root));
    let total: usize = found.iter().map(|c| c.size).sum();
    for c in found.iter().take(10) {
        println!("{}:{}-{} ({} lines)", c.file, c.lines.0, c.lines.1, c.size);
    }
    println!(
        "{} runs of {RUN}+ copied lines, {total} lines in all",
        found.len()
    );
    if total > COPIED_LINES_BUDGET {
        println!("share the copy instead (the list above is largest first)");
        Status::Fail(format!(
            "{total} copied lines, budget {COPIED_LINES_BUDGET}"
        ))
    } else {
        if total < COPIED_LINES_BUDGET {
            println!("lower COPIED_LINES_BUDGET in xtask/src/lean.rs to {total}");
        }
        Status::Pass
    }
}

/// A `pub` item nothing uses: rustc cannot see it, so this does.
fn unused() -> Status {
    use crate::lean::{files, unused};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let found = unused(&files(&root));
    for u in &found {
        println!(
            "{}:{}: `{}` is public and used nowhere",
            u.file, u.line, u.name
        );
    }
    if found.is_empty() {
        Status::Pass
    } else {
        println!("delete it, or list it with a reason in UNUSED_ALLOWED in xtask/src/lean.rs");
        Status::Fail(format!("{} unused items", found.len()))
    }
}

fn test_workspace() -> Status {
    cargo_step(&["test", "--workspace", "--locked"])
}

/// Schema fixtures as their own visible gate. The target also runs
/// inside `test`; listing it separately makes a schema failure obvious in the summary.
fn schemas() -> Status {
    cargo_step(&["test", "--locked", "-p", "glint-core", "--test", "schemas"])
}

// ---- other commands -------------------------------------------------------------

fn test(args: &[String]) -> Outcome {
    let mut cargo_args = vec!["test", "--locked"];
    if args.is_empty() {
        cargo_args.push("--workspace");
    } else {
        cargo_args.extend(args.iter().map(String::as_str));
    }
    match run::cargo(&cargo_args) {
        Some(0) => Outcome::Success,
        _ => Outcome::Failed,
    }
}

fn doctor(args: &[String]) -> Outcome {
    let mut cargo_args = vec![
        "run",
        "--quiet",
        "--locked",
        "-p",
        "glint-cli",
        "--bin",
        "glint",
        "--",
        "doctor",
    ];
    cargo_args.extend(args.iter().map(String::as_str));
    match run::cargo(&cargo_args) {
        Some(0) => Outcome::Success,
        Some(code) => Outcome::Forward(u8::try_from(code).unwrap_or(1)),
        None => Outcome::Failed,
    }
}

/// Compares headless renders with their goldens: every motion sheet. The same test also runs inside `check`.
fn snapshot(args: &[String]) -> Outcome {
    if let Some(usage) = reject_args("snapshot", args) {
        return usage;
    }
    match run::cargo(&[
        "test",
        "--locked",
        "-p",
        "glint-ui",
        "--test",
        "motion_sheets",
    ]) {
        Some(0) => Outcome::Success,
        _ => Outcome::Failed,
    }
}

/// Films a named motion (or `all`) into `design/motion-sheets/` with the tokens in
/// this checkout. Review the sheet, then commit it as the new golden.
fn motion_sheet(args: &[String]) -> Outcome {
    match args {
        [name] => lab(&[
            "sheet",
            name,
            "design/motion-sheets",
            "--tokens",
            "design/tokens.toml",
        ]),
        _ => Outcome::Usage("usage: cargo xtask motion-sheet <name|all>".to_owned()),
    }
}

/// Renders every cue to `out/sfx/*.wav` and runs the cue checks on
/// the tokens file in this checkout, so edits are measured without recompiling.
fn sfx_check(args: &[String]) -> Outcome {
    let earshot = match args {
        [] => false,
        [flag] if flag == "--earshot" => true,
        _ => return Outcome::Usage("usage: cargo xtask sfx-check [--earshot]".to_owned()),
    };
    let checks = lab(&["sfx", "out/sfx", "--tokens", "design/tokens.toml"]);
    if checks != Outcome::Success || !earshot {
        return checks;
    }
    if !run::on_path("earshot") {
        eprintln!(
            "earshot is not installed, so the WAVs in out/sfx were not compared with design/sfx-targets.toml. It is optional and dev-only."
        );
    }
    Outcome::NotImplemented {
        command: "sfx-check --earshot",
        arrives: "the first session with earshot installed",
    }
}

/// Runs the `glint-lab` dev binary with `args`.
fn lab(args: &[&str]) -> Outcome {
    let mut cargo_args = vec![
        "run",
        "--quiet",
        "--locked",
        "-p",
        "glint-ui",
        "--bin",
        "glint-lab",
        "--",
    ];
    cargo_args.extend(args);
    match run::cargo(&cargo_args) {
        Some(0) => Outcome::Success,
        Some(code) => Outcome::Forward(u8::try_from(code).unwrap_or(1)),
        None => Outcome::Failed,
    }
}

/// An environment variable for one cargo run.
type Var<'a> = (&'a str, &'a std::ffi::OsStr);

/// Where Glint's releases are published, and where its update check looks:
/// a public repo holding only the installers.
const RELEASES: &str = "shiaorung/glint";

/// So that a packaged Glint starts on any Windows. Visual C++'s runtime is linked into
/// it: a freshly installed Windows has none, and the setup itself would not open.
/// Windows' media libraries are loaded as they are first used, which its N editions
/// have none of; a program that uses none of them is no matter for a warning (4199).
/// `glint-pack` refuses programs built without these.
const STARTS_ANYWHERE: &str = "-Ctarget-feature=+crt-static -Clink-arg=delayimp.lib \
    -Clink-arg=/DELAYLOAD:mf.dll -Clink-arg=/DELAYLOAD:mfplat.dll \
    -Clink-arg=/DELAYLOAD:mfreadwrite.dll -Clink-arg=/IGNORE:4199";

/// The flags every packaged build is made with: [`STARTS_ANYWHERE`], and this machine's
/// user folder, which Rust keeps in the source paths of what it compiles (a panic's
/// location), is written `~`, so a published build names no one.
fn published_flags() -> std::ffi::OsString {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    let mut flags = std::ffi::OsString::from(STARTS_ANYWHERE);
    if let Some(home) = home.filter(|h| !h.is_empty()) {
        flags.push(" --remap-path-prefix=");
        flags.push(home);
        flags.push("=~");
    }
    flags
}

/// Builds the per-user installer into `out/package/glint-setup.exe`: `dist`
/// builds of the programs Glint ships, packed and compressed into one setup that
/// carries them, naming where its updates come from and nothing of the
/// machine that built it.
fn package(args: &[String]) -> Outcome {
    if let Some(usage) = reject_args("package", args) {
        return usage;
    }
    if !cfg!(windows) {
        eprintln!("the installer is built on Windows");
        return Outcome::Failed;
    }
    let out = run::workspace_root().join("out").join("package");
    let payload = out.join("payload.lzms");
    let setup = out.join("glint-setup.exe");
    let (payload_arg, setup_arg) = (payload.display().to_string(), setup.display().to_string());
    let release = ["--profile", "dist", "--locked"];
    let pack = ["-p", "glint-setup", "--bin", "glint-pack", "--"];
    let flags = published_flags();
    let published = [
        ("GLINT_RELEASES", std::ffi::OsStr::new(RELEASES)),
        ("RUSTFLAGS", flags.as_os_str()),
    ];
    let with_payload = [
        published[0],
        published[1],
        ("GLINT_PAYLOAD", payload.as_os_str()),
    ];
    let steps: [(Vec<&str>, &[Var]); 4] = [
        // What ships: the service, the app and the command line.
        (
            [
                &["build"][..],
                &release,
                &["-p", "glint-service", "-p", "glint-app", "-p", "glint-cli"],
            ]
            .concat(),
            &published,
        ),
        // Packed beside them, then built into the setup.
        (
            [&["run"][..], &release, &pack, &["pack", &payload_arg]].concat(),
            &published,
        ),
        (
            [&["build"][..], &release, &["-p", "glint-setup", "--bins"]].concat(),
            &with_payload,
        ),
        // The same build (same payload), so nothing is rebuilt without it.
        (
            [&["run"][..], &release, &pack, &["finish", &setup_arg]].concat(),
            &with_payload,
        ),
    ];
    for (args, env) in &steps {
        if run::cargo_env(args, env) != Some(0) {
            return Outcome::Failed;
        }
    }
    // One left from before is another setup's.
    let _ = std::fs::remove_file(setup.with_extension("sig"));
    if std::env::var_os("GLINT_SIGNING_KEY").is_none() {
        eprintln!("not signed (no GLINT_SIGNING_KEY): no Glint will update to it");
    } else if run::cargo_env(
        &[&["run"][..], &release, &pack, &["sign", &setup_arg]].concat(),
        &with_payload,
    ) != Some(0)
    {
        return Outcome::Failed;
    }
    // The setup unpacks what it carries and checks every file, installing nothing.
    println!("$ {setup_arg} --check");
    match std::process::Command::new(&setup).arg("--check").status() {
        Ok(status) if status.success() => Outcome::Success,
        _ => {
            eprintln!("the setup's payload did not check (see its log)");
            Outcome::Failed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Outcome, dispatch};

    fn run(args: &[&str]) -> Outcome {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        dispatch(&args)
    }

    #[test]
    fn bad_invocations_are_usage_errors() {
        let cases: [&[&str]; 7] = [
            &[],
            &["nope"],
            &["check", "extra"],
            &["motion-sheet"],
            &["motion-sheet", "a", "b"],
            &["sfx-check", "--loud"],
            &["package", "now"],
        ];
        for args in cases {
            assert!(
                matches!(run(args), Outcome::Usage(_)),
                "{args:?} should be a usage error"
            );
        }
    }
}
