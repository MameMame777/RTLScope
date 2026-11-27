//! A machine's state register, found in a recording, and what it did there.

use rtlscope_analyse::fsm::{self, Fsm, Recorded};

use crate::{Dump, WaveError};

/// The variables in the dump that could be this machine's register: those
/// named like it, the instances of its own module first (a path usually has
/// the module or its instance in it).
pub fn candidates(dump: &Dump, machine: &Fsm) -> Vec<String> {
    let suffix = format!(".{}", machine.state_name);
    let mut found: Vec<String> = dump
        .vars()
        .filter(|(name, _)| name.ends_with(&suffix) || *name == machine.state_name)
        .map(|(name, _)| name.to_string())
        .collect();
    found.sort_by_key(|name| !name.contains(&machine.module_name));
    found
}

/// What the machine did in the recording, read off `signal` — or off the
/// first candidate when none is named. `None` when the dump has no such
/// register.
pub fn record(
    dump: &mut Dump,
    machine: &Fsm,
    signal: Option<&str>,
) -> Result<Option<(String, Recorded)>, WaveError> {
    let Some(name) =
        signal.map(str::to_string).or_else(|| candidates(dump, machine).into_iter().next())
    else {
        return Ok(None);
    };
    let Some(var) = dump.find(&name) else { return Ok(None) };
    dump.load(&[var])?;
    let values: Vec<Option<u64>> = dump.changes(var)?.map(|(_, held)| held.as_u64()).collect();
    Ok(Some((name, fsm::recorded(machine, values))))
}

/// The state the register held at a moment.
pub fn state_at(dump: &mut Dump, machine: &Fsm, signal: &str, time: u64) -> Option<String> {
    let var = dump.find(signal)?;
    dump.load(&[var]).ok()?;
    let value = dump.value_at(var, time).ok()??.as_u64()?;
    machine
        .states
        .iter()
        .find(|s| i64::try_from(value).ok() == Some(s.value))
        .map(|s| s.name.clone())
}
