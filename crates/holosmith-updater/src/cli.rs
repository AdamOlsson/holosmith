//! Pure argv parsing for `holosmith-updater --apply`.

use std::ffi::OsStr;
use std::path::PathBuf;

pub const USAGE: &str =
    "usage: holosmith-updater --apply [--deploy-root <dir>] [--update-dir <dir>] [--config <file>]";

/// The parsed invocation: `--apply` is required, and the path flags are optional defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub apply: bool,
    pub deploy_root: Option<PathBuf>,
    pub update_dir: Option<PathBuf>,
    pub config: Option<PathBuf>,
}

/// Parse arguments after the program name. Flags may appear in any order; a repeated `--apply` is harmless, while a
/// repeated path flag is refused so neither value can silently win.
pub fn parse_args<I, S>(arguments: I) -> Result<Options, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut options = Options {
        apply: false,
        deploy_root: None,
        update_dir: None,
        config: None,
    };
    let mut arguments = arguments
        .into_iter()
        .map(|argument| argument.as_ref().to_os_string());
    while let Some(argument) = arguments.next() {
        let word = argument.as_os_str();
        if word == OsStr::new("--apply") {
            options.apply = true;
        } else if word == OsStr::new("--deploy-root") {
            if options.deploy_root.is_some() {
                return Err("--deploy-root was given more than once".to_string());
            }
            let value = arguments
                .next()
                .ok_or_else(|| "--deploy-root needs a path".to_string())?;
            options.deploy_root = Some(PathBuf::from(value));
        } else if word == OsStr::new("--update-dir") {
            if options.update_dir.is_some() {
                return Err("--update-dir was given more than once".to_string());
            }
            let value = arguments
                .next()
                .ok_or_else(|| "--update-dir needs a path".to_string())?;
            options.update_dir = Some(PathBuf::from(value));
        } else if word == OsStr::new("--config") {
            if options.config.is_some() {
                return Err("--config was given more than once".to_string());
            }
            let value = arguments
                .next()
                .ok_or_else(|| "--config needs a path".to_string())?;
            options.config = Some(PathBuf::from(value));
        } else {
            return Err(format!("unknown argument {}", argument.to_string_lossy()));
        }
    }
    if !options.apply {
        return Err("--apply is required".to_string());
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_alone_is_accepted_with_defaults() {
        let options = parse_args(["--apply"]).expect("--apply");
        assert_eq!(
            options,
            Options {
                apply: true,
                deploy_root: None,
                update_dir: None,
                config: None,
            }
        );
    }

    #[test]
    fn path_flags_are_optional_in_any_order() {
        let options = parse_args([
            "--config",
            "/tmp/config.toml",
            "--update-dir",
            "/tmp/update",
            "--apply",
            "--deploy-root",
            "/tmp/deploy",
        ])
        .expect("flags in any order");
        assert_eq!(options.deploy_root, Some(PathBuf::from("/tmp/deploy")));
        assert_eq!(options.update_dir, Some(PathBuf::from("/tmp/update")));
        assert_eq!(options.config, Some(PathBuf::from("/tmp/config.toml")));
        assert!(options.apply);
    }

    #[test]
    fn repeated_apply_is_idempotent() {
        let options = parse_args(["--apply", "--apply"]).expect("repeated apply");
        assert!(options.apply);
    }

    #[test]
    fn missing_apply_no_args_unknown_flag_and_positional_are_refused() {
        assert!(parse_args(Vec::<String>::new()).is_err());
        assert!(parse_args(["--deploy-root", "/deploy"]).is_err());
        assert!(parse_args(["--apply", "--what"]).is_err());
        assert!(parse_args(["--apply", "extra"]).is_err());
    }

    #[test]
    fn missing_option_values_are_refused() {
        let error = parse_args(["--apply", "--deploy-root"]).expect_err("missing deploy value");
        assert!(error.contains("--deploy-root"), "{error}");
        let error = parse_args(["--apply", "--update-dir"]).expect_err("missing update value");
        assert!(error.contains("--update-dir"), "{error}");
        let error = parse_args(["--apply", "--config"]).expect_err("missing config value");
        assert!(error.contains("--config"), "{error}");
    }

    #[test]
    fn repeated_path_options_are_refused() {
        let error = parse_args(["--apply", "--deploy-root", "one", "--deploy-root", "two"])
            .expect_err("repeated deploy root");
        assert!(error.contains("--deploy-root"), "{error}");
        let error = parse_args(["--apply", "--update-dir", "one", "--update-dir", "two"])
            .expect_err("repeated update dir");
        assert!(error.contains("--update-dir"), "{error}");
        let error = parse_args(["--apply", "--config", "one", "--config", "two"])
            .expect_err("repeated config");
        assert!(error.contains("--config"), "{error}");
    }

    #[test]
    fn usage_names_the_config_flag() {
        assert!(USAGE.contains("[--config <file>]"), "{USAGE}");
    }
}
