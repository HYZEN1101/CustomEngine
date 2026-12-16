use custom_engine::{
    catalog::Catalog,
    cli::{self, Action},
    content::{ContentReport, resolve_root},
    core::run_headless,
    diagnostics::Logger,
    script::{CharacterScripts, resolve_manifest},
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
        Action::CharacterScripts => {
            let root = resolve_root(options.content_root).map_err(|e| e.to_string())?;
            let reference = options
                .script_character
                .as_ref()
                .and_then(|p| p.to_str())
                .ok_or("Expected a Unicode relative character DEF path")?;
            let manifest = resolve_manifest(&root, reference)?;
            let scripts = CharacterScripts::load(&root, &manifest, &|| false)?;
            println!("Character scripts: {}", manifest.display());
            println!("{}", scripts.stats);
            println!(
                "{} distinct case-sensitive command names",
                scripts.distinct_command_names()
            );
            for file in &scripts.files {
                println!(
                    "  [{}] {} ({:?}, {} sections)",
                    file.roles
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                    file.path.display(),
                    file.encoding,
                    file.sections.len().saturating_sub(1)
                );
            }
            println!("Controller types:");
            for (kind, count) in scripts.controller_types() {
                println!("  {kind}: {count}");
            }
            for state in [-3, -2, -1, 0] {
                if let Some(blocks) = scripts.state_index.get(&state) {
                    println!(
                        "State {state}: {} definitions, {} controllers",
                        blocks.len(),
                        blocks
                            .iter()
                            .map(|&i| scripts.states[i].controllers.len())
                            .sum::<usize>()
                    );
                }
            }
            for d in &scripts.diagnostics.items {
                println!("  Warning: {d}");
            }
            if scripts.diagnostics.total > scripts.diagnostics.items.len() {
                println!(
                    "  {} additional diagnostics omitted",
                    scripts.diagnostics.total - scripts.diagnostics.items.len()
                );
            }
            println!("Read-only parse; no expressions, commands or controllers executed.");
        }
        Action::ScriptAudit => {
            let root = resolve_root(options.content_root).map_err(|e| e.to_string())?;
            let catalog = Catalog::load(&root)?;
            let mut seen = std::collections::BTreeSet::new();
            let mut audited = 0usize;
            let mut incomplete = 0usize;
            let mut failed = 0usize;
            let mut missing_slots = 0usize;
            let mut duplicate_slots = 0usize;
            let mut totals = [0usize; 4];
            for slot in &catalog.slots {
                let Some(path) = &slot.resolved else {
                    if !slot.empty {
                        missing_slots += 1;
                    }
                    continue;
                };
                if !seen.insert(path.clone()) {
                    duplicate_slots += 1;
                    continue;
                }
                // Drop every package before loading the next. This is a
                // deliberate audit, not an eager roster-wide runtime cache.
                match CharacterScripts::load(&root, path, &|| false) {
                    Ok(s) => {
                        audited += 1;
                        let t = &s.stats;
                        if t.missing != 0 || t.skipped != 0 || t.files == 0 {
                            incomplete += 1;
                        }
                        totals[0] += t.states;
                        totals[1] += t.controllers;
                        totals[2] += t.commands;
                        totals[3] += t.diagnostics;
                        println!(
                            "{}: {}",
                            path.strip_prefix(&root).unwrap_or(path).display(),
                            t
                        );
                        for d in s.diagnostics.items.iter().take(3) {
                            println!("  Warning: {d}");
                        }
                        if t.diagnostics > 3 {
                            println!(
                                "  {} more diagnostics (use --character-scripts)",
                                t.diagnostics - 3
                            );
                        }
                    }
                    Err(e) => {
                        failed += 1;
                        println!("{}: FAILED: {e}", path.display());
                    }
                }
            }
            println!(
                "Script audit: {audited} unique parsed, {incomplete} incomplete dependencies, {failed} failed, {missing_slots} stale/unresolved slots, {duplicate_slots} repeated installed slots"
            );
            println!(
                "Totals: {} state blocks, {} controllers, {} commands, {} diagnostics",
                totals[0], totals[1], totals[2], totals[3]
            );
            println!("Read-only parse; no expressions, commands or controllers executed.");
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
