use crate::{Format, Input, LOGO, Merger, Status, TITLE};
use eframe::egui::{
    self, Align, Align2, Button, Color32, FontFamily, FontId, Frame, Label, Layout, Margin, Rect, RichText, Sense,
    Stroke, TextureHandle, Ui, Vec2, epaint, vec2,
};
use std::{path::Path, sync::atomic::Ordering::Relaxed, time::Duration};

const BG: Color32 = Color32::from_rgb(246, 247, 251);
const INK: Color32 = Color32::from_rgb(33, 35, 58);
const MUTED: Color32 = Color32::from_rgb(101, 108, 133);
const BORDER: Color32 = Color32::from_rgb(219, 222, 234);
const ACCENT: Color32 = Color32::from_rgb(90, 72, 223);
const PALE: Color32 = Color32::from_rgb(239, 237, 255);
const GREEN: Color32 = Color32::from_rgb(10, 123, 99);
const RED: Color32 = Color32::from_rgb(184, 46, 66);

fn heading(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("heading".into()))
}

fn configure(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Light);
    let mut fonts = egui::FontDefinitions::default();
    let family = FontFamily::Proportional;
    let mut bold = fonts.families[&family].clone();
    #[cfg(windows)]
    let (folder, regular, semibold) = (
        std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_default().join("Fonts"),
        "segoeui.ttf",
        "seguisb.ttf",
    );
    #[cfg(not(windows))]
    let (folder, regular, semibold) = (Path::new("/usr/share/fonts/noto"), "NotoSans-Regular.ttf", "NotoSans-Bold.ttf");
    if let Ok(bytes) = std::fs::read(folder.join(regular)) {
        fonts.font_data.insert("body".into(), egui::FontData::from_owned(bytes).into());
        fonts.families.get_mut(&family).unwrap().insert(0, "body".into());
    }
    if let Ok(bytes) = std::fs::read(folder.join(semibold)) {
        fonts.font_data.insert("bold".into(), egui::FontData::from_owned(bytes).into());
        bold.insert(0, "bold".into());
    }
    fonts.families.insert(heading(14.0).family, bold);
    ctx.set_fonts(fonts);
    ctx.global_style_mut(|style| {
        style.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.0));
        style.spacing.item_spacing = vec2(10.0, 0.0);
        style.spacing.button_padding = vec2(10.0, 5.0);
        style.visuals.widgets.noninteractive.fg_stroke.color = INK;
        style.visuals.widgets.inactive.fg_stroke.color = INK;
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        style.visuals.widgets.inactive.weak_bg_fill = Color32::WHITE;
        style.visuals.widgets.hovered.weak_bg_fill = PALE;
        style.visuals.widgets.hovered.bg_stroke.color = ACCENT;
        style.visuals.selection.bg_fill = ACCENT;
        style.visuals.weak_text_color = Some(MUTED);
        style.visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
    });
}

fn texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> TextureHandle {
    let image = eframe::icon_data::from_png_bytes(bytes).unwrap();
    let size = [image.width as usize, image.height as usize];
    let pixels = egui::ColorImage::from_rgba_unmultiplied(size, &image.rgba);
    ctx.load_texture(name, pixels, Default::default())
}

fn row(ui: &mut Ui, height: f32, content: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_size(size);
        content(ui);
    });
}

fn card() -> Frame {
    Frame::NONE
        .fill(Color32::WHITE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(16, 12))
}

fn action(text: &str, width: f32) -> Button<'static> {
    Button::new(RichText::new(text).font(heading(15.0)).color(Color32::WHITE))
        .fill(ACCENT)
        .stroke(Stroke::NONE)
        .corner_radius(8)
        .min_size(vec2(width, 40.0))
}

fn size_label(bytes: u64) -> String {
    let mut size = bytes as f64;
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if size < 1000.0 || unit == "TB" {
            return if unit == "B" { format!("{bytes} B") } else { format!("{size:.1} {unit}") };
        }
        size /= 1000.0;
    }
    unreachable!()
}

const FILE_ROW_HEIGHT: f32 = 58.0;

enum Edit {
    Clear,
    Remove(usize),
    Swap(usize, usize),
}

fn move_button(ui: &mut Ui, up: bool, enabled: bool) -> bool {
    let button = Button::new("").frame_when_inactive(false).min_size(Vec2::splat(30.0));
    let response = ui.add_enabled(enabled, button);
    let color = if !enabled {
        BORDER
    } else if response.hovered() {
        ACCENT
    } else {
        MUTED
    };
    let center = response.rect.center();
    let tip = center + vec2(0.0, if up { -6.0 } else { 6.0 });
    let base = tip + vec2(0.0, if up { 5.0 } else { -5.0 });
    let stroke = Stroke::new(1.6, color);
    ui.painter().line_segment([tip, center + (center - tip)], stroke);
    ui.painter().line(vec![base - vec2(5.0, 0.0), tip, base + vec2(5.0, 0.0)], stroke);
    response.on_hover_text(if up { "Move up" } else { "Move down" }).clicked()
}

fn file_row(ui: &mut Ui, file: &Input, index: usize, count: usize) -> Option<Edit> {
    let top = ui.next_widget_position();
    ui.painter().hline(top.x..=top.x + ui.available_width(), top.y, Stroke::new(1.0, BORDER));
    let mut edit = None;
    row(ui, FILE_ROW_HEIGHT, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_sized([28.0, 30.0], Label::new(RichText::new((index + 1).to_string()).color(MUTED)));
        let (tag, color, bg) = match file.format {
            Format::Gzip => ("GZ", ACCENT, PALE),
            Format::Plain => ("FQ", GREEN, Color32::from_rgb(224, 247, 241)),
        };
        let (badge, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
        ui.painter().rect_filled(badge, 7, bg);
        ui.painter().text(badge.center(), Align2::CENTER_CENTER, tag, heading(12.0), color);
        ui.add_space(2.0);
        let width = (ui.available_width() - 208.0).max(60.0);
        ui.allocate_ui_with_layout(vec2(width, 42.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            let name = file.path.file_name().unwrap().to_string_lossy();
            let parent = file.path.parent().unwrap_or(Path::new("")).display();
            ui.add(Label::new(RichText::new(name).font(heading(14.0))).truncate());
            ui.add(Label::new(RichText::new(parent.to_string()).size(12.0).color(MUTED)).truncate());
        })
        .response
        .on_hover_text(file.path.display().to_string());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(4.0);
            let remove = Button::new(RichText::new("×").size(19.0).color(MUTED))
                .frame_when_inactive(false)
                .min_size(Vec2::splat(30.0));
            if ui.add(remove).on_hover_text("Remove").clicked() {
                edit = Some(Edit::Remove(index));
            }
            if move_button(ui, false, index + 1 < count) {
                edit = Some(Edit::Swap(index, index + 1));
            }
            if move_button(ui, true, index > 0) {
                edit = Some(Edit::Swap(index, index - 1));
            }
            ui.add_space(8.0);
            ui.label(RichText::new(size_label(file.size)).size(13.0).color(MUTED));
        });
    });
    edit
}

impl Merger {
    pub fn new(ctx: &egui::Context) -> Self {
        configure(ctx);
        Self {
            inputs: vec![],
            output: String::new(),
            job: None,
            status: Status::Idle,
            logo: texture(ctx, "logo", LOGO),
            illustration: texture(ctx, "files", include_bytes!("../assets/files.png")),
        }
    }

    fn header(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        row(ui, 52.0, |ui| {
            ui.image((self.logo.id(), Vec2::splat(46.0)));
            ui.vertical(|ui| {
                ui.label(RichText::new(TITLE).font(heading(23.0)));
                ui.label(RichText::new("Files merge in the order shown below.").color(MUTED));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(action("+  Add files", 124.0)).on_hover_text("Ctrl+O").clicked() {
                    self.choose_inputs(frame);
                }
            });
        });
    }

    fn drop_area(&self, ui: &mut Ui, height: f32, dragging: bool) -> bool {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        let active = dragging || response.hovered() || response.has_focus();
        let painter = ui.painter();
        painter.rect_filled(rect, 12, if active { PALE } else { Color32::WHITE });
        let mut outline = vec![];
        epaint::tessellator::path::rounded_rectangle(&mut outline, epaint::RoundedRect::new(rect.shrink(1.0), 12.0));
        outline.push(outline[0]);
        let line = Stroke::new(1.5, if active { ACCENT } else { Color32::from_rgb(186, 181, 228) });
        painter.extend(egui::Shape::dashed_line(&outline, line, 7.0, 5.0));
        let center = rect.center();
        egui::Image::new(&self.illustration)
            .paint_at(ui, Rect::from_center_size(center - vec2(0.0, 37.0), vec2(144.0, 95.4)));
        let prompt = if dragging { "Release to add files" } else { "Drop FASTQ files here" };
        painter.text(center + vec2(0.0, 30.0), Align2::CENTER_CENTER, prompt, heading(18.0), INK);
        painter.text(
            center + vec2(0.0, 60.0),
            Align2::CENTER_CENTER,
            "All plain (.fq, .fastq)   or   all gzip (.fq.gz, .fastq.gz)",
            FontId::proportional(14.0),
            MUTED,
        );
        response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    }

    fn file_list(&mut self, ui: &mut Ui, height: f32, dragging: bool) {
        let mut edit = None;
        let count = self.inputs.len();
        let stroke = Stroke::new(1.0, if dragging { ACCENT } else { BORDER });
        card().stroke(stroke).show(ui, |ui| {
            row(ui, 30.0, |ui| {
                ui.label(RichText::new("Input files").font(heading(16.0)));
                let summary = format!("{count}  ·  {}", size_label(self.total_size()));
                ui.label(RichText::new(summary).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let clear =
                        Button::new(RichText::new("Clear all").color(ACCENT).size(14.0)).frame_when_inactive(false);
                    if ui.add(clear).clicked() {
                        edit = Some(Edit::Clear);
                    }
                });
            });
            ui.add_space(6.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(height - 62.0).show_rows(
                ui,
                FILE_ROW_HEIGHT,
                count,
                |ui, range| {
                    for index in range {
                        if let Some(change) = file_row(ui, &self.inputs[index], index, count) {
                            edit = Some(change);
                        }
                    }
                },
            );
        });
        match edit {
            None => return,
            Some(Edit::Clear) => self.inputs.clear(),
            Some(Edit::Remove(index)) => {
                self.inputs.remove(index);
            }
            Some(Edit::Swap(a, b)) => self.inputs.swap(a, b),
        }
        if self.inputs.is_empty() {
            self.output.clear();
        }
        self.status = Status::Idle;
    }

    fn output_controls(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        card().show(ui, |ui| {
            row(ui, 28.0, |ui| {
                ui.label(RichText::new("Output file").font(heading(16.0)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    match self.inputs.first().map(|file| file.format) {
                        Some(Format::Gzip) => {
                            ui.label(RichText::new("Gzip · original compression").color(MUTED)).on_hover_text(
                                "Copies gzip members as-is. Each input should end with a line break when decompressed.",
                            );
                        }
                        Some(Format::Plain) => {
                            ui.label(RichText::new("Plain FASTQ").color(MUTED));
                        }
                        None => {
                            ui.label(RichText::new("Matches input files").color(MUTED));
                        }
                    }
                });
            });
            ui.add_space(8.0);
            row(ui, 38.0, |ui| {
                let field = egui::TextEdit::singleline(&mut self.output)
                    .hint_text("Choose a destination or add files first")
                    .margin(Margin::symmetric(10, 7))
                    .align(Align2::LEFT_CENTER);
                if ui.add_sized([ui.available_width() - 110.0, 38.0], field).changed() {
                    self.status = Status::Idle;
                }
                if ui.add_sized([100.0, 38.0], Button::new(RichText::new("Browse…").font(heading(14.0)))).clicked() {
                    self.choose_output(frame);
                }
            });
        });
    }

    fn total_size(&self) -> u64 {
        self.inputs.iter().map(|file| file.size).sum()
    }

    fn footer(&mut self, ui: &mut Ui) {
        row(ui, 42.0, |ui| {
            if let Some(job) = &self.job {
                ui.ctx().request_repaint_after(Duration::from_millis(80));
                let progress = &job.progress;
                let current = progress.file_index.load(Relaxed) + 1;
                let fraction = progress.bytes_read.load(Relaxed) as f32 / self.total_size().max(1) as f32;
                let cancelling = progress.cancelled.load(Relaxed);
                let label = if cancelling {
                    "Cancelling…".into()
                } else {
                    format!(
                        "Merging file {current} of {}   ·   {:.0}%",
                        self.inputs.len(),
                        (fraction * 100.0).min(99.0)
                    )
                };
                let width = ui.available_width() - 140.0;
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.label(label);
                    ui.add_space(6.0);
                    ui.add(egui::ProgressBar::new(fraction).desired_height(6.0).fill(ACCENT));
                });
                let cancel = Button::new(RichText::new("Cancel").font(heading(15.0))).min_size(vec2(130.0, 40.0));
                if ui.add_enabled(!cancelling, cancel).clicked() {
                    progress.cancelled.store(true, Relaxed);
                }
                return;
            }
            let output_error =
                self.inputs.first().and_then(|file| file.format.validate_output(Path::new(&self.output)).err());
            let ready = self.inputs.len() >= 2 && output_error.is_none() && !matches!(self.status, Status::Done);
            let (text, color) = match &self.status {
                Status::Error(err) => (err.as_str(), RED),
                Status::Done => ("Merge complete. Your file is ready.", GREEN),
                Status::Cancelled => ("Merge cancelled.", MUTED),
                Status::Idle if self.inputs.len() < 2 => ("Add at least two files to merge.", MUTED),
                Status::Idle => match output_error {
                    Some(err) => (err, RED),
                    None => ("Ready to merge", GREEN),
                },
            };
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, color);
            let width = ui.available_width() - 160.0;
            ui.allocate_ui(vec2(width, 32.0), |ui| {
                ui.set_width(width);
                ui.add(Label::new(RichText::new(text).color(color)).truncate()).on_hover_text(text);
            });
            if ui.add_enabled(ready, action("Merge files", 150.0)).clicked() {
                self.start();
                ui.ctx().request_repaint();
            }
        });
    }
}

impl eframe::App for Merger {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.poll_job();
        let busy = self.job.is_some();
        let dragging = !busy && ui.input(|i| !i.raw.hovered_files.is_empty());
        if !busy {
            let dropped = ui.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
            if !dropped.is_empty() {
                self.add_files(dropped.iter().map(|file| file.path().to_owned()));
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O)) {
                self.choose_inputs(frame);
            }
        }
        egui::CentralPanel::default().frame(Frame::NONE.fill(BG).inner_margin(24)).show(ui, |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                self.header(ui, frame);
                ui.add_space(20.0);
                // Leave room for the output panel, footer and their margins.
                let height = (ui.available_height() - 16.0 - 100.0 - 18.0 - 42.0).max(100.0);
                if self.inputs.is_empty() {
                    if self.drop_area(ui, height, dragging) {
                        self.choose_inputs(frame);
                    }
                } else {
                    self.file_list(ui, height, dragging);
                }
                ui.add_space(16.0);
                self.output_controls(ui, frame);
            });
            ui.add_space(18.0);
            self.footer(ui);
        });
    }
}
