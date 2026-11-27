use super::*;

/// Parses and lowers a set of files into one unresolved design.
///
/// Files are independent: a file that fails to parse produces an error
/// diagnostic and the rest still load. `sv-parser` has no error recovery, so a
/// single syntax error costs the whole file — but not the whole run.
/// Stack for the thread that parses and lowers.
///
/// `sv-parser` is a recursive-descent parser, and the depth it reaches follows
/// the *expression* nesting rather than the file size. The main thread's stack
/// is not enough: on a real 41-file design, 25 of the files overflowed it
/// and aborted the process — no error to catch, the process simply dies — and
/// none of them used an exotic construct.
///
/// Measured on an 8 MB thread those same files parse, but a single expression
/// of 800 `+` terms still overflows while 400 survives. Real RTL sits between
/// those, so 8 MB is not headroom, it is luck. 256 MB is reserved address
/// space, not committed memory — untouched unless the parser descends that far
/// — so the margin costs nothing.
///
/// The thread wraps lowering as well as parsing, because lowering an expression
/// recurses as deep as parsing it did, and so does dropping its tree.
pub(super) const PARSE_STACK: usize = 256 * 1024 * 1024;

/// The most threads parsing at once.
///
/// `sv-parser` is slow — around half a millisecond a line — and was most of
/// the time a large design took to open, one file after another on one core.
/// Files parse independently, so they parse side by side; lowering stays on
/// one thread and takes them in the order given, so the design that comes out
/// is the one a single thread would have built. Capped, because each worker
/// holds a tree that is many times its source until lowering catches up.
pub(super) const PARSE_WORKERS: usize = 8;

pub fn lower_files(paths: &[PathBuf], options: &ParseOptions) -> (UDesign, Diagnostics) {
    let paths = paths.to_vec();
    let options = options.clone();

    std::thread::Builder::new()
        .name("rtlscope-parse".to_string())
        .stack_size(PARSE_STACK)
        .spawn(move || lower_files_on_this_thread(&paths, &options))
        .expect("spawning the parser thread")
        .join()
        .expect("the parser thread panicked")
}

fn lower_files_on_this_thread(paths: &[PathBuf], options: &ParseOptions) -> (UDesign, Diagnostics) {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(PARSE_WORKERS)
        .min(paths.len());
    let next = AtomicUsize::new(0);
    let (sender, receiver) = std::sync::mpsc::channel();

    let mut lowerer = Lowerer::new();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let sender = sender.clone();
            let next = &next;
            std::thread::Builder::new()
                .name("rtlscope-parse-worker".to_string())
                .stack_size(PARSE_STACK)
                .spawn_scoped(scope, move || {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = paths.get(index) else { break };
                        // A file that is not there is not a syntax error, and
                        // saying so saves the reader looking for a typo that is
                        // not in the file.
                        let parsed = path.is_file().then(|| parse_file(path, options));
                        if sender.send((index, parsed)).is_err() {
                            break;
                        }
                    }
                })
                .expect("spawning a parser thread");
        }
        drop(sender);

        // Taken in order however they finish: a file that finishes early waits
        // here until every file before it has been lowered.
        let mut early = BTreeMap::new();
        let mut wanted = 0;
        for (index, parsed) in receiver {
            early.insert(index, parsed);
            while let Some(parsed) = early.remove(&wanted) {
                match parsed {
                    None => lowerer.diags.push(Diag::error(
                        DiagCode::FileUnreadable,
                        format!("{}: no such file", paths[wanted].display()),
                    )),
                    Some(Ok(parsed)) => lowerer.add_file(&parsed),
                    Some(Err(error)) => lowerer.add_parse_error(&error),
                }
                wanted += 1;
            }
        }
    });
    lowerer.finish()
}

/// A written name only when it says something the read name does not.
pub(super) fn differing(written: Option<String>, name: &str) -> Option<String> {
    written.filter(|written| written != name)
}

pub(super) fn note_written_in(map: &SourceMap, items: &mut [UItem]) {
    for item in items {
        match item {
            UItem::Net { net } => net.written = differing(map.written_at(net.span), &net.name),
            UItem::Inst { inst } => inst.written = differing(map.written_at(inst.span), &inst.name),
            UItem::Param { param } => {
                param.written = differing(map.written_at(param.span), &param.name)
            }
            UItem::TypedefEnum { members, .. } => {
                for member in members {
                    member.written = differing(map.written_at(member.span), &member.name);
                }
            }
            UItem::TypedefStruct { members, .. } => {
                for member in members {
                    member.written = differing(map.written_at(member.span), &member.name);
                }
            }
            UItem::GenerateFor { body, .. } => note_written_in(map, body),
            UItem::GenerateIf { then_items, else_items, .. } => {
                note_written_in(map, then_items);
                note_written_in(map, else_items);
            }
            UItem::GenerateBlock { items, .. } => note_written_in(map, items),
            _ => {}
        }
    }
}

/// Puts a generic's arguments back on its written name.
///
/// Veryl writes one SystemVerilog module per way a generic module is used, and
/// names each after the whole: `Module55A::<Module55B>` becomes
/// `prj___Module55A__Module55B`. The written name found at the declaration is
/// `Module55A` for all of them, which would leave the reader three modules
/// with one name. The tail of the read name says which is which, so it is
/// spelled back the way the author would: `Module55A::<Module55B>`. Nested
/// arguments lose their own brackets — `Module55I::<Package55, 8, 16>` for
/// what was `Module55I::<Package55::<8, 16>>` — which is a name a reader can
/// still recognise, and a guess this does not make.
pub(super) fn decode_generic(read: &str, written: String) -> String {
    let marker = format!("___{written}__");
    let Some(at) = read.find(&marker) else { return written };
    let args: Vec<&str> =
        read[at + marker.len()..].split("__").filter(|arg| !arg.is_empty()).collect();
    if args.is_empty() {
        return written;
    }
    format!("{written}::<{}>", args.join(", "))
}

#[cfg(test)]
mod written_name_tests {
    use super::{decode_generic, differing};

    /// Veryl names one module per way a generic is used; the written name is
    /// the generic's, so its arguments are put back from the read name's tail.
    #[test]
    fn a_generic_gets_its_arguments_back() {
        assert_eq!(
            decode_generic("veryl_testcase___Module55A__Module55B", "Module55A".into()),
            "Module55A::<Module55B>"
        );
        assert_eq!(
            decode_generic("prj___Module55I____Package55__8__16", "Module55I".into()),
            "Module55I::<Package55, 8, 16>",
            "nested arguments keep their names, not their brackets"
        );
        assert_eq!(decode_generic("lights_Control", "Control".into()), "Control", "not a generic");
        assert_eq!(decode_generic("prj___X__", "X".into()), "X", "a tail with nothing in it");
    }

    #[test]
    fn a_name_that_did_not_change_is_not_repeated() {
        assert_eq!(differing(Some("i_rst".into()), "i_rst_n"), Some("i_rst".into()));
        assert_eq!(differing(Some("i_start".into()), "i_start"), None);
        assert_eq!(differing(None, "x"), None);
    }
}
