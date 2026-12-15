use custom_engine::{
    cli::{self, Action},
    content::{ContentReport, resolve_root},
    core::run_headless,
    diagnostics::Logger,
};
use std::process::ExitCode;

#[cfg(feature = "desktop")]
mod desktop;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Custom Engine: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let options = cli::parse(std::env::args_os().skip(1))?;
    match options.action {
        Action::Help => print!("{}", cli::HELP),
        Action::Version => println!("Custom Engine {}", env!("CARGO_PKG_VERSION")),
        Action::Licenses => print!("{}", include_str!("../docs/third-party-notices.txt")),
        Action::Headless(ticks) => {
            let result = run_headless(ticks);
            println!(
                "ticks={} x={} y={} fingerprint={:016x}",
                result.tick,
                result.x,
                result.y,
                result.fingerprint()
            );
        }
        Action::Inspect => {
            let root = resolve_root(options.content_root).map_err(|error| error.to_string())?;
            print!("{}", ContentReport::probe(root));
        }
        Action::Desktop => {
            let root = resolve_root(options.content_root).map_err(|error| error.to_string())?;
            let report = ContentReport::probe(root);
            let mut log = Logger::open();
            log.info(format!("Custom Engine {}", env!("CARGO_PKG_VERSION")));
            if let Some(path) = &log.path {
                eprintln!("Log: {}", path.display());
            }
            log.info(report.to_string());
            #[cfg(feature = "desktop")]
            {
                let result =
                    desktop::run(&report, options.software, options.smoke_frames, &mut log);
                if let Err(error) = &result {
                    log.info(format!("Desktop failed: {error}"));
                }
                result?;
                log.info("Clean shutdown.");
            }
            #[cfg(not(feature = "desktop"))]
            {
                return Err("This build has no desktop feature. Build with default features for the window.".into());
            }
        }
    }
    Ok(())
}
