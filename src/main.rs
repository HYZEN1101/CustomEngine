use custom_engine::{
    catalog::Catalog,
    cli::{self, Action},
    command::{CommandBank, CommandState, parse_trace},
    content::{ContentReport, resolve_root},
    core::run_headless,
    diagnostics::Logger,
    expression::{self, Evaluator},
    expression_import::{CompiledTriggers, DemoContext},
    script::{CharacterScripts, resolve_manifest},
    sff::Archive,
};
use std::process::ExitCode;

#[cfg(feature = "desktop")]
mod battle_audio;
#[cfg(feature = "desktop")]
mod battle_gpu;
#[cfg(feature = "desktop")]
mod battle_stream;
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
        Action::EvalExpression => {
            let text = options
                .expression_text
                .as_deref()
                .ok_or("Missing expression")?;
            let program = expression::compile(text).map_err(|e| e.to_string())?;
            let mut eval = Evaluator::new(42);
            let mut ctx = DemoContext::default();
            let value = eval
                .eval(&program, &mut ctx, 0)
                .map_err(|e| e.to_string())?;
            println!("Demo context only: P1 time=12, life=1000; enemy life=750; seed=42");
            println!("Expression: {text}");
            println!(
                "Result: {value} ({:?}); {} compiled nodes",
                value,
                program.node_count()
            );
        }
        Action::CharacterExpressions => {
            let root = resolve_root(options.content_root).map_err(|e| e.to_string())?;
            let reference = options
                .script_character
                .as_ref()
                .and_then(|p| p.to_str())
                .ok_or("Expected a Unicode relative DEF path")?;
            let path = resolve_manifest(&root, reference)?;
            let package = CharacterScripts::load(&root, &path, &|| false)?;
            let start = std::time::Instant::now();
            let compiled = CompiledTriggers::compile(&package, &|| false)?;
            println!("Character expressions: {}", path.display());
            println!("{}", compiled.stats);
            println!(
                "Compilation: {:.2} ms; script dependencies: {} missing, {} skipped",
                start.elapsed().as_secs_f64() * 1000.,
                package.stats.missing,
                package.stats.skipped
            );
            for d in &compiled.diagnostics {
                println!("  Expression warning: {d}");
            }
            let issues = compiled.stats.syntax_errors
                + compiled.stats.budget_skips
                + compiled.stats.invalid_keys;
            if issues > compiled.diagnostics.len() {
                println!(
                    "  {} additional expression diagnostics omitted",
                    issues - compiled.diagnostics.len()
                );
            }
            println!("Runtime context requirements (occurrences in unique IR programs):");
            for ((selector, name), count) in compiled.context_requirements() {
                println!(
                    "  {} {name}: {count}",
                    if selector { "selector" } else { "query" }
                );
            }
            println!(
                "Syntax/IR compile only; gameplay queries and controller execution are not validated."
            );
        }
        Action::ExpressionAudit => {
            let root = resolve_root(options.content_root).map_err(|e| e.to_string())?;
            let catalog = Catalog::load(&root)?;
            let mut seen = std::collections::BTreeSet::new();
            let (mut parsed, mut incomplete, mut failed, mut stale, mut duplicate, mut with_issues) =
                (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
            let mut totals = [0usize; 8];
            let mut requirements = std::collections::BTreeMap::<(bool, String), usize>::new();
            let mut omitted_requirements = 0usize;
            for slot in &catalog.slots {
                let Some(path) = &slot.resolved else {
                    if !slot.empty {
                        stale += 1;
                    }
                    continue;
                };
                if !seen.insert(path.clone()) {
                    duplicate += 1;
                    continue;
                }
                match CharacterScripts::load(&root, path, &|| false).and_then(|p| {
                    let c = CompiledTriggers::compile(&p, &|| false)?;
                    Ok((p, c))
                }) {
                    Ok((p, c)) => {
                        parsed += 1;
                        incomplete += usize::from(
                            p.stats.missing != 0 || p.stats.skipped != 0 || p.stats.files == 0,
                        );
                        for (name, count) in c.context_requirements() {
                            if requirements.len() < 4096 || requirements.contains_key(&name) {
                                *requirements.entry(name).or_insert(0) += count;
                            } else {
                                omitted_requirements += count;
                            }
                        }
                        let t = &c.stats;
                        let issues = t.syntax_errors + t.budget_skips + t.invalid_keys;
                        with_issues += usize::from(issues != 0);
                        for (sum, value) in totals.iter_mut().zip([
                            t.rows,
                            t.compiled,
                            t.syntax_errors,
                            t.budget_skips,
                            t.invalid_keys,
                            t.distinct_programs,
                            t.controllers,
                            t.ready,
                        ]) {
                            *sum += value;
                        }
                        println!(
                            "{}: {}",
                            path.strip_prefix(&root).unwrap_or(path).display(),
                            t
                        );
                        for d in c.diagnostics.iter().take(3) {
                            println!("  Expression warning: {d}");
                        }
                        if issues > 3 {
                            println!(
                                "  {} more diagnostics (use --character-expressions)",
                                issues - 3
                            );
                        }
                    }
                    Err(e) => {
                        failed += 1;
                        println!("{}: FAILED: {e}", path.display());
                    }
                }
                // One character package/IR at a time; no roster-wide cache.
            }
            println!(
                "Expression audit: {parsed} unique parsed, {with_issues} with expression issues, {incomplete} incomplete dependencies, {failed} failed, {stale} stale/unresolved slots, {duplicate} repeated installed slots"
            );
            println!(
                "Totals: {}/{} trigger rows compiled, {} syntax errors, {} budget skips, {} invalid keys, {} unique programs, {}/{} controllers with compiled groups",
                totals[1],
                totals[0],
                totals[2],
                totals[3],
                totals[4],
                totals[5],
                totals[7],
                totals[6]
            );
            let mut requirements = requirements.into_iter().collect::<Vec<_>>();
            requirements.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            println!(
                "Most frequent runtime context requirements (unique IR occurrences; not execution support):"
            );
            for ((selector, name), count) in requirements.into_iter().take(20) {
                println!(
                    "  {} {name}: {count}",
                    if selector { "selector" } else { "query" }
                );
            }
            if omitted_requirements > 0 {
                println!(
                    "  {omitted_requirements} additional occurrences over symbol inventory limit"
                );
            }
            println!(
                "Syntax/IR compile only; gameplay queries and controller execution are not validated."
            );
        }
        Action::CharacterCommands | Action::CommandTrace => {
            let root = resolve_root(options.content_root).map_err(|e| e.to_string())?;
            let reference = options
                .script_character
                .as_ref()
                .and_then(|p| p.to_str())
                .ok_or("Expected a Unicode relative DEF path")?;
            let path = resolve_manifest(&root, reference)?;
            let package = CharacterScripts::load(&root, &path, &|| false)?;
            let bank = CommandBank::compile(&package, &|| false)?;
            println!("Character commands: {}", path.display());
            println!("{}", bank.stats);
            println!(
                "Dependencies: {} missing, {} skipped",
                package.stats.missing, package.stats.skipped
            );
            for d in &bank.remap_diagnostics {
                println!("  CMD remap: {d}");
            }
            let remap_total = bank.stats.recovered_remaps + bank.stats.invalid_remaps;
            if remap_total > bank.remap_diagnostics.len() {
                println!(
                    "  {} more remap notices omitted",
                    remap_total - bank.remap_diagnostics.len()
                );
            }
            for d in &bank.diagnostics {
                println!("  CMD warning: {d}");
            }
            if bank.stats.issues > bank.diagnostics.len() {
                println!(
                    "  {} more diagnostics omitted",
                    bank.stats.issues - bank.diagnostics.len()
                );
            }
            if options.action == Action::CommandTrace {
                let trace = parse_trace(
                    options
                        .command_trace
                        .as_deref()
                        .ok_or("Missing input trace")?,
                )?;
                let mut state = CommandState::new(std::sync::Arc::new(bank));
                let mut events = 0usize;
                for (frame, ticks) in trace {
                    for _ in 0..ticks {
                        state.advance(frame, 1);
                        let names = state.new_names().collect::<Vec<_>>();
                        if !names.is_empty() {
                            events += names.len();
                            println!(
                                "Tick {} input {}: {}",
                                state.tick(),
                                frame.held(1),
                                names
                                    .iter()
                                    .take(12)
                                    .copied()
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            );
                        }
                    }
                }
                println!(
                    "Trace: {} ticks, {events} command activations; active at end: {}",
                    state.tick(),
                    state.active_names().take(12).collect::<Vec<_>>().join(", ")
                );
            } else {
                println!(
                    "Recognized names (case-sensitive, alternate definitions share a buffer):"
                );
                for name in bank.names() {
                    println!("  {name}");
                }
            }
            println!("Input recognition only; moves and AI are not executed.");
        }
        Action::CommandAudit => {
            let root = resolve_root(options.content_root).map_err(|e| e.to_string())?;
            let catalog = Catalog::load(&root)?;
            let mut seen = std::collections::BTreeSet::new();
            let (mut parsed, mut incomplete, mut failed, mut stale, mut duplicates, mut issues) =
                (0, 0, 0, 0, 0, 0);
            let mut totals = [0usize; 7];
            for slot in &catalog.slots {
                let Some(path) = &slot.resolved else {
                    if !slot.empty {
                        stale += 1;
                    }
                    continue;
                };
                if !seen.insert(path.clone()) {
                    duplicates += 1;
                    continue;
                }
                match CharacterScripts::load(&root, path, &|| false).and_then(|p| {
                    let c = CommandBank::compile(&p, &|| false)?;
                    Ok((p, c))
                }) {
                    Ok((p, c)) => {
                        parsed += 1;
                        incomplete += usize::from(
                            p.stats.missing != 0 || p.stats.skipped != 0 || p.stats.files == 0,
                        );
                        issues += usize::from(c.stats.issues != 0);
                        for (sum, value) in totals.iter_mut().zip([
                            c.stats.authored,
                            c.stats.ready,
                            c.stats.names,
                            c.stats.steps,
                            c.stats.issues,
                            c.stats.recovered_remaps,
                            c.stats.invalid_remaps,
                        ]) {
                            *sum += value;
                        }
                        println!(
                            "{}: {}",
                            path.strip_prefix(&root).unwrap_or(path).display(),
                            c.stats
                        );
                        for notice in c.remap_diagnostics.iter().take(3) {
                            println!("  CMD remap: {notice}");
                        }
                        let remap_total = c.stats.recovered_remaps + c.stats.invalid_remaps;
                        if remap_total > 3 {
                            println!(
                                "  {} more remap notices (use --character-commands)",
                                remap_total - 3
                            );
                        }
                        for warning in c.diagnostics.iter().take(3) {
                            println!("  CMD warning: {warning}");
                        }
                        if c.stats.issues > 3 {
                            println!(
                                "  {} more diagnostics (use --character-commands)",
                                c.stats.issues - 3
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
                "Command audit: {parsed} unique parsed, {issues} with CMD issues, {incomplete} incomplete dependencies, {failed} failed, {stale} stale/unresolved slots, {duplicates} repeated installed slots"
            );
            println!(
                "Totals: {}/{} command definitions ready, {} unique names (per-character sum), {} steps, {} issues",
                totals[1], totals[0], totals[2], totals[3], totals[4]
            );
            println!(
                "Remaps: {} recovered, {} invalid rows (separate from rejected command count)",
                totals[5], totals[6]
            );
            println!("Definitions compiled; no gameplay, AI or controller execution tested.");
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
