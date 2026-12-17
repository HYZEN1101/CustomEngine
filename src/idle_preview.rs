//! Read-only idle-action hints from ordinary CNS StateDef 0.
//! This is NOT a CNS interpreter: only literal animation IDs and simple,
//! known round-one entry conditions are recognized. Unknown conditions
//! cannot authorize a ChangeAnim controller.
use crate::catalog::{Def, Section, read_bounded, unquote};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const FILE_LIMIT: usize = 1024 * 1024;
const TOTAL_LIMIT: usize = 4 * 1024 * 1024;
const MAX_FILES: usize = 24;
const MAX_CONDITIONS: usize = 64;
const MAX_CONDITION_BYTES: usize = 256;

fn value<'a>(section: &'a Section, key: &str) -> Option<&'a str> {
    section
        .lines
        .iter()
        .rev()
        .filter_map(|(_, line)| line.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| unquote(v))
}
fn state_number(name: &str) -> Option<i32> {
    let mut words = name.split_whitespace();
    if words.next()? != "statedef" {
        return None;
    }
    let n = words.next()?.parse().ok()?;
    (words.next().is_none()).then_some(n)
}
fn state_controller(name: &str) -> bool {
    name.split_whitespace().next() == Some("state")
}

#[derive(Clone, Copy)]
struct Context {
    anim: Option<i32>,
}
impl Context {
    fn operand(self, text: &str) -> Option<i32> {
        match text.trim().to_ascii_lowercase().as_str() {
            "roundno" => Some(1),
            "roundstate" => Some(2),
            "time" => Some(0),
            "anim" => self.anim,
            "ishelper" => Some(0),
            "!ishelper" => Some(1),
            s => s.parse().ok(),
        }
    }
}

// Three-valued Boolean logic preserves known false AND unknown / true OR unknown.
// Parentheses, functions, arithmetic and unknown player variables are not evaluated.
fn and(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}
fn or(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}
fn atom(s: &str, ctx: Context) -> Option<bool> {
    for op in ["!=", ">=", "<=", "=", ">", "<"] {
        if let Some((a, b)) = s.split_once(op) {
            let (a, b) = (ctx.operand(a)?, ctx.operand(b)?);
            return Some(match op {
                "!=" => a != b,
                ">=" => a >= b,
                "<=" => a <= b,
                "=" => a == b,
                ">" => a > b,
                "<" => a < b,
                _ => unreachable!(),
            });
        }
    }
    ctx.operand(s).map(|v| v != 0)
}
fn condition(s: &str, ctx: Context) -> Option<bool> {
    if s.len() > MAX_CONDITION_BYTES {
        return None;
    }
    s.split("||")
        .map(|group| {
            group
                .split("&&")
                .map(|term| atom(term, ctx))
                .fold(Some(true), and)
        })
        .fold(Some(false), or)
}
fn definite_controller(section: &Section, ctx: Context) -> bool {
    let mut all = Some(true);
    let mut groups = BTreeMap::<u32, Option<bool>>::new();
    let mut count = 0;
    for (_, row) in &section.lines {
        let Some((k, v)) = row.split_once('=') else {
            continue;
        };
        let k = k.trim().to_ascii_lowercase();
        let Some(suffix) = k.strip_prefix("trigger") else {
            continue;
        };
        count += 1;
        if count > MAX_CONDITIONS {
            return false;
        }
        let result = condition(v, ctx);
        if suffix == "all" {
            all = and(all, result);
        } else if let Ok(n) = suffix.parse::<u32>() {
            if n == 0 {
                return false;
            }
            let group = groups.entry(n).or_insert(Some(true));
            *group = and(*group, result);
        } else {
            return false;
        }
    }
    // A controller without trigger1 is not a reliable entry hint.
    all == Some(true) && groups.contains_key(&1) && groups.values().any(|v| *v == Some(true))
}

/// First authoritative StateDef 0, with at most two useful literal hints:
/// the predicted round-one entry animation and the declared initial animation.
/// Returns Some(empty) if the authoritative state has no safe hint.
pub(crate) fn state_hints(def: &Def) -> Option<Vec<i32>> {
    let i = def
        .sections
        .iter()
        .position(|s| state_number(&s.name) == Some(0))?;
    let init = value(&def.sections[i], "anim");
    let initial = init.and_then(|v| v.parse::<i32>().ok()).filter(|n| *n >= 0);
    let mut ctx = Context {
        anim: if init.is_none() { Some(0) } else { initial },
    };
    let mut selected = initial;
    for section in def
        .sections
        .iter()
        .skip(i + 1)
        .take_while(|s| state_controller(&s.name))
    {
        if value(section, "type").is_some_and(|v| v.eq_ignore_ascii_case("changeanim"))
            && definite_controller(section, ctx)
        {
            if let Some(id) = value(section, "value")
                .and_then(|v| v.parse::<i32>().ok())
                .filter(|n| *n >= 0)
            {
                ctx.anim = Some(id);
                selected = Some(id);
            } else {
                // A definitely triggered dynamic value makes later Anim
                // comparisons unknown. Do not claim an earlier action wins.
                ctx.anim = None;
                selected = None;
            }
        }
    }
    let mut hints = Vec::new();
    if let Some(n) = selected {
        hints.push(n);
    }
    if let Some(n) = initial
        && !hints.contains(&n)
    {
        hints.push(n);
    }
    Some(hints)
}

fn references(def: &Def) -> Vec<&str> {
    // Character state files have priority over command/common fallbacks.
    let mut numbered = BTreeMap::<(u32, String), &str>::new();
    for s in def.sections.iter().filter(|s| s.name == "files") {
        for (_, row) in &s.lines {
            let Some((k, v)) = row.split_once('=') else {
                continue;
            };
            let key = k.trim().to_ascii_lowercase();
            let Some(suffix) = key.strip_prefix("st") else {
                continue;
            };
            let n = if suffix.is_empty() {
                0
            } else if let Ok(n) = suffix.parse::<u32>() {
                n.saturating_add(1)
            } else {
                continue;
            };
            numbered.insert((n, key), unquote(v));
        }
    }
    numbered
        .into_values()
        .chain(
            ["cmd", "cns", "stcommon"]
                .into_iter()
                .filter_map(|k| def.get("files", k)),
        )
        .filter(|v| !v.is_empty())
        .take(MAX_FILES)
        .collect()
}
fn has_variable_idle(def: &Def) -> bool {
    let Some(i) = def
        .sections
        .iter()
        .position(|s| state_number(&s.name) == Some(0))
    else {
        return false;
    };
    def.sections
        .iter()
        .skip(i + 1)
        .take_while(|s| state_controller(&s.name))
        .any(|s| {
            value(s, "type").is_some_and(|v| v.eq_ignore_ascii_case("changeanim"))
                && s.lines.iter().any(|(_, row)| {
                    let row = row.to_ascii_lowercase();
                    row.starts_with("trigger") && row.contains("var(")
                })
        })
}

pub(crate) fn discover(
    root: &Path,
    base: &Path,
    def: &Def,
    mut cancelled: impl FnMut() -> bool,
) -> Result<(Vec<i32>, bool), String> {
    let mut seen = BTreeSet::<PathBuf>::new();
    let mut total = 0usize;
    for reference in references(def) {
        if cancelled() {
            return Err("Cancelled".into());
        }
        let path = [base, root, &root.join("data")].into_iter().find_map(|b| {
            crate::catalog::resolve(root, b, reference)
                .ok()
                .filter(|p| p.is_file())
        });
        let Some(path) = path else {
            continue;
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        // Only inspect bounded local text; never decompress or execute scripts.
        let max = FILE_LIMIT.min(TOTAL_LIMIT.saturating_sub(total));
        if max == 0 {
            break;
        }
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if metadata.len() > max as u64 {
            continue;
        }
        let Ok(bytes) = read_bounded(&path, max) else {
            continue;
        };
        total += bytes.len();
        if bytes.contains(&0) {
            continue;
        }
        let script = Def::parse(&String::from_utf8_lossy(&bytes));
        if let Some(hints) = state_hints(&script) {
            return Ok((hints, has_variable_idle(&script)));
        }
    }
    Ok((vec![], false))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_one_entry_condition_and_duplicate_state_precedence() {
        let text = "[Statedef 0]\ntype=S\n[State 0, first]\ntype=ChangeAnim\ntriggerall=roundno = 1\ntrigger1=Anim != 12 && Anim != 5\ntrigger2=Anim = 5 && AnimTime = 0\nvalue=12\n[State 0, later]\ntype=ChangeAnim\ntriggerall=roundno = 2\ntrigger1=1\nvalue=13\n[Statedef 0]\nanim=98";
        assert_eq!(state_hints(&Def::parse(text)), Some(vec![12]));
    }
    #[test]
    fn literal_initial_and_unknown_guards_are_not_guessed() {
        let d = Def::parse(
            "[Statedef 0]\nanim=10\n[State 0, unknown]\ntype=ChangeAnim\ntrigger1=var(5) = 1\nvalue=77\n[State 0, false]\ntype=ChangeAnim\ntrigger1=1\ntrigger1=0\nvalue=78\n[State 0, unrelated]\ntype=ChangeAnim2\ntrigger1=1\nvalue=79\n[Statedef 1]\nanim=99",
        );
        assert_eq!(state_hints(&d), Some(vec![10]));
        assert_eq!(state_hints(&Def::parse("[Statedef 2]\nanim=99")), None);
    }
}
