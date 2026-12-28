//! bench/rust-native's scenes in egui (the screen and the measures: ../../harness/src/meter/scenes.rs).
//! SCENE=counter|list|update|keyed|virtual. egui is immediate mode: each frame lays out and paints
//! the window from the app's state, so a keyed list has no keys to keep and an update has no single
//! node to change. It answers "frames" on stdin with `@frames <n>`: frames egui painted since it
//! was last asked (the meter asks for the idle frames, and after an input that did not show).
#![windows_subsystem = "windows"]
use eframe::egui::{self, pos2, vec2, Align, Color32, Layout, Rect};
use std::sync::atomic::{AtomicU64, Ordering};

const ROWS: u32 = 2000;
const APPENDED: u32 = 1000;
const VIRTUAL_ROWS: usize = 100_000;

static FRAMES: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, PartialEq)]
enum Scene {
    Counter,
    List,
    Update,
    Keyed,
    Virtual,
}

struct Bench {
    scene: Scene,
    count: u32,
    tick: u32,
    next: u32,
    rows: Vec<u32>,
}

fn label(i: u32) -> String {
    format!("Record {i}: native layout and text")
}

/// One record: its text, and an "Open" button at the right edge.
fn row(ui: &mut egui::Ui, text: &str) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::left_to_right(Align::Center), |ui| {
        ui.label(text);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let _ = ui.button("Open");
        });
    });
}

impl Bench {
    fn take(&mut self, count: u32) -> std::ops::Range<u32> {
        let first = self.next;
        self.next += count;
        first..first + count
    }
}

impl eframe::App for Bench {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        FRAMES.store(ui.ctx().cumulative_frame_nr(), Ordering::Relaxed);
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, Color32::WHITE);
        let marker = match self.tick {
            0 => Color32::from_rgb(255, 0, 255),
            t if t % 2 == 1 => Color32::from_rgb(0, 255, 0),
            _ => Color32::from_rgb(0, 0, 255),
        };
        let marker = if self.scene == Scene::Keyed { marker } else { Color32::from_rgb(255, 0, 255) };
        ui.painter().rect_filled(Rect::from_min_size(pos2(0.0, 0.0), vec2(48.0, 48.0)), 0.0, marker);
        let button = |ui: &mut egui::Ui, slot: f32, text: &str| ui.put(Rect::from_min_size(pos2(64.0 + 128.0 * slot, 8.0), vec2(120.0, 32.0)), egui::Button::new(text)).clicked();
        match self.scene {
            Scene::Counter => {
                if button(ui, 0.0, "Increment") {
                    self.count += 1;
                }
            }
            Scene::List | Scene::Update => {
                if button(ui, 0.0, "Update") {
                    self.tick += 1;
                }
            }
            Scene::Keyed => {
                if button(ui, 0.0, "Replace") {
                    self.rows = self.take(ROWS).collect();
                    self.tick += 1;
                }
                if button(ui, 1.0, "Reverse") {
                    self.rows.reverse();
                    self.tick += 1;
                }
                if button(ui, 2.0, "Append") {
                    let more = self.take(APPENDED);
                    self.rows.extend(more);
                    self.tick += 1;
                }
            }
            Scene::Virtual => {}
        }
        let rest = Rect::from_min_max(pos2(0.0, 48.0), full.max);
        let mut content = ui.new_child(egui::UiBuilder::new().max_rect(rest).layout(Layout::top_down(Align::Min)));
        let list = egui::ScrollArea::vertical().auto_shrink(false);
        match self.scene {
            Scene::Counter => {
                let count = self.count;
                content.allocate_ui_with_layout(vec2(rest.width(), 36.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.label(format!("Count: {count}"));
                });
            }
            Scene::List | Scene::Update => {
                let tick = if self.scene == Scene::Update { self.tick } else { 0 };
                list.show(&mut content, |ui| {
                    for i in 0..ROWS {
                        if i == 1 && tick > 0 {
                            row(ui, &format!("{} {tick}", label(1)));
                        } else {
                            row(ui, &label(i));
                        }
                    }
                });
            }
            Scene::Keyed => {
                let rows = &self.rows;
                list.show(&mut content, |ui| {
                    for id in rows {
                        row(ui, &label(*id));
                    }
                });
            }
            Scene::Virtual => {
                list.show_rows(&mut content, 36.0, VIRTUAL_ROWS, |ui, range| {
                    for i in range {
                        row(ui, &label(i as u32));
                    }
                });
            }
        }
    }
}

/// Answers the harness's "frames" with the frames painted since the last one.
fn answer_frames() {
    std::thread::spawn(|| {
        let mut last = FRAMES.load(Ordering::Relaxed);
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if line.trim() == "frames" {
                let now = FRAMES.load(Ordering::Relaxed);
                println!("@frames {}", now - last);
                last = now;
            }
        }
    });
}

#[cfg(windows)]
fn wheel_lines() -> f32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWHEELSCROLLLINES};
    let mut lines = 3u32;
    unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, (&mut lines as *mut u32).cast(), 0) };
    lines as f32
}

#[cfg(not(windows))]
fn wheel_lines() -> f32 {
    3.0
}

fn main() -> eframe::Result {
    let scene = match std::env::var("SCENE").as_deref() {
        Ok("list") => Scene::List,
        Ok("update") => Scene::Update,
        Ok("keyed") => Scene::Keyed,
        Ok("virtual") => Scene::Virtual,
        _ => Scene::Counter,
    };
    answer_frames();
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_title("bench").with_inner_size([1024.0, 760.0]), ..Default::default() };
    eframe::run_native(
        "bench",
        options,
        Box::new(move |cc| {
            let ctx = &cc.egui_ctx;
            ctx.set_theme(egui::Theme::Light);
            ctx.all_styles_mut(|style| {
                // Rows 36 px apart and a 12 px gap, as the other versions lay them out; 14 px text.
                style.spacing.item_spacing = vec2(12.0, 0.0);
                for (text_style, font) in style.text_styles.iter_mut() {
                    if matches!(text_style, egui::TextStyle::Body | egui::TextStyle::Button) {
                        font.size = 14.0;
                    }
                }
            });
            // A wheel notch scrolls as far as in Tarve (and browsers): the system's lines per notch
            // × 100/3 px (100 px at Windows' default 3); egui's own is 40 px whatever the setting.
            ctx.options_mut(|options| options.input_options.line_scroll_speed = wheel_lines() * 100.0 / 3.0);
            Ok(Box::new(Bench { scene, count: 0, tick: 0, next: ROWS, rows: (0..ROWS).collect() }))
        }),
    )
}
