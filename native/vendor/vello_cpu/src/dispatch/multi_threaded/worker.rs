// Copyright 2025 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::Level;
use crate::dispatch::multi_threaded::{
    RecordedCommand, RecordedCommandTask, RenderTask, RenderTaskType,
};
use vello_common::clip::{ClipRef, PathDataRef};
use vello_common::geometry::RectU16;
use vello_common::strip_generator::{GenerationMode, StripGenerator, StripStorage};
use vello_common::util::strip_bbox;

#[derive(Debug)]
pub(crate) struct Worker {
    // Tarve patch: also the calling thread's for clip paths (`MultiThreadedDispatcher::caller`).
    pub(super) strip_generator: StripGenerator,
    strip_storage: StripStorage,
    thread_id: u8,
}

impl Worker {
    pub(crate) fn new(width: u16, height: u16, thread_id: u8, level: Level) -> Self {
        let strip_generator = StripGenerator::new(width, height, level);
        let strip_storage = StripStorage::default();

        Self {
            strip_generator,
            strip_storage,
            thread_id,
        }
    }

    /// Tarve patch: the alphas of the strips this worker made since the last reset, which stay
    /// with it instead of going back and forth between threads.
    pub(crate) fn alphas(&self) -> &[u8] {
        &self.strip_storage.alphas
    }

    pub(crate) fn reset(&mut self, width: u16, height: u16) {
        self.strip_generator.reset(width, height);
        self.strip_storage.alphas.clear();
    }

    // Tarve patch: gives the result back instead of sending it, so that a helper unlocks its
    // worker first.
    pub(crate) fn run_render_task(&mut self, mut render_task: RenderTask) -> RecordedCommandTask {
        let num_tasks = render_task.allocation_group.render_tasks.len();
        self.strip_storage.strips.clear();
        self.strip_storage
            .set_generation_mode(GenerationMode::Append);
        let path_clip = render_task.clip_path.as_ref().map(|c| ClipRef {
            path: PathDataRef {
                strips: c.strips.as_ref(),
                alphas: c.alphas.as_ref(),
                bbox: c.bbox,
            },
            shape: c.shape,
        });

        for task in render_task
            .allocation_group
            .render_tasks
            .drain(0..num_tasks)
        {
            match task {
                RenderTaskType::FillRect {
                    rect,
                    paint,
                    blend_mode,
                    mask,
                } => {
                    let start = self.strip_storage.strips.len() as u32;

                    self.strip_generator.generate_filled_rect_fast(
                        &rect,
                        &mut self.strip_storage,
                        path_clip,
                    );
                    let end = self.strip_storage.strips.len() as u32;

                    render_task.allocation_group.recorded_commands.push(
                        RecordedCommand::RenderPath {
                            thread_id: self.thread_id,
                            strips: start..end,
                            blend_mode,
                            paint,
                            mask,
                        },
                    );
                }
                RenderTaskType::FillPath {
                    path_range,
                    transform,
                    paint,
                    fill_rule,
                    blend_mode,
                    aliasing_threshold,
                    mask,
                } => {
                    let start = self.strip_storage.strips.len() as u32;
                    let path = &render_task.allocation_group.path
                        [path_range.start as usize..path_range.end as usize];

                    self.strip_generator.generate_filled_path(
                        path.iter().copied(),
                        fill_rule,
                        transform,
                        aliasing_threshold,
                        &mut self.strip_storage,
                        path_clip.map(|clip| clip.path),
                    );
                    let end = self.strip_storage.strips.len() as u32;

                    let recorded_command = RecordedCommand::RenderPath {
                        thread_id: self.thread_id,
                        strips: start..end,
                        blend_mode,
                        paint,
                        mask,
                    };

                    render_task
                        .allocation_group
                        .recorded_commands
                        .push(recorded_command);
                }
                RenderTaskType::StrokePath {
                    path_range,
                    transform,
                    paint,
                    blend_mode,
                    stroke,
                    aliasing_threshold,
                    mask,
                } => {
                    let start = self.strip_storage.strips.len() as u32;
                    let path = &render_task.allocation_group.path
                        [path_range.start as usize..path_range.end as usize];

                    self.strip_generator.generate_stroked_path(
                        path.iter().copied(),
                        &stroke,
                        transform,
                        aliasing_threshold,
                        &mut self.strip_storage,
                        path_clip.map(|clip| clip.path),
                    );
                    let end = self.strip_storage.strips.len() as u32;

                    let recorded_command = RecordedCommand::RenderPath {
                        thread_id: self.thread_id,
                        strips: start..end,
                        blend_mode,
                        paint,
                        mask,
                    };

                    render_task
                        .allocation_group
                        .recorded_commands
                        .push(recorded_command);
                }
                RenderTaskType::PushLayer {
                    clip_path,
                    blend_mode,
                    opacity,
                    mask,
                    fill_rule,
                    aliasing_threshold,
                } => {
                    let (clip, clip_bbox) = if let Some((path_range, transform)) = clip_path {
                        let start = self.strip_storage.strips.len() as u32;
                        let path = &render_task.allocation_group.path
                            [path_range.start as usize..path_range.end as usize];

                        self.strip_generator.generate_filled_path(
                            path.iter().copied(),
                            fill_rule,
                            transform,
                            aliasing_threshold,
                            &mut self.strip_storage,
                            path_clip.map(|clip| clip.path),
                        );

                        let end = self.strip_storage.strips.len() as u32;
                        let range = start..end;
                        let bbox = strip_bbox(
                            &self.strip_storage.strips[range.start as usize..range.end as usize],
                        )
                        .unwrap_or(RectU16::ZERO);

                        (Some(range), Some(bbox))
                    } else {
                        (None, None)
                    };

                    let recorded_command = RecordedCommand::PushLayer {
                        thread_id: self.thread_id,
                        clip_path: clip,
                        clip_bbox,
                        blend_mode,
                        mask,
                        opacity,
                    };

                    render_task
                        .allocation_group
                        .recorded_commands
                        .push(recorded_command);
                }
                RenderTaskType::PopLayer => {
                    render_task
                        .allocation_group
                        .recorded_commands
                        .push(RecordedCommand::PopLayer);
                }
            }
        }

        let taken_strips = std::mem::replace(
            &mut self.strip_storage.strips,
            render_task.allocation_group.strips,
        );
        render_task.allocation_group.strips = taken_strips;

        RecordedCommandTask {
            allocation_group: render_task.allocation_group,
        }
    }
}
