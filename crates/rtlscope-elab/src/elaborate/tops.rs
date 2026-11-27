use super::*;

/// Every module nothing else instantiates.
///
/// A design usually has exactly one, which is its top. Several means the file
/// set holds more than one design — the ordinary case for a project folder,
/// where a dozen blocks each have their own bench — and a caller has to say
/// which one is meant. Offered rather than only complained about, so a window
/// can turn them into buttons instead of asking somebody to retype one.
///
/// In declaration order, which is the order they were written in.
pub fn candidate_tops(uir: &UDesign) -> Vec<String> {
    let mut instantiated = HashSet::new();
    for module in &uir.modules {
        collect_instantiated(&module.items, &mut instantiated);
    }
    uir.modules
        .iter()
        .filter(|module| !instantiated.contains(module.name.as_str()))
        .map(|module| module.name.clone())
        .collect()
}

/// Collects every module name instantiated anywhere in an item tree.
fn collect_instantiated<'a>(items: &'a [UItem], out: &mut HashSet<&'a str>) {
    for item in items {
        match item {
            UItem::Inst { inst } => {
                out.insert(inst.module_name.as_str());
            }
            UItem::GenerateFor { body, .. } => collect_instantiated(body, out),
            UItem::GenerateIf { then_items, else_items, .. } => {
                collect_instantiated(then_items, out);
                collect_instantiated(else_items, out);
            }
            UItem::GenerateBlock { items, .. } => collect_instantiated(items, out),
            _ => {}
        }
    }
}

/// Gives every module the shortest name that still tells it apart.
///
/// A module elaborated once keeps its plain name, however many parameters it
/// has. Only when the same module was elaborated with *different* bindings does
/// it need a suffix, and then only the parameters that actually differ go in
/// it: `params_sub$W=16` and `params_sub$W=8`.
///
/// Measured on a real design, naming by every parameter produced a
/// 408-character label for a module that had no twin to be told apart from.
/// The full values are in `Module::params` either way, so nothing is lost.
pub(super) fn name_specialisations(modules: &mut Arena<Module>) {
    // base name -> the parameter bindings each specialisation was built with
    let mut groups: HashMap<String, Vec<Vec<(String, i64)>>> = HashMap::new();
    for module in modules.iter() {
        groups.entry(module.base_name.clone()).or_default().push(bindings_of(module));
    }

    // Within a group, the parameters worth naming are the ones that vary.
    let distinguishing: HashMap<String, Vec<String>> = groups
        .iter()
        .map(|(base, all)| {
            if all.len() < 2 {
                return (base.clone(), Vec::new());
            }
            let first = &all[0];
            let names = first
                .iter()
                .filter(|(name, value)| {
                    all.iter().any(|other| other.iter().any(|(n, v)| n == name && v != value))
                })
                .map(|(name, _)| name.clone())
                .collect();
            (base.clone(), names)
        })
        .collect();

    for module in modules.iter_mut() {
        let Some(names) = distinguishing.get(&module.base_name) else { continue };
        if names.is_empty() {
            module.name = module.base_name.clone();
            continue;
        }
        let suffix: Vec<String> = module
            .params
            .iter()
            .filter(|param| names.contains(&param.name))
            .map(|param| format!("{}={}", param.name, param.value))
            .collect();
        module.name = if suffix.is_empty() {
            module.base_name.clone()
        } else {
            format!("{}${}", module.base_name, suffix.join(","))
        };
    }
}

/// The overridable parameter values a module was elaborated with.
fn bindings_of(module: &Module) -> Vec<(String, i64)> {
    module
        .params
        .iter()
        .filter(|param| !param.is_local)
        .map(|param| (param.name.clone(), param.value))
        .collect()
}

/// The name a module is built with, before [`name_specialisations`] shortens
/// it. Unique by construction, since the key is what made it a distinct module.
pub(super) fn specialised_name(base: &str, key: &SpecKey) -> String {
    if key.1.is_empty() {
        return base.to_string();
    }
    let bindings: Vec<String> =
        key.1.iter().map(|(name, value)| format!("{name}={value}")).collect();
    format!("{base}${}", bindings.join(","))
}
