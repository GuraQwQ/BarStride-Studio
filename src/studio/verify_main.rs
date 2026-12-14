#[cfg(barstride_local_verify)]
use barstride_studio::studio::{agent, song, workbench};

#[cfg(barstride_local_verify)]
mod verify {
    include!("verify.rs");
}

#[cfg(barstride_local_verify)]
fn main() -> barstride_studio::project::Result<()> {
    use std::path::PathBuf;

    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    barstride_studio::project::ensure(
        mode.as_ref()
            .is_some_and(|mode| mode == "--verify" || mode == "--verify-agent"),
        "使用 studio.ps1 -Verify 或 -VerifyAgent 运行本地验收",
    )?;
    verify::run(
        PathBuf::from(
            args.next()
                .unwrap_or_else(|| ".barstride/studio-verify/project.bar".into()),
        ),
        args.next().filter(|arg| !arg.is_empty()).map(PathBuf::from),
        args.next().filter(|arg| !arg.is_empty()).map(PathBuf::from),
        mode.is_some_and(|mode| mode == "--verify-agent"),
    )
}

#[cfg(not(barstride_local_verify))]
fn main() {
    eprintln!("运行验收需要本地验收源码和夹具");
    std::process::exit(2);
}
