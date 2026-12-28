#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod merge;
mod ui;

use eframe::egui::{self, TextureHandle};
use merge::{Format, Input, Progress};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering::Relaxed},
    thread::{self, JoinHandle},
};

const TITLE: &str = "FASTQ Merger";
const LOGO: &[u8] = include_bytes!("../assets/mark.png");

fn native_options() -> eframe::NativeOptions {
    let mut options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([760.0, 592.0])
            .with_min_inner_size([580.0, 460.0])
            .with_drag_and_drop(true)
            .with_icon(eframe::icon_data::from_png_bytes(LOGO).unwrap()),
        ..Default::default()
    };

    if cfg!(windows)
        && let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup
    {
        // Keep wgpu's backend order (Vulkan, then DX12) instead of preferring a discrete GPU.
        setup.power_preference = wgpu::PowerPreference::None;
        // Use the system shader compiler so DX12 (including WARP) needs no extra DLLs.
        setup.instance_descriptor.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
    }
    options
}

fn main() {
    let result = eframe::run_native(
        TITLE,
        native_options(),
        Box::new(|cc| {
            let mut app = Merger::new(&cc.egui_ctx);
            // Windows also lets users drop files directly onto the executable.
            app.add_files(std::env::args_os().skip(1).map(PathBuf::from));
            Ok(Box::new(app))
        }),
    );
    if let Err(err) = result {
        rfd::MessageDialog::new()
            .set_title("Could not start FASTQ Merger")
            .set_description(err.to_string())
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}

struct Merger {
    inputs: Vec<Input>,
    output: String,
    job: Option<Job>,
    status: Status,
    logo: TextureHandle,
    illustration: TextureHandle,
}

struct Job {
    progress: Arc<Progress>,
    worker: JoinHandle<io::Result<()>>,
}

enum Status {
    Idle,
    Done,
    Cancelled,
    Error(String),
}

impl Merger {
    fn add_files(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.status = Status::Idle;
        let previous_len = self.inputs.len();
        for path in paths {
            if self.inputs.iter().any(|file| file.path == path) {
                continue;
            }
            match Input::open(path.clone()) {
                Ok(input) => self.inputs.push(input),
                Err(err) => self.status = Status::Error(format!("Skipped {}: {err}", path.display())),
            }
        }
        if let Err(err) = merge::validate_inputs(&self.inputs) {
            self.inputs.truncate(previous_len);
            self.status = Status::Error(err.into());
            return;
        }
        if self.output.is_empty()
            && let Some(first) = self.inputs.first()
        {
            let suffix = first.format.suffix();
            let mut destination = first.path.with_file_name(format!("merged{suffix}"));
            let mut version = 2;
            while destination.exists() {
                destination.set_file_name(format!("merged_{version}{suffix}"));
                version += 1;
            }
            self.output = destination.to_string_lossy().into_owned();
        }
    }

    fn choose_inputs(&mut self, frame: &eframe::Frame) {
        let extensions: &[&str] = match self.inputs.first().map(|file| file.format) {
            Some(Format::Plain) => &["fq", "fastq"],
            Some(Format::Gzip) => &["fq.gz", "fastq.gz"],
            None => &["fq", "fastq", "fq.gz", "fastq.gz"],
        };
        if let Some(paths) = rfd::FileDialog::new()
            .set_parent(frame)
            .set_title("Add FASTQ files")
            .add_filter("FASTQ files", extensions)
            .pick_files()
        {
            self.add_files(paths);
        }
    }

    fn choose_output(&mut self, frame: &eframe::Frame) {
        let current = Path::new(&self.output);
        let format =
            self.inputs.first().map(|file| file.format).or_else(|| Format::from_path(current)).unwrap_or(Format::Plain);
        let name = current
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|_| format.validate_output(current).is_ok())
            .map_or_else(|| format!("merged{}", format.suffix()), str::to_owned);
        let mut dialog =
            rfd::FileDialog::new().set_parent(frame).set_title("Choose a new output file").set_file_name(name);
        if let Some(folder) = current.parent() {
            dialog = dialog.set_directory(folder);
        }
        if let Some(path) = dialog.save_file() {
            self.output = path.to_string_lossy().into_owned();
            if path.extension().is_none() {
                self.output.push_str(format.suffix());
            }
            self.status = Status::Idle;
        }
    }

    fn start(&mut self) {
        let inputs = self.inputs.clone();
        let output = PathBuf::from(&self.output);
        let progress = Arc::new(Progress::default());
        let shared = Arc::clone(&progress);
        match thread::Builder::new().spawn(move || merge::merge(&inputs, &output, &shared)) {
            Ok(worker) => {
                self.job = Some(Job { progress, worker });
                self.status = Status::Idle;
            }
            Err(err) => self.status = Status::Error(err.to_string()),
        }
    }

    fn poll_job(&mut self) {
        if let Some(job) = self.job.take_if(|job| job.worker.is_finished()) {
            self.status = match job.worker.join() {
                Ok(Ok(())) => Status::Done,
                Ok(Err(err)) if err.kind() == io::ErrorKind::Interrupted => Status::Cancelled,
                Ok(Err(err)) => Status::Error(err.to_string()),
                Err(_) => Status::Error("Merge stopped unexpectedly".into()),
            };
        }
    }
}

impl Drop for Merger {
    fn drop(&mut self) {
        // Let the worker remove its temporary file before the process exits.
        if let Some(job) = self.job.take() {
            job.progress.cancelled.store(true, Relaxed);
            let _ = job.worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_build_supports_direct3d_without_opengl() {
        use wgpu::{Backends, Instance};
        let enabled = Instance::enabled_backend_features();
        assert!(enabled.contains(Backends::DX12 | Backends::VULKAN));
        assert!(!enabled.contains(Backends::GL));
    }

    #[test]
    fn selection_keeps_order_ignores_duplicates_and_suggests_an_unused_name() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("z.fq.gz");
        let second = dir.path().join("a.fastq.gz");
        for path in [&first, &second, &dir.path().join("merged.fastq.gz")] {
            std::fs::write(path, []).unwrap();
        }
        let mut app = Merger::new(&egui::Context::default());
        app.add_files([first.clone(), first.clone(), second.clone()]);
        assert_eq!(app.inputs.len(), 2);
        assert_eq!(app.inputs[0].path, first);
        assert_eq!(app.inputs[1].path, second);
        assert_eq!(Path::new(&app.output), dir.path().join("merged_2.fastq.gz"));
    }

    #[test]
    fn mixed_selections_leave_the_existing_queue_and_output_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.fq");
        let plain = dir.path().join("next.fastq");
        let gzip = dir.path().join("other.fastq.gz");
        for path in [&first, &plain, &gzip] {
            std::fs::write(path, []).unwrap();
        }
        let mut app = Merger::new(&egui::Context::default());
        app.add_files([gzip.clone(), plain.clone()]);
        assert!(matches!(app.status, Status::Error(_)));
        assert!(app.inputs.is_empty());
        assert!(app.output.is_empty());

        app.add_files([first.clone()]);
        let output = app.output.clone();
        app.add_files([plain, gzip]);
        assert!(matches!(app.status, Status::Error(_)));
        assert_eq!(app.inputs.len(), 1);
        assert_eq!(app.inputs[0].path, first);
        assert_eq!(app.output, output);
    }
}
