//! In-memory Docker adapter for policy and container tests.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::{BuildImageAnswer, BuildImageRequest, ContainerState, Docker, DockerError, OneshotRun};

/// One recorded adapter call, in the shape the broker asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockerCall {
    CreateContainer {
        name: String,
        arguments: Vec<String>,
    },
    StartContainer {
        name: String,
    },
    StartAttached {
        name: String,
    },
    RemoveContainer {
        name: String,
    },
    StopContainer {
        name: String,
    },
    ListContainers {
        prefix: String,
    },
    CreateNetwork {
        name: String,
        internal: bool,
    },
    RemoveNetwork {
        name: String,
    },
    JoinNetwork {
        network: String,
        container: String,
        alias: String,
    },
    LeaveNetwork {
        network: String,
        container: String,
    },
    ListNetworks {
        prefix: String,
    },
    RunDetached {
        name: String,
        arguments: Vec<String>,
    },
    RunEphemeral {
        arguments: Vec<String>,
    },
    RunOneshot {
        arguments: Vec<String>,
    },
    BuildImage {
        tag: String,
        log: Option<PathBuf>,
    },
}

#[derive(Debug, Default)]
struct FakeNetwork {
    internal: bool,
    gateway: Option<String>,
    attachments: BTreeMap<String, String>,
}

#[derive(Debug)]
struct FakeState {
    images: BTreeSet<String>,
    labels: BTreeMap<String, BTreeMap<String, String>>,
    containers: BTreeMap<String, bool>,
    networks: BTreeMap<String, FakeNetwork>,
    calls: Vec<DockerCall>,
    build_requests: Vec<BuildImageRequest>,
    next_error: Option<String>,
    next_create_errors: VecDeque<(String, Option<bool>)>,
    create_attempts: usize,
    next_remove_error: Option<String>,
    next_image_error: Option<String>,
    next_detached_error: Option<(String, Option<bool>)>,
    run_detached_delay: Duration,
    next_build_failure: Option<String>,
    arch: String,
    image_pi: BTreeMap<String, String>,
    image_subagents: BTreeMap<String, bool>,
    image_probe_calls: usize,
    attach_code: i32,
    ephemeral_output: String,
    oneshot_code: i32,
    oneshot_output: String,
    oneshot_timeout: bool,
    next_oneshot_error: Option<String>,
    runtimes: BTreeSet<String>,
    device_overrides: BTreeMap<PathBuf, bool>,
}

impl Default for FakeState {
    fn default() -> Self {
        Self {
            images: BTreeSet::new(),
            labels: BTreeMap::new(),
            containers: BTreeMap::new(),
            networks: BTreeMap::new(),
            calls: Vec::new(),
            build_requests: Vec::new(),
            next_error: None,
            next_create_errors: VecDeque::new(),
            create_attempts: 0,
            next_remove_error: None,
            next_image_error: None,
            next_detached_error: None,
            run_detached_delay: Duration::ZERO,
            next_build_failure: None,
            arch: "amd64".to_string(),
            image_pi: BTreeMap::new(),
            image_subagents: BTreeMap::new(),
            image_probe_calls: 0,
            attach_code: 0,
            ephemeral_output: String::new(),
            oneshot_code: 0,
            oneshot_output: String::new(),
            oneshot_timeout: false,
            next_oneshot_error: None,
            runtimes: BTreeSet::from(["runc".to_string()]),
            device_overrides: BTreeMap::new(),
        }
    }
}

/// The in-memory fake Docker adapter. Clones share one state.
#[derive(Debug, Clone, Default)]
pub struct FakeDocker {
    state: Arc<Mutex<FakeState>>,
}

impl FakeDocker {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Give the fake an existing image.
    pub fn insert_image(&self, image: &str) {
        self.lock().images.insert(image.to_string());
    }

    /// Give the fake an existing network.
    pub fn insert_network(&self, name: &str, internal: bool) {
        self.lock().networks.insert(
            name.to_string(),
            FakeNetwork {
                internal,
                gateway: None,
                attachments: BTreeMap::new(),
            },
        );
    }

    /// Give the fake an existing container, running or stopped.
    pub fn insert_container(&self, name: &str, running: bool) {
        self.lock().containers.insert(name.to_string(), running);
    }

    pub fn set_image_labels(&self, image: &str, labels: BTreeMap<String, String>) {
        self.lock().labels.insert(image.to_string(), labels);
    }

    /// Set the daemon architecture the fake reports for image builds.
    pub fn set_arch(&self, arch: &str) {
        self.lock().arch = arch.to_string();
    }

    /// Replace the host runtimes the fake daemon reports.
    pub fn set_runtimes<I, S>(&self, names: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.lock().runtimes = names.into_iter().map(Into::into).collect();
    }

    /// Add one host runtime to the fake daemon's list.
    pub fn insert_runtime(&self, name: &str) {
        self.lock().runtimes.insert(name.to_string());
    }

    /// Answer a device path's presence without touching the host filesystem (a fake device filesystem).
    pub fn set_device_present(&self, path: impl Into<PathBuf>, present: bool) {
        self.lock().device_overrides.insert(path.into(), present);
    }

    pub fn set_gateway(&self, network: &str, gateway: Option<String>) {
        if let Some(entry) = self.lock().networks.get_mut(network) {
            entry.gateway = gateway;
        } else {
            let entry = FakeNetwork {
                gateway,
                ..FakeNetwork::default()
            };
            self.lock().networks.insert(network.to_string(), entry);
        }
    }

    /// Make the next mutating container/network call fail with `message`.
    pub fn fail_next(&self, message: &str) {
        self.lock().next_error = Some(message.to_string());
    }

    /// Make the next `create_container` call fail with `message` without consuming `fail_next`; `leaving`
    /// optionally inserts a container of that running state before the error, as a partially created container
    /// would.
    pub fn fail_next_create(&self, message: &str, leaving: Option<bool>) {
        self.lock()
            .next_create_errors
            .push_back((message.to_string(), leaving));
    }

    /// How many `create_container` calls the broker made, including failed attempts.
    pub fn create_attempts(&self) -> usize {
        self.lock().create_attempts
    }

    /// Make the next `remove_container` call fail with `message` without consuming `fail_next`.
    pub fn fail_next_remove(&self, message: &str) {
        self.lock().next_remove_error = Some(message.to_string());
    }

    /// Make the next `image_exists` call fail with `message` without consuming `fail_next`.
    pub fn fail_next_image_exists(&self, message: &str) {
        self.lock().next_image_error = Some(message.to_string());
    }

    /// Make the next `run_detached` call fail with `message`; `leaving` optionally inserts a container of that
    /// running state before the error, as a racing competitor or a partially started launch would.
    pub fn fail_next_run_detached(&self, message: &str, leaving: Option<bool>) {
        self.lock().next_detached_error = Some((message.to_string(), leaving));
    }

    /// Pause `run_detached` before it records the container, widening a concurrency window for a test.
    pub fn set_run_detached_delay(&self, delay: Duration) {
        self.lock().run_detached_delay = delay;
    }

    /// Make the next image build fail, returning `text` as its captured output.
    pub fn fail_build(&self, text: &str) {
        self.lock().next_build_failure = Some(text.to_string());
    }

    pub fn calls(&self) -> Vec<DockerCall> {
        self.lock().calls.clone()
    }

    pub fn clear_calls(&self) {
        self.lock().calls.clear();
    }

    pub fn build_requests(&self) -> Vec<BuildImageRequest> {
        self.lock().build_requests.clone()
    }

    pub fn container_exists(&self, name: &str) -> bool {
        self.lock().containers.contains_key(name)
    }

    pub fn container_running(&self, name: &str) -> bool {
        self.lock().containers.get(name).copied().unwrap_or(false)
    }

    pub fn network_exists(&self, name: &str) -> bool {
        self.lock().networks.contains_key(name)
    }

    pub fn network_internal(&self, name: &str) -> Option<bool> {
        self.lock().networks.get(name).map(|entry| entry.internal)
    }

    pub fn attachments(&self, network: &str) -> BTreeMap<String, String> {
        self.lock()
            .networks
            .get(network)
            .map(|entry| entry.attachments.clone())
            .unwrap_or_default()
    }

    pub fn image_exists(&self, image: &str) -> bool {
        self.lock().images.contains(image)
    }

    /// How many image-fact probes (`image_pi_version` and `image_has_subagents`) the broker made.
    pub fn image_probe_calls(&self) -> usize {
        self.lock().image_probe_calls
    }

    /// Configure the pi version an image answers with.
    pub fn set_image_pi(&self, image: &str, version: &str) {
        self.lock()
            .image_pi
            .insert(image.to_string(), version.to_string());
    }

    /// Configure whether an image carries the delegation extension.
    pub fn set_image_subagents(&self, image: &str, present: bool) {
        self.lock()
            .image_subagents
            .insert(image.to_string(), present);
    }

    /// Configure the exit code an attached container reports.
    pub fn set_attach_exit(&self, code: i32) {
        self.lock().attach_code = code;
    }

    /// Configure the stdout one `run_ephemeral` helper reports.
    pub fn set_ephemeral_output(&self, text: &str) {
        self.lock().ephemeral_output = text.to_string();
    }

    /// Configure the exit code one `run_oneshot` run reports.
    pub fn set_oneshot_code(&self, code: i32) {
        self.lock().oneshot_code = code;
    }

    /// Configure the bounded output one `run_oneshot` run reports.
    pub fn set_oneshot_output(&self, text: &str) {
        self.lock().oneshot_output = text.to_string();
    }

    /// Make the next `run_oneshot` call fail with `message` without consuming `fail_next`.
    pub fn fail_next_oneshot(&self, message: &str) {
        self.lock().next_oneshot_error = Some(message.to_string());
    }

    /// Make `run_oneshot` report its bound expiring (`Ok(None)`).
    pub fn set_oneshot_timeout(&self, timeout: bool) {
        self.lock().oneshot_timeout = timeout;
    }

    /// The arguments of the first `run_oneshot` call, if one was recorded.
    pub fn run_oneshot_args(&self) -> Option<Vec<String>> {
        self.calls().into_iter().find_map(|call| match call {
            DockerCall::RunOneshot { arguments } => Some(arguments),
            _ => None,
        })
    }

    fn take_error(
        &self,
        state: &mut FakeState,
        operation: &'static str,
    ) -> Result<(), DockerError> {
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new(operation, sentence));
        }
        Ok(())
    }
}

impl Docker for FakeDocker {
    fn ping(&self) -> Result<(), DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("ping", sentence));
        }
        Ok(())
    }

    fn create_container(&self, name: &str, run_args: &[String]) -> Result<(), DockerError> {
        let mut state = self.lock();
        state.create_attempts += 1;
        if let Some((sentence, leaving)) = state.next_create_errors.pop_front() {
            if let Some(running) = leaving {
                state.containers.insert(name.to_string(), running);
            }
            return Err(DockerError::new("create container", sentence));
        }
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("create container", sentence));
        }
        state.calls.push(DockerCall::CreateContainer {
            name: name.to_string(),
            arguments: run_args.to_vec(),
        });
        state.containers.insert(name.to_string(), false);
        Ok(())
    }

    fn start_container(&self, name: &str) -> Result<(), DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("start container", sentence));
        }
        state.calls.push(DockerCall::StartContainer {
            name: name.to_string(),
        });
        if let Some(running) = state.containers.get_mut(name) {
            *running = true;
            Ok(())
        } else {
            Err(DockerError::new(
                "start container",
                format!("the container {name} is not there"),
            ))
        }
    }

    fn remove_container(&self, name: &str) -> Result<bool, DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_remove_error.take() {
            return Err(DockerError::new("remove container", sentence));
        }
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("remove container", sentence));
        }
        state.calls.push(DockerCall::RemoveContainer {
            name: name.to_string(),
        });
        let existed = state.containers.remove(name).is_some();
        for network in state.networks.values_mut() {
            network.attachments.remove(name);
        }
        Ok(existed)
    }

    fn stop_container(&self, name: &str) -> Result<bool, DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("stop container", sentence));
        }
        state.calls.push(DockerCall::StopContainer {
            name: name.to_string(),
        });
        if let Some(running) = state.containers.get_mut(name) {
            *running = false;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn container_state(&self, name: &str) -> Result<ContainerState, DockerError> {
        let mut state = self.lock();
        self.take_error(&mut state, "inspect container")?;
        Ok(match state.containers.get(name) {
            Some(running) => ContainerState {
                exists: true,
                running: *running,
            },
            None => ContainerState::default(),
        })
    }

    fn list_containers(&self, prefix: &str) -> Result<Vec<String>, DockerError> {
        let mut state = self.lock();
        state.calls.push(DockerCall::ListContainers {
            prefix: prefix.to_string(),
        });
        Ok(state
            .containers
            .keys()
            .filter(|name| name.starts_with(prefix))
            .cloned()
            .collect())
    }

    fn create_network(&self, name: &str, internal: bool) -> Result<(), DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("create network", sentence));
        }
        state.calls.push(DockerCall::CreateNetwork {
            name: name.to_string(),
            internal,
        });
        state
            .networks
            .entry(name.to_string())
            .or_insert_with(|| FakeNetwork {
                internal,
                gateway: None,
                attachments: BTreeMap::new(),
            });
        Ok(())
    }

    fn remove_network(&self, name: &str) -> Result<bool, DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("remove network", sentence));
        }
        state.calls.push(DockerCall::RemoveNetwork {
            name: name.to_string(),
        });
        Ok(state.networks.remove(name).is_some())
    }

    fn network_exists(&self, name: &str) -> Result<bool, DockerError> {
        let mut state = self.lock();
        self.take_error(&mut state, "inspect network")?;
        Ok(state.networks.contains_key(name))
    }

    fn join_network(&self, network: &str, container: &str, alias: &str) -> Result<(), DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("join network", sentence));
        }
        state.calls.push(DockerCall::JoinNetwork {
            network: network.to_string(),
            container: container.to_string(),
            alias: alias.to_string(),
        });
        state
            .networks
            .entry(network.to_string())
            .or_default()
            .attachments
            .insert(container.to_string(), alias.to_string());
        Ok(())
    }

    fn leave_network(&self, network: &str, container: &str) -> Result<bool, DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("leave network", sentence));
        }
        state.calls.push(DockerCall::LeaveNetwork {
            network: network.to_string(),
            container: container.to_string(),
        });
        let removed = state
            .networks
            .get_mut(network)
            .and_then(|entry| entry.attachments.remove(container))
            .is_some();
        Ok(removed)
    }

    fn list_networks(&self, prefix: &str) -> Result<Vec<String>, DockerError> {
        let mut state = self.lock();
        self.take_error(&mut state, "list networks")?;
        state.calls.push(DockerCall::ListNetworks {
            prefix: prefix.to_string(),
        });
        Ok(state
            .networks
            .keys()
            .filter(|name| name.starts_with(prefix))
            .cloned()
            .collect())
    }

    fn network_gateway(&self, name: &str) -> Result<Option<String>, DockerError> {
        let mut state = self.lock();
        self.take_error(&mut state, "inspect network")?;
        Ok(state
            .networks
            .get(name)
            .and_then(|entry| entry.gateway.clone()))
    }

    fn image_exists(&self, image: &str) -> Result<bool, DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_image_error.take() {
            return Err(DockerError::new("inspect image", sentence));
        }
        self.take_error(&mut state, "inspect image")?;
        Ok(state.images.contains(image))
    }

    fn image_labels(&self, image: &str) -> Result<Option<BTreeMap<String, String>>, DockerError> {
        let mut state = self.lock();
        self.take_error(&mut state, "inspect image")?;
        if !state.images.contains(image) {
            return Ok(None);
        }
        Ok(Some(state.labels.get(image).cloned().unwrap_or_default()))
    }

    fn image_arch(&self) -> Result<String, DockerError> {
        let mut state = self.lock();
        self.take_error(&mut state, "inspect daemon")?;
        Ok(state.arch.clone())
    }

    fn build_image(&self, request: &BuildImageRequest) -> Result<BuildImageAnswer, DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("build image", sentence));
        }
        state.calls.push(DockerCall::BuildImage {
            tag: request.tag.clone(),
            log: request.log.clone(),
        });
        state.build_requests.push(request.clone());
        let failure = state.next_build_failure.take();
        let answer = match failure {
            Some(text) => BuildImageAnswer {
                success: false,
                text,
            },
            None => {
                state.images.insert(request.tag.clone());
                BuildImageAnswer {
                    success: true,
                    text: format!("built {}", request.tag),
                }
            }
        };
        if let Some(log) = &request.log {
            if let Some(parent) = log.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(log, &answer.text);
        }
        Ok(answer)
    }

    fn run_detached(
        &self,
        name: &str,
        arguments: &[String],
        _timeout: Duration,
    ) -> Result<(), DockerError> {
        let delay = self.lock().run_detached_delay;
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        let mut state = self.lock();
        if let Some((sentence, leaving)) = state.next_detached_error.take() {
            if let Some(running) = leaving {
                state.containers.insert(name.to_string(), running);
            }
            return Err(DockerError::new("run container", sentence));
        }
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("run container", sentence));
        }
        state.calls.push(DockerCall::RunDetached {
            name: name.to_string(),
            arguments: arguments.to_vec(),
        });
        state.containers.insert(name.to_string(), true);
        Ok(())
    }

    fn run_ephemeral(
        &self,
        arguments: &[String],
        _timeout: Duration,
    ) -> Result<String, DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("run helper container", sentence));
        }
        state.calls.push(DockerCall::RunEphemeral {
            arguments: arguments.to_vec(),
        });
        Ok(state.ephemeral_output.clone())
    }

    fn run_oneshot(
        &self,
        arguments: &[String],
        _timeout: Duration,
    ) -> Result<Option<OneshotRun>, DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_oneshot_error.take() {
            return Err(DockerError::new("run container", sentence));
        }
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("run container", sentence));
        }
        state.calls.push(DockerCall::RunOneshot {
            arguments: arguments.to_vec(),
        });
        if state.oneshot_timeout {
            return Ok(None);
        }
        Ok(Some(OneshotRun {
            code: state.oneshot_code,
            output: state.oneshot_output.clone(),
        }))
    }

    fn start_attached(&self, name: &str) -> Result<super::AttachedProcess, DockerError> {
        let mut state = self.lock();
        if let Some(sentence) = state.next_error.take() {
            return Err(DockerError::new("start attached", sentence));
        }
        state.calls.push(DockerCall::StartAttached {
            name: name.to_string(),
        });
        let Some(running) = state.containers.get_mut(name) else {
            return Err(DockerError::new(
                "start attached",
                format!("the container {name} is not there"),
            ));
        };
        *running = true;
        let code = state.attach_code;
        Ok(super::AttachedProcess {
            stdin: Box::new(std::io::sink()),
            stdout: Box::new(std::io::empty()),
            stderr: Box::new(std::io::empty()),
            wait: Box::new(move || Ok(code)),
        })
    }

    fn image_pi_version(&self, image: &str) -> Result<String, DockerError> {
        let mut state = self.lock();
        state.image_probe_calls += 1;
        Ok(state
            .image_pi
            .get(image)
            .cloned()
            .unwrap_or_else(|| holosmith_core::pins::pi_version().to_string()))
    }

    fn image_has_subagents(&self, image: &str) -> Result<bool, DockerError> {
        let mut state = self.lock();
        state.image_probe_calls += 1;
        Ok(state.image_subagents.get(image).copied().unwrap_or(true))
    }

    fn self_test_probe(
        &self,
        _network: &str,
        _image: &str,
        _script: &str,
        _targets: &[String],
        _timeout: Duration,
    ) -> Result<Option<super::AttemptReport>, DockerError> {
        Ok(Some(super::AttemptReport {
            code: 0,
            reached: String::new(),
            complaint: String::new(),
        }))
    }

    fn runtimes(&self) -> Result<Vec<String>, DockerError> {
        let state = self.lock();
        Ok(state.runtimes.iter().cloned().collect())
    }

    fn device_present(&self, path: &std::path::Path) -> bool {
        let state = self.lock();
        state
            .device_overrides
            .get(path)
            .copied()
            .unwrap_or_else(|| path.exists())
    }
}
