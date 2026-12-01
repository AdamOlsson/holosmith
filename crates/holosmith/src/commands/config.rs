//! `holosmith config validate`, `show`, `get` and `edit`.
//!
//! Config problems go to stderr in file order with a count; only a clean run writes to
//! stdout, and it writes the whole document at once, so stdout never holds half a file. That
//! alone does not make `config show > config.toml` safe — the shell truncates the target
//! *before* this binary runs — so write beside the file and move it into place:
//! `config show > config.toml.tmp && mv config.toml.tmp config.toml`. Tool errors keep the
//! `holosmith: ` prefix and the command that failed.
//!
//! `get` is the one-line form a script reads: one key's resolved value, and an exit code that says whether the name
//! was a key at all. It resolves nothing itself — [`crate::config::resolved`] reads the value the same pass that
//! `show` renders, so the two can never disagree about a machine.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::cli::ConfigAction;
use crate::config::{
    Config, ConfigPath, ConfigSource, Editor, LoadError, LoadedConfig, Problems, Resolved,
    render_show, resolved, validate_text,
};

pub fn run(action: ConfigAction, named: Option<PathBuf>) -> ExitCode {
    match action {
        ConfigAction::Validate => validate(named),
        ConfigAction::Show => show(named),
        ConfigAction::Get { key } => get(named, &key),
        ConfigAction::Edit => edit(named),
    }
}

fn validate(named: Option<PathBuf>) -> ExitCode {
    match Config::load(named) {
        Ok(loaded) => {
            match loaded.source {
                ConfigSource::File => println!("config valid: {}", loaded.path.display()),
                ConfigSource::Defaults => {
                    println!(
                        "config valid: {} (no file, defaults)",
                        loaded.path.display()
                    );
                }
            }
            ExitCode::SUCCESS
        }
        Err(LoadError::Invalid(problems)) => report(&problems),
        Err(error) => tool_error("validate", error),
    }
}

fn show(named: Option<PathBuf>) -> ExitCode {
    match Config::load(named) {
        Ok(loaded) => match render_show(&loaded) {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(error) => tool_error("show", error),
        },
        Err(LoadError::Invalid(problems)) => report(&problems),
        Err(error) => tool_error("show", error),
    }
}

fn edit(named: Option<PathBuf>) -> ExitCode {
    // The editor first: with none set there is no point writing a file the operator cannot
    // open. Then create a missing file (either origin) and let the editor own it.
    let editor = match Editor::from_env() {
        Ok(editor) => editor,
        Err(error) => return tool_error("edit", error),
    };
    let path = ConfigPath::resolve(named);
    if !path.path.exists()
        && let Err(detail) = create(&path.path)
    {
        return tool_error("edit", detail);
    }
    match editor.run(&path.path) {
        Ok(0) => {}
        Ok(code) => {
            // `1` for every failure this command can have, so `2` stays clap's usage code:
            // `vim` exits 2 for a failed save, and a failed save is not a usage error. The
            // editor's own number is in the message instead.
            eprintln!("holosmith: config edit: editor exited with status {code}");
            return ExitCode::FAILURE;
        }
        Err(error) => return tool_error("edit", error),
    }
    // Re-read what was saved. The story never reverts or reformats the operator's file:
    // a save that does not validate is reported as it stands.
    match fs::read_to_string(&path.path) {
        Ok(text) => match validate_text(&path.path, &text) {
            Ok(_) => {
                println!("config valid: {}", path.path.display());
                ExitCode::SUCCESS
            }
            Err(problems) => report(&problems),
        },
        Err(error) => tool_error(
            "edit",
            format!("cannot read {}: {error}", path.path.display()),
        ),
    }
}

/// Write the resolved defaults where the editor expects a file, with the header comments
/// `config show` prints. Never creates a directory.
fn create(path: &Path) -> Result<(), String> {
    if let Some(directory) = path.parent()
        && !directory.as_os_str().is_empty()
        && !directory.is_dir()
    {
        return Err(format!("no such directory: {}", directory.display()));
    }
    let text = render_show(&LoadedConfig::defaults(path)).map_err(|error| error.to_string())?;
    fs::write(path, text).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// One key's resolved value, one line on stdout.
///
/// The ways a name can fail to answer are two codes, because a script's caller acts on them differently: `2` is a name
/// the config file may not hold — a typo, and the code clap already uses for a command line that could never have
/// worked — and `1` is a config file with a problem in it, which is every other `config` verb's failure.
///
/// An unset optional is `2` as well and says so in its own sentence: it is a name that *is* a key, so calling it
/// unknown would be wrong, and it is not a value a script can use either, so `0` with an empty line would be a silent
/// empty string where a mistake belongs.
fn get(named: Option<PathBuf>, key: &str) -> ExitCode {
    let loaded = match Config::load(named) {
        Ok(loaded) => loaded,
        Err(LoadError::Invalid(problems)) => return report(&problems),
        Err(error) => return tool_error("get", error),
    };
    match resolved(&loaded.config, key) {
        Ok(Resolved::Value(value)) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Ok(Resolved::Unset) => {
            eprintln!(
                "holosmith: config get: {key} is a key this config may hold and is not set, so there is no value \
                 to print"
            );
            ExitCode::from(2)
        }
        Ok(Resolved::Unknown) => {
            eprintln!(
                "holosmith: config get: {key} is not a config key: `holosmith config show` prints every one of \
                 them, with its resolved value"
            );
            ExitCode::from(2)
        }
        Err(error) => tool_error("get", error),
    }
}

fn report(problems: &Problems) -> ExitCode {
    eprint!("{problems}");
    ExitCode::FAILURE
}

fn tool_error(action: &str, detail: impl std::fmt::Display) -> ExitCode {
    eprintln!("holosmith: config {action}: {detail}");
    ExitCode::FAILURE
}
