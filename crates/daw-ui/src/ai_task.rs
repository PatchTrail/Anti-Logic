//! One long-running AI job at a time (installing the separation engine, separating a clip) in the
//! background: live progress, cancel, and results applied as a normal undoable edit.

use crate::audio_files::DecodedAudio;
use crate::neural_worker::{self, StemOutput};
use crate::*;
use iced::widget::column;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

pub(crate) const CANCELLED: &str = "Cancelled";

#[derive(Default)]
pub(crate) struct TaskState {
    /// Fraction and cancel flag, in the form the song renderer reports them.
    pub(crate) render: audio_files::ExportProgress,
    status: Mutex<String>,
    /// Something to tell the user together with the result.
    note: Mutex<String>,
}

impl TaskState {
    pub(crate) fn set(&self, fraction: f32, status: &str) {
        self.render.set_within(f64::from(fraction));
        self.say(status);
    }

    pub(crate) fn say(&self, status: &str) {
        if let Ok(mut s) = self.status.lock() {
            status.clone_into(&mut s);
        }
    }

    fn set_note(&self, note: &str) {
        if let Ok(mut n) = self.note.lock() {
            note.clone_into(&mut n);
        }
    }

    pub(crate) fn note(&self) -> String {
        self.note.lock().map(|n| n.clone()).unwrap_or_default()
    }

    pub(crate) fn fraction(&self) -> f32 {
        self.render.fraction()
    }

    pub(crate) fn status(&self) -> String {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub(crate) fn cancel(&self) {
        self.render.cancel();
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.render.is_cancelled()
    }
}

pub(crate) struct DecodedStem {
    pub(crate) out: StemOutput,
    pub(crate) audio: DecodedAudio,
}

pub(crate) enum TaskDone {
    Installed,
    PluginInstalled(&'static str),
    Notes(Vec<poly_notes::FoundNote>),
    Stems(Vec<DecodedStem>),
    /// One finished recording: cleaned, or with another speed or pitch.
    Cleaned(DecodedAudio),
    Frozen(Vec<freeze::FrozenRender>),
    /// A copy was saved; the open project is unchanged.
    Saved(String),
}

/// What a finished job belongs to. The project may have been edited or replaced meanwhile.
pub(crate) enum TaskTarget {
    Install,
    Stems { track: TrackId, clip: Box<Clip>, session_dir: PathBuf, job_dir: PathBuf },
    Clean {
        track: TrackId,
        /// What the clip played when the job started.
        playing: AssetId,
        version: daw_core::CleanVersion,
        session_dir: PathBuf,
        rel_path: String,
    },
    Stretch {
        track: TrackId,
        clip: daw_core::ClipId,
        /// What the clip played when the job started.
        playing: AssetId,
        version: daw_core::StretchVersion,
        session_dir: PathBuf,
        rel_path: String,
    },
    Freeze { session_dir: PathBuf, job_dir: PathBuf },
    Notes { track: TrackId, clip: daw_core::ClipId, asset: AssetId, session_dir: Option<PathBuf> },
}

pub(crate) struct AiTask {
    pub(crate) title: String,
    pub(crate) state: Arc<TaskState>,
    target: TaskTarget,
    rx: Receiver<Result<TaskDone, String>>,
    started: Instant,
}

fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    if let Ok(pid) = i32::try_from(child.id()) {
        // The command was started as its own process group: this also ends its helpers.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Run `cmd` to its end, forwarding `PROGRESS <0..1> <text>` lines scaled into `from..to`, and keeping
/// a `NOTE <text>` line for the final message.
pub(crate) fn run_command(cmd: &mut Command, state: &TaskState, from: f32, to: f32) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let name = Path::new(cmd.get_program()).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start {name}: {e}"))?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());

    std::thread::scope(|scope| {
        if let Some(out) = stdout {
            scope.spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Some((num, text)) = line.strip_prefix("PROGRESS ").and_then(|r| r.split_once(' '))
                        && let Ok(f) = num.parse::<f32>()
                    {
                        state.set(from + (to - from) * f, text);
                    } else if let Some(note) = line.strip_prefix("NOTE ") {
                        state.set_note(note);
                    }
                }
            });
        }
        // Keep only the end of the error output: that is where the reason is.
        let errors = stderr.map(|mut err| {
            scope.spawn(move || {
                let (mut tail, mut buf) = (Vec::new(), [0u8; 4096]);
                while let Ok(n) = err.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    tail.extend_from_slice(&buf[..n]);
                    let extra = tail.len().saturating_sub(4096);
                    tail.drain(..extra);
                }
                String::from_utf8_lossy(&tail).into_owned()
            })
        });
        let status = loop {
            if state.is_cancelled() {
                kill_tree(&mut child);
                return Err(CANCELLED.into());
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(e) => return Err(format!("{name} failed: {e}")),
            }
        };
        let errors = errors.and_then(|h| h.join().ok()).unwrap_or_default();
        if status.success() {
            return Ok(());
        }
        let reason = errors.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no details given");
        Err(format!("{name} stopped ({status}): {}", reason.trim()))
    })
}

impl TaktApp {
    pub(crate) fn start_ai_task(
        &mut self,
        title: String,
        target: TaskTarget,
        work: impl FnOnce(&TaskState) -> Result<TaskDone, String> + Send + 'static,
    ) -> Result<(), String> {
        if let Some(t) = &self.ai_task {
            return Err(format!("Please wait, still busy: {}", t.title));
        }
        let state = Arc::new(TaskState::default());
        state.set(0.0, "Starting");
        let (tx, rx) = channel();
        let state_bg = state.clone();
        std::thread::Builder::new()
            .name("anti-logic-ai-task".into())
            .spawn(move || {
                let _ = tx.send(work(&state_bg));
            })
            .map_err(|e| format!("Could not start: {e}"))?;
        self.notice.clear();
        self.ai_task = Some(AiTask { title, state, target, rx, started: Instant::now() });
        Ok(())
    }

    pub(crate) fn cancel_ai_task(&mut self) {
        if let Some(t) = &self.ai_task {
            t.state.cancel();
        }
    }

    pub(crate) fn poll_ai_task(&mut self) {
        let Some(task) = &self.ai_task else {
            return;
        };
        let res = match task.rx.try_recv() {
            Ok(res) => res,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("it stopped unexpectedly".into()),
        };
        let Some(task) = self.ai_task.take() else {
            return;
        };
        match (res, task.target) {
            (Ok(TaskDone::Installed), _) => {
                self.notice = "Separation is ready. Right-click an audio clip to split it.".into();
            }
            (Ok(TaskDone::PluginInstalled(name)), _) => {
                self.start_plugin_scan(); // shows it in the list
                self.free_plugins_open = false;
                self.notice = format!("{name} is installed. It appears in the plugin list in a moment.");
            }
            (Ok(TaskDone::Notes(found)), TaskTarget::Notes { track, clip, asset, session_dir }) => {
                if self.project_folder == session_dir {
                    self.finish_clip_to_notes(track, clip, asset, &found);
                } else {
                    self.notice = "The notes are ready, but their project is no longer open.".into();
                }
            }
            (Ok(TaskDone::Stems(stems)), TaskTarget::Stems { track, clip, session_dir, job_dir }) => {
                if self.project_folder.as_ref() == Some(&session_dir) {
                    self.add_stem_tracks(track, &clip, stems);
                    let note = task.state.note();
                    if !note.is_empty() {
                        self.notice = format!("{} {note}", self.notice);
                    }
                } else {
                    let _ = std::fs::remove_dir_all(&job_dir);
                    self.notice = "Separation finished, but its project is no longer open.".into();
                }
            }
            (Ok(TaskDone::Cleaned(audio)), TaskTarget::Clean { track, playing, version, session_dir, rel_path }) => {
                let full = session_dir.join(&rel_path);
                let known = self.project.assets.iter().any(|a| a.id == version.original);
                if known && self.project_folder.as_ref() == Some(&session_dir) {
                    self.finish_clean(track, playing, version, rel_path, audio);
                } else {
                    let _ = full.parent().map(std::fs::remove_dir_all);
                    self.notice = "Cleaning finished, but its project is no longer open.".into();
                }
            }
            (Ok(TaskDone::Cleaned(audio)), TaskTarget::Stretch { track, clip, playing, version, session_dir, rel_path }) => {
                let known = self.project.assets.iter().any(|a| a.id == version.original);
                if known && self.project_folder.as_ref() == Some(&session_dir) {
                    self.finish_stretch(track, clip, playing, version, rel_path, audio);
                } else {
                    let _ = session_dir.join(&rel_path).parent().map(std::fs::remove_dir_all);
                    self.notice = "The speed change finished, but its project is no longer open.".into();
                }
            }
            (Ok(TaskDone::Saved(text)), TaskTarget::Freeze { job_dir, .. }) => {
                let _ = std::fs::remove_dir_all(&job_dir); // now inside the copy
                self.notice = text;
            }
            (Ok(TaskDone::Frozen(renders)), TaskTarget::Freeze { session_dir, job_dir }) => {
                if self.project_folder.as_ref() == Some(&session_dir) {
                    self.finish_freeze(renders);
                } else {
                    let _ = std::fs::remove_dir_all(&job_dir);
                    self.notice = "Recording the tracks finished, but the project is no longer open.".into();
                }
            }
            (Err(e), target) => {
                // Half-written files of this job only.
                match &target {
                    TaskTarget::Stems { job_dir, .. } | TaskTarget::Freeze { job_dir, .. } => {
                        let _ = std::fs::remove_dir_all(job_dir);
                    }
                    TaskTarget::Clean { session_dir, rel_path, .. } | TaskTarget::Stretch { session_dir, rel_path, .. } => {
                        let _ = session_dir.join(rel_path).parent().map(std::fs::remove_dir_all);
                    }
                    TaskTarget::Install | TaskTarget::Notes { .. } => {}
                }
                self.notice = if e == CANCELLED || e == audio_files::EXPORT_CANCELLED {
                    format!("Cancelled: {}", task.title)
                } else {
                    format!("{} failed: {e}", task.title)
                };
            }
            (Ok(_), _) => {} // every job returns its own kind of result
        }
        self.last_task_notice = self.notice.clone();
    }

    /// Put finished stems on their own tracks below the original, lined up with it exactly.
    fn add_stem_tracks(&mut self, source_track: TrackId, source: &Clip, stems: Vec<DecodedStem>) {
        let before = self.project.clone();
        let pos = self.project.tracks.iter().position(|t| t.id == source_track);
        let (gain_db, pan) = pos.map_or((0.0, 0.0), |i| {
            let s = &self.project.tracks[i].strip;
            (s.gain_db, s.pan)
        });
        let mut at = pos.map_or(self.project.tracks.len(), |i| i + 1);
        let count = stems.len();
        let mut first = None;
        for stem in stems {
            let (aid, tid, cid) = (self.ids.asset(), self.ids.track(), self.ids.clip());
            self.project.assets.push(Asset {
                id: aid,
                location: AssetLocation::Project { path: stem.out.rel_path },
                kind: AssetKind::Audio { sample_rate: self.sample_rate, frames: stem.audio.buffer.len() as u64 },
            });
            self.audio_assets.insert(aid, stem.audio.buffer);
            self.peaks.insert(aid, stem.audio.peaks);
            // Same trim, fades, loop, gain and direction as the original clip.
            let mut clip = source.clone();
            if let Clip::Audio { id, name, asset, .. } = &mut clip {
                *id = cid;
                *name = format!("{} · {name}", stem.out.label);
                *asset = aid;
            }
            first.get_or_insert((tid, cid));
            self.project.tracks.insert(
                at,
                Track {
                    id: tid,
                    name: stem.out.label,
                    strip: daw_core::ChannelStrip { gain_db, pan, ..Default::default() },
                    solo: false,
                    instrument: None,
                    clips: vec![clip],
                    automation: Vec::new(),
                    color_index: (at % 8) as u8,
                    locked: false,
                },
            );
            at += 1;
        }
        // Otherwise the song would play twice: once whole and once in parts.
        let muted = match pos.and_then(|i| self.project.tracks.get_mut(i)) {
            Some(t) if t.clips.len() == 1 && t.clips[0].id() == source.id() => {
                t.strip.muted = true;
                true
            }
            _ => false,
        };
        if let Some((tid, cid)) = first {
            self.selected_track = Some(tid);
            self.selected_clip = Some(cid);
        }
        self.sync_drafts();
        self.commit_edit("Separate Audio", before);
        self.invalidate_timeline();
        self.notice = if muted {
            format!("Split into {count} tracks. The original track is muted, not deleted.")
        } else {
            format!("Split into {count} tracks. Mute the original clip's track to hear only the parts.")
        };
    }

    pub(crate) fn ai_task_json(&self) -> serde_json::Value {
        match &self.ai_task {
            Some(t) => serde_json::json!({
                "running": true, "title": t.title, "status": t.state.status(),
                "percent": (t.state.fraction() * 100.0).round(),
            }),
            None => serde_json::json!({
                "running": false, "last_result": self.last_task_notice,
                "separation_installed": neural_worker::separation_available(&self.app_config),
            }),
        }
    }

    /// Cards in the corner for whatever is running in the background.
    pub(crate) fn background_cards(&self) -> Option<Element<'_, Message>> {
        let mut cards = column![].spacing(8);
        let mut any = false;
        if let Some(t) = &self.ai_task {
            let frac = t.state.fraction();
            let secs = t.started.elapsed().as_secs();
            let mut status = if t.state.is_cancelled() {
                "Cancelling…".into()
            } else if frac > 0.0 {
                format!("{:.0}%  ·  {}", frac * 100.0, t.state.status())
            } else {
                format!("{}…", t.state.status())
            };
            if secs >= 60 {
                status.push_str(&format!("  ·  {} min", secs / 60)); // shows that it is still alive
            }
            cards = cards.push(progress_card(&t.title, frac, status, Message::CancelAiTask));
            any = true;
        }
        if let Some((title, frac, status)) = self.export_card_data() {
            cards = cards.push(progress_card(&title, frac, status, Message::CancelExport));
            any = true;
        }
        any.then(|| {
            container(cards)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(iced::alignment::Horizontal::Right)
                .align_y(iced::alignment::Vertical::Bottom)
                .padding(iced::Padding { top: 0.0, right: 16.0, bottom: 86.0, left: 0.0 })
                .into()
        })
    }
}

fn progress_card(title: &str, frac: f32, status: String, cancel: Message) -> Element<'static, Message> {
    let title = crate::timeline::truncate_canvas_text(title, 230.0, 11.0);
    container(
        column![
            row![
                text(title).size(12.5).color(theme::text_primary()).width(Length::Fill),
                button(text("Cancel").size(12.0)).style(theme::btn_control).padding([3, 9]).on_press(cancel),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
            iced::widget::progress_bar(0.0..=1.0, frac).girth(Length::Fixed(7.0)),
            text(status).size(12.0).color(theme::text_secondary()),
        ]
        .spacing(7),
    )
    .padding([10, 12])
    .width(Length::Fixed(330.0))
    .style(theme::panel_style)
    .into()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn commands_report_progress_and_notes() {
        let state = TaskState::default();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "echo PROGRESS 0.5 Halfway; echo NOTE Used the fast method."]);
        run_command(&mut cmd, &state, 0.0, 1.0).unwrap();
        assert!((state.fraction() - 0.5).abs() < 0.01);
        assert_eq!(state.status(), "Halfway");
        assert_eq!(state.note(), "Used the fast method.");
    }
}
