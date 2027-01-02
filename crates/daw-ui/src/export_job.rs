//! Background audio export: one job at a time, with progress, cancel and a status for the AI Bridge.

use crate::audio_files::{BounceReport, EXPORT_CANCELLED, ExportProgress};
use crate::*;
use iced::widget::column;
use serde_json::{Value, json};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

const TAIL_SECS: f32 = 1.5;
const AGENT_TAIL_SECS: f32 = 2.0;

pub(crate) enum ExportKind {
    Mixdown,
    Stems,
}

pub(crate) enum ExportDone {
    Mixdown(BounceReport),
    Stems(usize),
}

pub(crate) struct ExportJob {
    out: PathBuf,
    progress: Arc<ExportProgress>,
    started: Instant,
    rx: Receiver<Result<ExportDone, String>>,
    /// An AI Bridge request waiting for the result.
    reply: Option<Sender<(u16, Value)>>,
}

impl ExportJob {
    fn file_label(&self) -> String {
        self.out.file_name().map_or_else(|| "audio".into(), |n| n.to_string_lossy().into_owned())
    }

    /// Time left, once there is enough to go on.
    fn eta_secs(&self) -> Option<u64> {
        let f = self.progress.fraction() as f64;
        let t = self.started.elapsed().as_secs_f64();
        (f > 0.03 && t > 1.0).then(|| (t / f - t).ceil() as u64)
    }
}

fn to_db(x: f32) -> f32 {
    if x > 1e-5 { 20.0 * x.log10() } else { -100.0 }
}

fn done_json(out: &std::path::Path, done: &ExportDone) -> Value {
    match done {
        ExportDone::Mixdown(rep) => json!({
            "ok": true,
            "output_path": out.display().to_string(),
            "frames": rep.frames,
            "sample_rate": rep.sample_rate,
            "duration_s": rep.frames as f64 / rep.sample_rate as f64,
            "peak_db": to_db(rep.peak),
            "rms_db": to_db(rep.rms),
        }),
        ExportDone::Stems(n) => {
            json!({ "ok": true, "output_path": out.display().to_string(), "stem_files": n })
        }
    }
}

impl TaktApp {
    /// Start exporting to `out` (a file, or a folder for stems) without blocking the window.
    pub(crate) fn start_export(&mut self, out: PathBuf, kind: ExportKind, from_agent: bool) -> Result<(), String> {
        if self.export_job.is_some() {
            return Err("Audio export already in progress…".into());
        }
        self.capture_all_clap_states();
        self.ensure_plugins_for_bounce();
        let proj = self.project.clone();
        let assets = self.audio_assets.clone();
        let sfs = self.soundfonts.clone();
        let lats = self.device_latencies.clone();
        let scanned = self.scanned_plugins.clone();
        let sr = self.sample_rate;
        let tail = if from_agent { AGENT_TAIL_SECS } else { TAIL_SECS };
        let progress = Arc::new(ExportProgress::default());
        let (tx, rx) = channel();
        let (out_bg, progress_bg) = (out.clone(), progress.clone());
        std::thread::Builder::new()
            .name("anti-logic-export".into())
            .spawn(move || {
                let res = match kind {
                    ExportKind::Mixdown => audio_files::bounce_project_to_path(
                        &proj, &assets, &sfs, &lats, &scanned, &out_bg, sr, tail, &progress_bg,
                    )
                    .map(ExportDone::Mixdown),
                    ExportKind::Stems => audio_files::bounce_project_stems(
                        &proj, &assets, &sfs, &lats, &scanned, &out_bg, sr, tail, "wav", &progress_bg,
                    )
                    .map(|files| ExportDone::Stems(files.len())),
                };
                let _ = tx.send(res);
            })
            .map_err(|e| format!("Could not start the export: {e}"))?;
        self.notice.clear();
        self.export_job = Some(ExportJob { out, progress, started: Instant::now(), rx, reply: None });
        Ok(())
    }

    pub(crate) fn cancel_export(&mut self) {
        if let Some(job) = &self.export_job {
            job.progress.cancel();
        }
    }

    pub(crate) fn poll_export(&mut self) {
        let Some(job) = &self.export_job else {
            return;
        };
        let res = match job.rx.try_recv() {
            Ok(res) => res,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the export stopped unexpectedly".into()),
        };
        let Some(job) = self.export_job.take() else {
            return;
        };
        self.notice = match &res {
            Ok(ExportDone::Mixdown(rep)) => format!(
                "Exported {:.2}s to {} (peak {:.1} dB)",
                rep.frames as f64 / rep.sample_rate as f64,
                job.out.display(),
                to_db(rep.peak),
            ),
            Ok(ExportDone::Stems(n)) => format!("Exported {n} track stem(s) into {}", job.out.display()),
            Err(e) if e == EXPORT_CANCELLED => "Export cancelled. Nothing was overwritten.".into(),
            Err(e) => format!("Export failed: {e}"),
        };
        let answer = match &res {
            Ok(done) => (200, done_json(&job.out, done)),
            Err(e) => (500, json!({ "error": e })),
        };
        self.last_export = Some(answer.1.clone());
        if let Some(reply) = job.reply {
            let _ = reply.send(answer);
        }
    }

    /// `POST /v1/bounce`. Returns `None` when the answer follows once the export is finished.
    pub(crate) fn agent_bounce(&mut self, body: &Value, reply: &Sender<(u16, Value)>) -> Option<(u16, Value)> {
        let Some(out) = body.get("output_path").and_then(Value::as_str) else {
            return Some((400, json!({ "error": "Missing 'output_path'" })));
        };
        let stems = body.get("stems").and_then(Value::as_bool).unwrap_or(false);
        let kind = if stems { ExportKind::Stems } else { ExportKind::Mixdown };
        if let Err(e) = self.start_export(PathBuf::from(out), kind, true) {
            return Some((409, json!({ "error": e })));
        }
        if body.get("async").and_then(Value::as_bool).unwrap_or(false) {
            return Some((200, json!({ "ok": true, "started": true, "output_path": out })));
        }
        if let Some(job) = &mut self.export_job {
            job.reply = Some(reply.clone());
        }
        None
    }

    /// `GET /v1/export`
    pub(crate) fn agent_export_status(&self) -> Value {
        match &self.export_job {
            Some(job) => json!({
                "running": true,
                "output_path": job.out.display().to_string(),
                "percent": (job.progress.fraction() * 100.0).round(),
                "eta_s": job.eta_secs(),
                "last": self.last_export,
            }),
            None => json!({ "running": false, "last": self.last_export }),
        }
    }

    pub(crate) fn export_progress_card(&self) -> Option<Element<'_, Message>> {
        let job = self.export_job.as_ref()?;
        let frac = job.progress.fraction();
        let status = if job.progress.is_cancelled() {
            "Cancelling…".to_string()
        } else if frac <= 0.0 {
            "Preparing…".to_string()
        } else if frac >= 0.995 {
            "Finishing…".to_string()
        } else {
            match job.eta_secs() {
                Some(s) if s >= 60 => format!("{:.0}%  ·  about {} min left", frac * 100.0, s.div_ceil(60)),
                Some(s) => format!("{:.0}%  ·  about {s} s left", frac * 100.0),
                None => format!("{:.0}%", frac * 100.0),
            }
        };
        let title = crate::timeline::truncate_canvas_text(&format!("Exporting {}", job.file_label()), 230.0, 11.0);
        let card = container(
            column![
                row![
                    text(title).size(11.0).color(theme::TEXT_PRIMARY).width(Length::Fill),
                    button(text("Cancel").size(10.5))
                        .style(theme::btn_control)
                        .padding([3, 9])
                        .on_press(Message::CancelExport),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
                iced::widget::progress_bar(0.0..=1.0, frac).girth(Length::Fixed(7.0)),
                text(status).size(10.5).color(theme::TEXT_SECONDARY),
            ]
            .spacing(7),
        )
        .padding([10, 12])
        .width(Length::Fixed(330.0))
        .style(theme::panel_style);
        Some(
            container(card)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(iced::alignment::Horizontal::Right)
                .align_y(iced::alignment::Vertical::Bottom)
                .padding(iced::Padding { top: 0.0, right: 16.0, bottom: 86.0, left: 0.0 })
                .into(),
        )
    }
}
