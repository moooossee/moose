use std::{
    env, fs,
    io::{BufRead, BufReader, Read, pipe},
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt, symlink},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::{
    attachments::MAX_IMAGE_BYTES,
    core::new_id,
    error::Result,
    i18n::{gettext, gettext_f},
};

use super::{EditMode, EnginePackage, MAX_PROMPT_CHARS, Operation, Request, error};

const UPSCALE_SCRIPT: &str = r#"
fn main() {
    model = load_upscaler("weights.pth")
    image = image::load("source.png")
    output = upscale(model, image)
    image::save("result.png", output)
    return output
}
"#;

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Engine {
    binary: PathBuf,
    managed: bool,
}

impl Engine {
    pub(crate) fn find(data: &Path) -> Option<Self> {
        if let Some(binary) = EnginePackage::active(data).and_then(|package| package.binary(data)) {
            return Some(Self {
                binary,
                managed: true,
            });
        }
        if Path::new("/.flatpak-info").is_file() {
            return None;
        }
        env::var_os("PATH")
            .into_iter()
            .flat_map(|path| env::split_paths(&path).collect::<Vec<_>>())
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join("sd-cli"))
            .find(|path| executable(path))
            .map(|binary| Self {
                binary,
                managed: false,
            })
    }

    pub(crate) fn is_managed(&self) -> bool {
        self.managed
    }

    pub(crate) fn unavailable_message() -> String {
        if EnginePackage::current().is_some() {
            gettext("Install the local image engine in Image Models.")
        } else if Path::new("/.flatpak-info").is_file() {
            gettext("The managed image engine is unavailable for this architecture.")
        } else {
            gettext("Install stable-diffusion.cpp with sd-cli available on this system.")
        }
    }

    pub(super) fn probe_managed(path: &Path, operation: &Operation) -> Result<()> {
        let engine = Self {
            binary: path.to_owned(),
            managed: true,
        };
        let directory = path
            .parent()
            .ok_or_else(|| error(gettext("Invalid image engine path.")))?;
        engine.list_devices(directory, operation)?;
        Ok(())
    }

    pub(crate) fn gpu_available(
        &self,
        cache: &Path,
        operation: &Operation,
    ) -> Result<Option<bool>> {
        operation.check()?;
        let work = Work::new(cache)?;
        let devices = self.list_devices(&work.0, operation)?;
        let mut unverified = false;
        for (name, description) in devices.lines().filter_map(|line| line.split_once('\t')) {
            if gpu_backend(name) {
                if !software_gpu(description) {
                    return Ok(Some(true));
                }
            } else if name != "CPU" {
                unverified = true;
            }
        }
        Ok((!unverified).then_some(false))
    }

    fn list_devices(&self, directory: &Path, operation: &Operation) -> Result<String> {
        operation.check()?;
        let output = directory.join(".devices");
        let mut command = self.command();
        command
            .current_dir(directory)
            .arg("--list-devices")
            .stdout(Stdio::from(fs::File::create(&output)?))
            .stderr(Stdio::null());
        let unavailable = || {
            error(gettext(
                "The image engine could not run in this installation of Moose.",
            ))
        };
        let mut child = command.spawn().map_err(|_| unavailable())?;
        drop(command);
        let started = Instant::now();
        let status = loop {
            if operation.is_cancelled() || started.elapsed() >= Duration::from_secs(20) {
                let _ = child.kill();
                let _ = child.wait();
                operation.check()?;
                return Err(unavailable());
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => thread::sleep(Duration::from_millis(40)),
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(error.into());
                }
            }
        };
        operation.check()?;
        let mut devices = String::new();
        fs::File::open(&output)?
            .take(16 * 1024)
            .read_to_string(&mut devices)?;
        fs::remove_file(output)?;
        if !status.success() || !devices.lines().any(|line| line.contains('\t')) {
            return Err(unavailable());
        }
        Ok(devices)
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.binary);
        command
            .stdin(Stdio::null())
            .env_remove("HTTP_PROXY")
            .env_remove("HTTPS_PROXY")
            .env_remove("ALL_PROXY")
            .env_remove("http_proxy")
            .env_remove("https_proxy")
            .env_remove("all_proxy");
        if self.managed {
            command.env_remove("GGML_BACKEND_PATH");
        }
        let parent = std::process::id();
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::getppid() as u32 != parent {
                    return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
        command
    }

    pub(crate) fn generate(
        &self,
        cache: &Path,
        request: Request,
        operation: &Operation,
        progress: impl Fn(u32, u32) + Send + 'static,
    ) -> Result<Vec<u8>> {
        operation.check()?;
        request.options.validate()?;
        if request.prompt.trim().is_empty() || request.prompt.chars().count() > MAX_PROMPT_CHARS {
            return Err(error(gettext("Enter a shorter image prompt.")));
        }

        let work = Work::new(cache)?;
        let output = work.0.join("result.png");
        let (output_pipe, log) = pipe()?;
        let mut command = self.command();
        command
            .current_dir(&work.0)
            .stdout(log.try_clone()?)
            .stderr(log)
            .arg("--disable-image-metadata")
            .arg("--output")
            .arg(&output);

        for (role, file) in request.files {
            command.arg(role.flag()).arg(file);
        }
        if let Some(source) = request.source {
            let input = work.0.join("source.png");
            fs::write(&input, source)?;
            match request.edit {
                EditMode::Reference => {
                    command.arg("--ref-image").arg(input);
                }
                EditMode::ImageToImage => {
                    command.arg("--init-img").arg(input);
                }
                EditMode::None => return Err(error(gettext("This model cannot edit images."))),
            }
        }
        let options = request.options;
        command
            .arg("--width")
            .arg(options.width.to_string())
            .arg("--height")
            .arg(options.height.to_string())
            .arg("--seed")
            .arg(
                options
                    .seed
                    .map_or_else(|| "-1".to_owned(), |value| value.to_string()),
            );
        let sigmas = request.sampling.and_then(|sampling| sampling.sigmas);
        if let Some(steps) = sigmas.map(|schedule| schedule.steps).or(options.steps) {
            command.arg("--steps").arg(steps.to_string());
        }
        if let Some(guidance) = options.guidance {
            command.arg("--cfg-scale").arg(guidance.to_string());
        }
        if let Some(sampling) = request.sampling {
            command.args(["--sampling-method", sampling.method]);
            if let Some(scheduler) = sampling.scheduler {
                command.args(["--scheduler", scheduler]);
            }
        }
        if let Some(schedule) = sigmas {
            command.args(["--sigmas", schedule.preset]);
        }
        if options.cpu {
            command.args(["--backend", "cpu"]);
        }
        command.arg("--prompt").arg(request.prompt);

        operation.check()?;
        let mut child = command.spawn()?;
        drop(command);
        let reader = thread::spawn(move || {
            let mut diagnostic = String::new();
            let mut line = [0u8; 2048];
            let mut count = 0;
            let mut reader = BufReader::new(output_pipe);
            loop {
                let Ok(bytes) = reader.fill_buf() else { break };
                if bytes.is_empty() {
                    break;
                }
                let used = bytes
                    .iter()
                    .position(|byte| matches!(byte, b'\n' | b'\r'))
                    .map_or(bytes.len(), |index| index + 1);
                let copy = used.min(line.len() - count);
                line[count..count + copy].copy_from_slice(&bytes[..copy]);
                count += copy;
                if matches!(bytes[used - 1], b'\n' | b'\r') || line[..count].ends_with(b"\x1b[K") {
                    let value = String::from_utf8_lossy(&line[..count]);
                    if let Some((completed, total)) = sampling_steps(value.trim()) {
                        progress(completed, total);
                    }
                    if let Some(reason) = failure_reason(&value) {
                        diagnostic = reason;
                    }
                    count = 0;
                }
                reader.consume(used);
            }
            diagnostic
        });
        let status = wait_for_process(&mut child, operation);
        let diagnostic = reader.join().unwrap_or_default();
        operation.check()?;
        if !status?.success() || !output.is_file() {
            return Err(error(if diagnostic.is_empty() {
                gettext(
                    "The image engine could not finish. Check the model files and try a smaller image or CPU.",
                )
            } else {
                gettext_f(
                    "The image engine could not finish. {reason}",
                    &[("reason", &diagnostic)],
                )
            }));
        }
        let mut bytes = Vec::new();
        fs::File::open(output)?
            .take(MAX_IMAGE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_IMAGE_BYTES || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(error(gettext(
                "The image engine returned an invalid or oversized image.",
            )));
        }
        Ok(bytes)
    }

    pub(crate) fn upscale(
        &self,
        cache: &Path,
        weights: &Path,
        source: Vec<u8>,
        operation: &Operation,
    ) -> Result<UpscaledImage> {
        operation.check()?;
        let result = UpscaledImage {
            work: Work::new(cache)?,
        };
        let directory = &result.work.0;
        let input = directory.join("source.png");
        let output = result.path();
        let script = directory.join("upscale.dgl");
        let log_path = directory.join("engine.log");
        fs::write(&input, source)?;
        fs::write(&script, UPSCALE_SCRIPT)?;
        symlink(weights, directory.join("weights.pth"))?;
        let log = fs::File::create(&log_path)?;
        let mut command = self.command();
        command
            .current_dir(directory)
            .stdout(log.try_clone()?)
            .stderr(log)
            .args(["--mode", "dgl", "--script"])
            .arg(script);
        operation.check()?;
        let mut child = command.spawn()?;
        drop(command);
        let status = wait_for_process(&mut child, operation)?;
        operation.check()?;
        if !status.success() || !output.is_file() {
            let mut log = String::new();
            let _ = fs::File::open(log_path)?
                .take(16 * 1024)
                .read_to_string(&mut log);
            return Err(error(log.lines().find_map(failure_reason).unwrap_or_else(
                || gettext("The image engine could not increase the resolution."),
            )));
        }
        let mut header = [0; 24];
        fs::File::open(output)?.read_exact(&mut header)?;
        let width = u32::from_be_bytes(header[16..20].try_into().unwrap_or_default());
        let height = u32::from_be_bytes(header[20..24].try_into().unwrap_or_default());
        if !header.starts_with(b"\x89PNG\r\n\x1a\n")
            || !(1..=8192).contains(&width)
            || !(1..=8192).contains(&height)
        {
            return Err(error(gettext(
                "The image engine returned an invalid or oversized image.",
            )));
        }
        Ok(result)
    }
}

fn wait_for_process(child: &mut Child, operation: &Operation) -> std::io::Result<ExitStatus> {
    loop {
        if operation.is_cancelled() {
            let _ = child.kill();
            return child.wait();
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => thread::sleep(Duration::from_millis(80)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        }
    }
}

pub(super) fn executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

fn gpu_backend(name: &str) -> bool {
    matches!(
        name.trim_end_matches(|character: char| character.is_ascii_digit()),
        "Vulkan" | "CUDA" | "ROCm" | "HIP" | "Metal" | "MUSA"
    )
}

fn software_gpu(description: &str) -> bool {
    let description = description.to_ascii_lowercase();
    ["llvmpipe", "lavapipe", "swiftshader", "software rasterizer"]
        .into_iter()
        .any(|driver| description.contains(driver))
}

fn sampling_steps(line: &str) -> Option<(u32, u32)> {
    let (_, detail) = line.strip_prefix('|')?.split_once('|')?;
    let (steps, rate) = detail.split_once(" - ")?;
    if !rate.contains("it/s") && !rate.contains("s/it") {
        return None;
    }
    let (completed, total) = steps.split_once('/')?;
    let completed = completed.trim().parse().ok()?;
    let total = total.trim().parse().ok()?;
    (total > 0 && completed <= total).then_some((completed, total))
}

fn failure_reason(line: &str) -> Option<String> {
    let line = line.to_ascii_lowercase();
    if line.contains("out of memory") || line.contains("failed to allocate") {
        Some(gettext(
            "There was not enough memory for this model and image size.",
        ))
    } else if line.contains("unknown argument") || line.contains("unrecognized option") {
        Some(gettext("This version of the image engine is incompatible."))
    } else if line.contains("failed to load") || line.contains("cannot load") {
        Some(gettext("One or more model components could not be loaded."))
    } else {
        None
    }
}

pub(crate) struct UpscaledImage {
    work: Work,
}

impl UpscaledImage {
    pub(crate) fn path(&self) -> PathBuf {
        self.work.0.join("result.png")
    }
}

pub(super) struct Work(pub(super) PathBuf);

impl Work {
    pub(super) fn new(parent: &Path) -> Result<Self> {
        fs::create_dir_all(parent)?;
        let path = parent.join(format!(".work-{}", new_id()));
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
