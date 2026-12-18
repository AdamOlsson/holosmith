//! Docker Compose CLI adapter: the version question doctor asks.

use std::path::Path;

use super::process::Process;

/// `docker compose version`.
pub fn version_arguments() -> Vec<String> {
    vec!["compose".to_string(), "version".to_string()]
}

/// Ask `docker compose version`, returning its version sentence or the refusal sentence.
pub fn check(process: &dyn Process, docker: &Path) -> Result<String, String> {
    let arguments = version_arguments();
    let output = process.run(docker, &arguments).map_err(|error| {
        format!("{error}: install the Docker Compose plugin so the Compose deployment can run")
    })?;
    if output.success() {
        let sentence = output
            .stdout
            .lines()
            .chain(output.stderr.lines())
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "`docker compose version` answered zero".to_string());
        return Ok(sentence);
    }
    Err(format!(
        "`{} {}` answered {}: install the Docker Compose plugin (the `docker compose` CLI) so the controller and \
         broker services can run",
        docker.display(),
        arguments.join(" "),
        output.sentence()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::process::{Output, Scripted};

    #[test]
    fn compose_version_is_a_pass_when_the_child_answers_zero_and_a_fail_with_the_plugin_fix() {
        let ok = Scripted::new(|_, _| {
            Ok(Output {
                status: 0,
                stdout: "Docker Compose version v5.6.1\n".to_string(),
                stderr: String::new(),
            })
        });
        let sentence = check(&ok, Path::new("docker")).expect("compose answered");
        assert!(sentence.contains("Docker Compose version"), "{sentence}");

        let absent = Scripted::new(|_, _| {
            Ok(Output {
                status: 1,
                stdout: String::new(),
                stderr: "docker: 'compose' is not a docker command.\n".to_string(),
            })
        });
        let sentence = check(&absent, Path::new("docker")).expect_err("no compose plugin");
        assert!(sentence.contains("Docker Compose plugin"), "{sentence}");
        assert!(sentence.contains("docker compose"), "{sentence}");
    }
}
