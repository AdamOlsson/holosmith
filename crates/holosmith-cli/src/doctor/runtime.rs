//! Doctor's runtime-catalogue check: the machine's `[runtimes]` mapping and each project's logical request.

use holosmith_core::runtime::{DEFAULT_RUNTIME, RuntimeCatalog, RuntimeName};

use super::{Check, Depth, Finding, Machine, catalogue_problem, not_measured, project_entries};
use crate::config::Config;

/// Findings for configured runtime mappings and project runtime declarations.
///
/// A machine with no non-default mapping and no project naming a runtime produces no line, so a plain `runc`
/// machine's report stays the same list. A configured mapping is checked against the daemon's runtime list; a
/// project request not mapped by `[runtimes]` is an immediate refusal that needs no daemon. A missing mapping or
/// unavailable runtime is information in `--quick` and a failure in `--full` (ADR-0193 D4).
pub fn findings(
    config: &Config,
    machine: &dyn Machine,
    docker_ok: bool,
    because: &str,
    depth: Depth,
) -> Vec<Finding> {
    let catalog = RuntimeCatalog::from_config(config);
    let mut findings = Vec::new();
    let configured: Vec<(RuntimeName, String)> = config
        .runtimes
        .iter()
        .filter(|(logical, host)| {
            !(logical.as_str() == DEFAULT_RUNTIME && host.as_str() == DEFAULT_RUNTIME)
        })
        .map(|(logical, host)| (logical.clone(), host.clone()))
        .collect();

    if !configured.is_empty() {
        match machine.runtimes() {
            Ok(available) => {
                for (logical, host) in &configured {
                    match catalog.resolve_available(Some(logical.as_str()), &available) {
                        Ok(_) => findings.push(Finding::pass(
                            Check::Runtime,
                            format!(
                                "runtime `{}` maps to Docker runtime `{host}`, which the daemon offers",
                                logical.as_str()
                            ),
                        )),
                        Err(error) => findings.push(catalogue_problem(
                            depth,
                            Check::Runtime,
                            format!(
                                "{}; install the runtime with Docker or change `{}` under [runtimes]",
                                error.sentence,
                                logical.as_str()
                            ),
                        )),
                    }
                }
            }
            Err(error) => {
                let what = format!(
                    "whether the configured runtimes ({}) are offered by Docker",
                    configured
                        .iter()
                        .map(|(logical, host)| format!("{} = {host:?}", logical.as_str()))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                let reason = if docker_ok {
                    format!("the daemon did not answer its runtime list ({error})")
                } else {
                    because.to_string()
                };
                findings.push(Finding::unknown(
                    Check::Runtime,
                    not_measured(&what, &reason),
                ));
            }
        }
    }

    for (project, root) in project_entries(config) {
        let Ok(file) = holosmith_core::project::read(&root) else {
            continue;
        };
        let mut requested: Vec<RuntimeName> = Vec::new();
        if let Some(runtime) = file.session.runtime.clone() {
            requested.push(runtime);
        }
        for companion in &file.companions {
            if let Some(runtime) = companion.runtime.clone() {
                requested.push(runtime);
            }
        }
        requested.sort();
        requested.dedup();
        for runtime in requested {
            if catalog.resolve(Some(runtime.as_str())).is_err() {
                findings.push(catalogue_problem(
                    depth,
                    Check::Runtime,
                    format!(
                        "project `{project}` requests runtime `{}`, which the machine's [runtimes] does not map: add `{} = \"<docker-runtime>\"` under [runtimes]",
                        runtime.as_str(),
                        runtime.as_str()
                    ),
                ));
            }
        }
    }
    findings
}
