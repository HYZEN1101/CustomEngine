use std::{ffi::OsString, path::PathBuf};

pub const HELP: &str = "Custom Engine - Match hub\n\
Usage: custom-engine [--content-root PATH] [--software] [--diagnostic | --studio | --title] [--smoke-frames N]\n\
       custom-engine [--content-root PATH] --inspect | --inventory\n\
       custom-engine [--content-root PATH] --script-audit | --character-scripts RELATIVE_DEF\n\
       custom-engine --headless-ticks N\n\
       custom-engine --help | --version | --licenses\n\
\nContent is read-only. Default root is beside this executable.\n\
--inspect         Display required content folders and files (no GUI).\n\
--inventory       Read the motif, roster and SFF v2 index (no GUI).\n\
--script-audit    Audit installed roster scripts without executing them (no GUI).\n\
--character-scripts RELATIVE_DEF  Inspect one character DEF relative to content root.\n\
--diagnostic      Force the Phase 1 diagnostic.\n\
--studio          Open the original content inspector.\n\
--title           Open the title hub (also with --smoke-frames).\n\
--software        Use the SDL software renderer for troubleshooting.\n\
--smoke-frames N  Open desktop and exit after N rendered frames.\n\
--headless-ticks N Run exactly N deterministic simulation ticks without a window.\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Desktop,
    Inspect,
    Inventory,
    ScriptAudit,
    CharacterScripts,
    Headless(u64),
    Help,
    Version,
    Licenses,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub action: Action,
    pub content_root: Option<PathBuf>,
    pub script_character: Option<PathBuf>,
    pub software: bool,
    pub diagnostic: bool,
    pub studio: bool,
    pub title: bool,
    pub smoke_frames: Option<u32>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            action: Action::Desktop,
            content_root: None,
            script_character: None,
            software: false,
            diagnostic: false,
            studio: false,
            title: false,
            smoke_frames: None,
        }
    }
}

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Options, String> {
    let mut args = args.into_iter();
    let mut options = Options::default();
    let mut explicit_action = false;
    while let Some(arg) = args.next() {
        let flag = arg.to_str().ok_or("command-line flags must be Unicode")?;
        let action = match flag {
            "--help" | "-h" => Some(Action::Help),
            "--version" | "-V" => Some(Action::Version),
            "--licenses" => Some(Action::Licenses),
            "--inspect" => Some(Action::Inspect),
            "--inventory" => Some(Action::Inventory),
            "--script-audit" => Some(Action::ScriptAudit),
            "--character-scripts" => {
                let value = args
                    .next()
                    .ok_or("--character-scripts requires a relative DEF path")?;
                if value.is_empty() {
                    return Err("--character-scripts cannot be empty".into());
                }
                options.script_character = Some(PathBuf::from(value));
                Some(Action::CharacterScripts)
            }
            "--diagnostic" => {
                options.diagnostic = true;
                None
            }
            "--headless-ticks" => {
                let value = parse_number(args.next(), flag, 1_000_000)?;
                Some(Action::Headless(value))
            }
            "--content-root" => {
                if options.content_root.is_some() {
                    return Err("duplicate --content-root".into());
                }
                let value = args.next().ok_or("--content-root requires a path")?;
                if value.is_empty() {
                    return Err("--content-root cannot be empty".into());
                }
                options.content_root = Some(PathBuf::from(value));
                None
            }
            "--studio" => {
                options.studio = true;
                None
            }
            "--title" => {
                options.title = true;
                None
            }
            "--software" => {
                options.software = true;
                None
            }
            "--smoke-frames" => {
                if options.smoke_frames.is_some() {
                    return Err("duplicate --smoke-frames".into());
                }
                options.smoke_frames = Some(parse_number(args.next(), flag, 10_000)? as u32);
                None
            }
            _ => return Err(format!("unknown option: {flag}")),
        };
        if let Some(action) = action {
            if explicit_action {
                return Err("choose only one action (--inspect, --headless-ticks, etc.)".into());
            }
            explicit_action = true;
            options.action = action;
        }
    }
    if options.action != Action::Desktop
        && (options.software || options.diagnostic || options.smoke_frames.is_some())
    {
        return Err("--software, --diagnostic and --smoke-frames are desktop-only".into());
    }
    if options.studio && options.title || options.diagnostic && (options.studio || options.title) {
        return Err("Choose only one of --studio, --title and --diagnostic".into());
    }
    if options.action != Action::Desktop && (options.studio || options.title) {
        return Err("--studio and --title are desktop-only".into());
    }
    Ok(options)
}

fn parse_number(value: Option<OsString>, flag: &str, max: u64) -> Result<u64, String> {
    let value = value
        .and_then(|v| v.into_string().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| (1..=max).contains(v));
    value.ok_or_else(|| format!("{flag} requires an integer from 1 to {max}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn supports_paths_with_spaces() {
        let options = parse(args(&[
            "--content-root",
            "C:/KOFM Selected Roster",
            "--inspect",
        ]))
        .unwrap();
        assert_eq!(options.action, Action::Inspect);
        assert_eq!(
            options.content_root,
            Some(PathBuf::from("C:/KOFM Selected Roster"))
        );
    }

    #[test]
    fn rejects_invalid_and_conflicting_flags() {
        for values in [
            &["--bogus"][..],
            &["--headless-ticks", "0"],
            &["--headless-ticks", "1000001"],
            &["--content-root"],
            &["--inspect", "--smoke-frames", "3"],
            &["--inspect", "--version"],
        ] {
            assert!(parse(args(values)).is_err(), "{values:?}");
        }
    }
}
