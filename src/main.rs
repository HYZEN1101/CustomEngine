use custom_engine::{
    catalog::Catalog,
    cli::{self, Action},
    content::{ContentReport, resolve_root},
    core::run_headless,
    diagnostics::Logger,
    sff::Archive,
};
use std::process::ExitCode;

#[cfg(feature = "desktop")]
mod battle_audio;
#[cfg(feature = "desktop")]
mod battle_gpu;
#[cfg(feature = "desktop")]
mod battle_ui;
#[cfg(feature = "desktop")]
mod content_ui;
#[cfg(feature = "desktop")]
mod desktop;
#[cfg(feature = "desktop")]
mod portrait_ui;
#[cfg(feature = "desktop")]
mod preview_ui;
#[cfg(feature = "desktop")]
mod title_ui;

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
        Action::Inventory => {
            let root = resolve_root(options.content_root).map_err(|error| error.to_string())?;
            let catalog = Catalog::load(&root)?;
            print!("{}", catalog.summary());
            if let Some(path) = &catalog.sprite_archive {
                match Archive::load(path) {
                    Ok(a) => println!(
                        "SFF 2.0{}: {} sprite records, {} preview candidates",
                        a.minor,
                        a.sprites.len(),
                        (0..a.sprites.len()).filter(|&i| a.can_preview(i)).count()
                    ),
                    Err(error) => println!("Sprite archive not previewable: {error}"),
                }
            }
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
                let catalog = if options.diagnostic {
                    None
                } else {
                    match Catalog::load(&report.root) {
                        Ok(catalog) => Some(catalog),
                        Err(error) => {
                            log.info(format!("Content studio unavailable: {error}"));
                            None
                        }
                    }
                };
                if let Some(catalog) = catalog.as_ref()
                    && (options.title || (!options.studio && options.smoke_frames.is_none()))
                {
                    let result = title_ui::run(
                        &report.root,
                        catalog,
                        options.software,
                        options.smoke_frames,
                        &mut log,
                    );
                    if let Err(error) = &result {
                        log.info(format!("Title failed: {error}"));
                    } else {
                        log.info("Clean shutdown.");
                    }
                    return result;
                }
                let result = if let Some(catalog) = catalog {
                    content_ui::run(&catalog, options.software, options.smoke_frames, &mut log)
                } else {
                    desktop::run(&report, options.software, options.smoke_frames, &mut log)
                };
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
