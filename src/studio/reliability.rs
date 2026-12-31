//! 用 studio.ps1 -VerifyCore 加载同一构建的原生库。所有输入在临时工程内生成。
use super::*;
use crate::studio::{
    render::ExportJob,
    session::StudioSession,
    song::{
        BuiltinEffect, EffectSource, MidiControlEvent, MidiController, ParamTarget,
        PluginParameterValue,
    },
};
use std::fs;

fn project() -> Result<(tempfile::TempDir, Workbench)> {
    let dir = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
    let wb = Workbench::open(dir.path().join("回归.bar"), true)?;
    Ok((dir, wb))
}

fn signal(wb: &mut Workbench, seconds: usize, start: usize) -> Result<u32> {
    let path = wb.path.with_file_name("输入.wav");
    let frames = seconds * 48000;
    let data = (0..frames).flat_map(|i| {
        let sample = if (start..start + 960).contains(&i) {
            (i as f64 * 440. * std::f64::consts::TAU / 48000.).sin() * 0.35
        } else {
            0.
        };
        [sample, sample]
    });
    fs::write(&path, analysis::wave(data, frames, None))?;
    let id = wb.import_audio(None, 0, &path)?;
    Ok(wb.project.audio_clip(id).unwrap().0.id)
}

fn proposal(wb: &mut Workbench, change: Change) -> Result<()> {
    let group = Workbench::build_group(
        &wb.project,
        PlannedGroup {
            title: "回归".into(),
            rationale: String::new(),
            depends_on: vec![],
            changes: vec![change],
        },
        1,
    )?;
    wb.install_variants(
        vec![(
            "主方案".into(),
            Candidate {
                groups: vec![group],
            },
        )],
        true,
    )
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_25_saved_edit_reopens() -> Result<()> {
    let (_dir, mut wb) = project()?;
    wb.dispatch(Command::CreateFirstClip(None))?;
    let expected = wb.project.clone();
    let path = wb.path.clone();
    drop(wb);
    let mut wb = Workbench::open(path, true)?;
    assert!(wb.project == expected);
    wb.dispatch(Command::Undo)?;
    assert!(wb.project.tracks.is_empty());
    wb.dispatch(Command::Redo)?;
    assert_eq!(wb.project.end(), expected.end());
    Ok(())
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_02_retry_requires_persistence() -> Result<()> {
    let (_dir, mut wb) = project()?;
    let track = wb.dispatch(Command::Edit(Change::AddTrack))?.unwrap();
    let path = wb.path.clone();
    let journal = wb.recovery_path();
    wb.pending_midi = Some((
        track,
        120,
        MidiTake {
            curves:vec![],raw_mpe:vec![],
            length: 960,
            notes: vec![Note {
                id: 0,
                start: 40,
                length: 180,
                pitch: 62,
                velocity: 91,
            }],
            controls: vec![MidiControlEvent {
                tick: 8,
                controller: MidiController::Cc(64),
                value: 127,
            }],
        },
    ));
    use std::os::windows::fs::OpenOptionsExt;
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)?;
    assert!(wb.stop_recording().is_err() && journal.is_file());
    drop(lock);
    wb.set_autosave(false)?;
    wb.stop_recording()?;
    assert!(journal.is_file(), "手动保存前不能删除恢复数据");
    drop(wb);
    let mut wb = Workbench::open(path.clone(), true)?;
    assert!(wb.recording_pending());
    let clip = wb.stop_recording()?.unwrap();
    wb.pending_midi = Some((
        track,
        1440,
        MidiTake {
            curves:vec![],raw_mpe:vec![],
            length: 960,
            notes: vec![Note {
                id: 0,
                start: 0,
                length: 240,
                pitch: 72,
                velocity: 84,
            }],
            controls: Vec::new(),
        },
    ));
    wb.stop_recording()?;
    drop(wb);
    let mut wb = Workbench::open(path.clone(), true)?;
    assert_eq!(wb.stop_recording()?, Some(clip));
    assert!(wb.recording_pending());
    wb.stop_recording()?;
    assert!(!wb.recording_pending());
    let backup = fs::read(&journal)?;
    wb.dispatch(Command::Undo)?;
    wb.save()?;
    assert!(!journal.exists());
    drop(wb);
    fs::write(&journal, backup)?;
    let mut wb = Workbench::open(path, true)?;
    assert!(!wb.recording_pending() && !journal.exists());
    let (t, c) = wb.project.clip(clip).unwrap();
    let p = wb.project.pattern(c);
    assert_eq!((t.clips.len(), c.start, p.length), (1, 120, 960));
    assert_eq!(
        (
            p.notes[0].pitch,
            p.notes[0].velocity,
            p.notes[0].start,
            p.notes[0].length
        ),
        (62, 91, 40, 180)
    );
    assert_eq!(p.midi_controls[0].value, 127);
    wb.dispatch(Command::Redo)?;
    assert_eq!(wb.project.tracks[0].clips.len(), 2);
    let second = wb.project.tracks[0].clips.last().unwrap();
    assert_eq!(wb.project.pattern(second).notes[0].pitch, 72);
    Ok(())
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_02_recover_unsaved_recording_tracks() -> Result<()> {
    let (_dir, mut wb) = project()?;
    wb.save()?;
    wb.set_autosave(false)?;
    let path = wb.path.clone();
    let midi = wb.dispatch(Command::Edit(Change::AddTrack))?.unwrap();
    for _ in 0..3 {
        wb.pending_midi = Some((midi, 120, MidiTake {
            curves:vec![],raw_mpe:vec![],
            length: 480,
            notes: vec![Note { id: 0, start: 0, length: 90, pitch: 68, velocity: 98 }],
            controls: vec![],
        }));
        wb.stop_recording()?;
    }
    let audio = wb.dispatch(Command::Edit(Change::AddAudioTrack))?.unwrap();
    let folder = path.with_extension("barstride-audio");
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("take-5001634291b54d3994772052773222db_1.wav"), analysis::wave(std::iter::repeat_n(0.1, 960), 480, None))?;
    wb.pending_recording = Some(AudioTake::One((audio, AudioClip {
        file: "take-5001634291b54d3994772052773222db_1.wav".into(), sample_rate: 48000, frames: 480, source_frames: 480,
        ..Default::default()
    })));
    wb.stop_recording()?;
    drop(wb);

    let mut wb = Workbench::open(path.clone(), true)?;
    assert!(wb.project.tracks.is_empty());
    let other = wb.dispatch(Command::Edit(Change::AddTrack))?.unwrap();
    let first = wb.stop_recording()?.unwrap();
    assert_ne!(other, midi);
    assert_eq!(wb.project.clip(first).unwrap().0.id, midi);
    wb.save()?;
    drop(wb);
    let mut wb = Workbench::open(path.clone(), true)?;
    wb.stop_recording()?;
    wb.stop_recording()?;
    assert_eq!(wb.project.track_mut(midi)?.clips.len(), 3);
    let second = wb.stop_recording()?.unwrap();
    assert_eq!(wb.project.audio_clip(second).unwrap().0.id, audio);
    wb.dispatch(Command::Undo)?;
    assert!(wb.project.tracks.iter().all(|t| t.id != audio));
    wb.dispatch(Command::Redo)?;
    wb.save()?;
    drop(wb);
    let wb = Workbench::open(path, true)?;
    assert!(!wb.recording_pending() && !wb.recovery_path().exists());
    assert_eq!(wb.project.tracks.len(), 3);
    Ok(())
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_05_only_deleted_send_depends_on_its_curve() -> Result<()> {
    let (_dir, mut wb) = project()?;
    let track = wb.dispatch(Command::Edit(Change::AddTrack))?.unwrap();
    let b = wb.dispatch(Command::Edit(Change::AddBus))?.unwrap();
    let c = wb.dispatch(Command::Edit(Change::AddBus))?.unwrap();
    let send = |bus, db| Change::SetTrackSend {
        track,
        bus,
        db,
        tap: None,
    };
    for bus in [b, c] {
        wb.dispatch(Command::Edit(send(bus, Some(-6))))?;
    }
    let curve = |bus| Change::SetMixAutomation {
        track,
        lane: crate::studio::song::MixAutomationLane {
            target: ParamTarget::Send { bus },
            points: serde_json::from_str(
                r#"[{"tick":0,"value":220000},{"tick":96,"value":800000}]"#,
            )
            .unwrap(),
        },
    };
    proposal(&mut wb, Change::DeleteTrack { track: b })?;
    wb.dispatch(Command::Edit(curve(c)))?;
    wb.candidate_preview(wb.candidate.as_ref().unwrap())?;
    wb.dispatch(Command::Edit(curve(b)))?;
    let prior = wb.project.clone();
    assert!(wb.accept().is_err() && wb.project == prior, "删除 Bus 不应停用新画的发送曲线");
    proposal(&mut wb, Change::DeleteTrack { track: b })?;
    let mut group = wb.candidate.as_ref().unwrap().groups[0].clone();
    assert!(group.details().iter().any(|s| s.contains("停用")));
    assert_eq!(group.impact(&wb.project, None)["tracks"], serde_json::json!([track, b]));
    group.write_scope = Some(crate::studio::candidate::WriteScope {
                controller: None,
        track: Some(b), clip: None, range: None, notes: vec![],
    });
    assert!(group.check_scope(&wb.project).is_err());
    wb.accept()?;
    assert_eq!(wb.project.tracks[0].mix_automation.len(), 1);
    assert!(wb.project.tracks[0].mix_automation[0].target == ParamTarget::Send { bus: c });
    wb.dispatch(Command::Undo)?;
    assert_eq!(wb.project.tracks[0].mix_automation.len(), 2);
    wb.dispatch(Command::Undo)?;
    proposal(&mut wb, send(b, None))?;
    wb.dispatch(Command::Edit(curve(b)))?;
    let prior = wb.project.clone();
    assert!(
        wb.accept().is_err() && wb.project == prior,
        "新绘制的同目标曲线未触发冲突"
    );
    proposal(&mut wb, send(b, None))?;
    assert!(
        wb.candidate.as_ref().unwrap().groups[0]
            .details()
            .iter()
            .any(|s| s.contains("停用"))
    );
    wb.accept()?;
    assert_eq!(wb.project.tracks[0].mix_automation.len(), 1);
    assert!(wb.project.tracks[0].mix_automation[0].target == ParamTarget::Send { bus: c });
    wb.dispatch(Command::Undo)?;
    assert_eq!(wb.project.tracks[0].mix_automation.len(), 2);
    wb.dispatch(Command::Redo)?;
    let path = wb.path.clone();
    drop(wb);
    let wb = Workbench::open(path, true)?;
    assert_eq!(wb.project.tracks[0].detached_automation.len(), 1);
    Ok(())
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_06_missing_plugin_blocks_final_render() -> Result<()> {
    let (dir, mut wb) = project()?;
    let track = signal(&mut wb, 1, 2000)?;
    let output = dir.path().join("总混.wav");
    ExportJob::export_wav(&wb, &output)?;
    let before = fs::read(&output)?;
    let path = dir.path().join("缺失.vst3").to_string_lossy().into_owned();
    wb.project.apply(Change::AddEffect {
        track,
        source: EffectSource::Vst3 {
            path,
            class_uid: Some("1234567890ABCDEF1234567890ABCDEF".into()),
        },
    })?;
    let error = ExportJob::export_wav(&wb, &output).expect_err("缺失插件不应无提示导出");
    assert!(error.to_string().contains("VST3"), "{error}");
    let before_freeze = wb.project.clone();
    let error = wb.set_track_frozen(track, true).expect_err("缺失插件不应允许冻结");
    assert!(error.to_string().contains("VST3") && wb.project == before_freeze);
    assert_eq!(fs::read(&output)?, before);
    Ok(())
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_07_changed_asset_preserves_output() -> Result<()> {
    let (dir, mut wb) = project()?;
    let track = signal(&mut wb, 1, 2000)?;
    signal(&mut wb, 1, 8000)?;
    let output = dir.path().join("总混.wav");
    ExportJob::export_wav(&wb, &output)?;
    let before = fs::read(&output)?;
    let clip = &wb.project.tracks[0].audio_clips[0];
    let source = wb.path.with_extension("barstride-audio").join(&clip.file);
    let offline = dir.path().join("离线.wav");
    wb.engine
        .release_audio_file_paths(std::slice::from_ref(&source))?;
    fs::rename(&source, &offline)?;
    assert!(wb.set_track_frozen(track, true).is_err());
    assert!(
        ExportJob::export_wav(&wb, &output).is_err(),
        "打开工程后丢失的文件被忽略"
    );
    assert_eq!(fs::read(&output)?, before);
    let mut modified = fs::read(&offline)?;
    let last = modified.len() - 1;
    modified[last] ^= 1;
    fs::write(&source, &modified)?;
    assert!(wb.set_track_frozen(track, true).is_err());
    assert!(wb.project.tracks[0].frozen.is_none());
    assert!(ExportJob::export_wav(&wb, &output).is_err());
    fs::rename(&offline, &source)?;
    ExportJob::export_wav(&wb, &output)?;
    let before = fs::read(&output)?;
    let project = wb.path.clone();
    drop(wb);
    let mut session = StudioSession::open(project)?;
    session.begin_render(output.clone(), Default::default(), false, true, false)?;
    assert!(
        fs::rename(&source, &offline).is_err(),
        "导出未持有正在使用的文件"
    );
    session.dispatch(crate::studio::session::Action::CancelExport)?;
    session
        .workbench
        .engine
        .release_audio_file_paths(std::slice::from_ref(&source))?;
    fs::rename(&source, &offline)?;
    assert_eq!(fs::read(&output)?, before);
    Ok(())
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_08_frozen_stem_tail() -> Result<()> {
    let (dir, mut wb) = project()?;
    let track = signal(&mut wb, 2, 91200)?;
    let next = wb.project.timing().tick_at_seconds(2.15);
    fs::write(wb.path.with_file_name("输入.wav"), analysis::wave(std::iter::repeat_n(0.2, 1920), 960, None))?;
    wb.import_audio(Some(track), next, &wb.path.with_file_name("输入.wav"))?;
    signal(&mut wb, 10, 480000)?;
    let fx = wb
        .dispatch(Command::Edit(Change::AddEffect {
            track,
            source: EffectSource::Builtin {
                effect: BuiltinEffect::Delay,
            },
        }))?
        .unwrap();
    for (parameter, value) in [(0, 499499), (1, 0), (2, 500000)] {
        wb.dispatch(Command::Edit(Change::PluginParameter {
            track,
            value: PluginParameterValue {
                instrument: false,
                effect_id: Some(fx),
                parameter,
                value,
            },
        }))?;
    }
    let path = wb.path.clone();
    wb.save()?;
    drop(wb);
    let mut session = StudioSession::open(path)?;
    let peak = |file: &Path, start| -> Result<f32> {
        let mut high = 0f32;
        crate::studio::reference_audio::read_mono_frames(file, start, 4800, |data, sr| {
            assert_eq!(sr, 48000);
            high = data.iter().map(|v| v.abs()).fold(high, f32::max);
            Ok(())
        })?;
        Ok(high)
    };
    let mut controls: Vec<f32> = vec![];
    for frozen in [false, true] {
        let wb = &mut session.workbench;
        if frozen {
            wb.set_track_frozen(track, true)?;
            let audio = &wb.project.tracks[0].frozen.as_ref().unwrap().audio;
            assert!(peak(&wb.path.with_extension("barstride-audio").join(&audio.file), 112800)? > 0.01);
        }
        let folder = dir.path().join(if frozen { "冻结" } else { "现场" });
        let spec = serde_json::from_str(
            r#"{"bits":32,"stems":["isolated","pre_fader","post_fader","dry"]}"#,
        )?;
        session.begin_render(folder.clone(), spec, true, false, true)?;
        let mut levels = vec![];
        for label in ["独奏", "推子前", "推子后", "干声"] {
            let name = format!("{track:03}-{label}-");
            let file = fs::read_dir(&folder)?
                .flatten()
                .find(|e| e.file_name().to_string_lossy().starts_with(&name))
                .ok_or("缺少分轨")?;
            levels.push(peak(&file.path(), 112800)?);
        }
        eprintln!("冻结 {frozen}，回声峰值 {levels:?}");
        assert!(levels[..3].iter().all(|p| *p > 0.01) && levels[3] < 0.0001);
        if frozen {
            for (a, b) in levels.iter().zip(&controls) {
                assert!((a - b).abs() < 0.002);
            }
        }
        controls = levels;
        let end = session.workbench.project.timing().tick_at_seconds(2.0);
        for tail in [serde_json::json!(800), serde_json::json!("auto")] {
            let folder = dir.path().join(format!("选区-{frozen}-{}", if tail.is_number() { "定长" } else { "自动" }));
            let spec = serde_json::from_value(serde_json::json!({
                "bits":32, "end_tick":end, "tail_ms":tail, "stems":["isolated","pre_fader","post_fader","dry"]
            }))?;
            session.begin_render(folder.clone(), spec, true, false, true)?;
            let mut checked = 0;
            for file in fs::read_dir(folder)?.flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if name == "总混.wav" || name.starts_with(&format!("{track:03}-")) {
                    checked += 1;
                    assert_eq!(peak(&file.path(), 112800)? > 0.01, !name.contains("干声"), "{name} 冻结 {frozen} 尾音 {tail}");
                    assert!(peak(&file.path(), 100800)? < 0.0001, "选区后有新音混入 {name}");
                }
            }
            assert_eq!(checked, 5);
        }
    }
    Ok(())
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_01_close_checks_final_revision() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
    let path = dir.path().join("退出.bar");
    let mut session = StudioSession::open(path.clone())?;
    session.workbench.dispatch(Command::CreateFirstClip(None))?;
    session.workbench.set_autosave(false)?;
    let baseline = fs::read(&path)?;
    session
        .workbench
        .dispatch(Command::Edit(Change::AddTrack))?;
    assert!(!session.request_close(|| None)?);
    assert!(session.prepare_project_switch(None).is_err());
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)?;
    assert!(session.request_close(|| Some(true)).is_err());
    assert_eq!(fs::read(&path)?, baseline);
    assert_eq!(session.workbench.project.tracks.len(), 2);
    drop(lock);
    assert!(session.request_close(|| Some(true))?);
    drop(session);
    let mut session = StudioSession::open(path.clone())?;
    assert_eq!(session.workbench.project.tracks.len(), 2);
    session
        .workbench
        .dispatch(Command::Edit(Change::AddTrack))?;
    assert!(session.request_close(|| Some(false))?);
    drop(session);
    let mut session = StudioSession::open(path)?;
    assert_eq!(session.workbench.project.tracks.len(), 2);
    assert!(session.request_close(|| panic!("干净工程不应弹窗"))?);
    Ok(())
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_03_replacement_rejects_stale_review() -> Result<()> {
    use crate::studio::session::Action;
    let dir = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
    let mut session = StudioSession::open(dir.path().join("替换.bar"))?;
    let wb = &mut session.workbench;
    let track = wb.dispatch(Command::Edit(Change::AddTrack))?.unwrap();
    let mix = |db| Change::Mix {
        track,
        mix: Mix {
            db,
            ..Default::default()
        },
    };
    proposal(wb, mix(-10))?;
    wb.variants.push(wb.variants[0].clone());
    let initial = wb.review_id()?;
    wb.select_variant(1)?;
    wb.toggle_group(1, false)?;
    wb.select_variant(0)?;
    assert!(wb.check_review(initial.as_deref()).is_err());
    let old = wb.review_id()?.unwrap();
    proposal(wb, mix(-12))?;
    let current = wb.review_id()?.unwrap();
    let before = wb.project.clone();
    let history = wb.history();
    for action in [
        Action::Accept,
        Action::Discard,
        Action::ToggleCandidateGroup {
            group: 1,
            enabled: false,
        },
        Action::ToggleCandidateSection {
            section: 1,
            enabled: false,
        },
        Action::SelectVariant { variant: 0 },
    ] {
        let err = session.checked_dispatch(action, Some(&old)).unwrap_err();
        assert!(err.to_string().contains("重新审查"));
        assert!(session.workbench.project == before);
        assert_eq!(session.workbench.history(), history);
        assert_eq!(session.review_id()?.as_deref(), Some(current.as_str()));
    }
    session
        .workbench
        .dispatch(Command::Edit(Change::AddTrack))?;
    session.checked_dispatch(Action::Accept, Some(&current))?;
    assert_eq!(session.workbench.project.tracks[0].mix.db, -12);
    assert!(
        session
            .checked_dispatch(Action::Accept, Some(&current))
            .is_err()
    );
    session.workbench.dispatch(Command::Undo)?;
    assert_eq!(session.workbench.project.tracks.len(), 2);
    assert!(session.workbench.project.tracks[0].mix == before.tracks[0].mix);
    Ok(())
}

#[test]
#[ignore = "由核心验收统一运行"]
fn bs_04_missing_target_never_widens_scope() -> Result<()> {
    use crate::studio::agent::TaskTarget;
    let mut song = Song::empty();
    let track = song.apply(Change::AddTrack)?.unwrap();
    let other = song.apply(Change::AddTrack)?.unwrap();
    let clip = song.add_midi_take(
        track,
        0,
        4 * BAR,
        vec![Note {
            id: 0,
            start: 0,
            length: 120,
            pitch: 61,
            velocity: 88,
        }],
        vec![],
    )?;
    let note = song.pattern(song.clip(clip).unwrap().1).notes[0].id;
    let mut target = TaskTarget {
        clip,
        track: 1,
        track_id: Some(track),
        start: 0,
        length: 4 * BAR,
        section: None,
        first_bar: Some(1),
        last_bar: Some(2),
        note_ids: vec![note],
        bar_ticks: Some(BAR),
    };
    let original = target.resolve(&song, None, None)?;
    assert_eq!(original.notes, vec![note]);
    assert_eq!(original.range, Some((1, 2)));
    let mut changed = song.clone();
    changed.apply(Change::MoveClipToTrack {
        clip,
        track: other,
        start: 0,
    })?;
    assert!(target.resolve(&changed, None, None).is_err());
    target.note_ids.push(999);
    assert!(target.resolve(&song, None, None).is_err());
    target.note_ids.pop();
    song.apply(Change::DeleteClip { clip })?;
    assert!(target.resolve(&song, None, None).is_err());
    target.clip = 0;
    target.note_ids.clear();
    let bars = target.resolve(&song, None, None)?;
    assert!(bars.clip.is_none() && bars.range == Some((1, 2)));
    target.section = Some(999);
    assert!(target.resolve(&song, None, None).is_err());
    target.section = None;
    target.last_bar = None;
    assert!(target.resolve(&song, None, None).is_err());
    Ok(())
}

fn measured_phrase(wb: &mut Workbench, drum: bool) -> Result<(u32, u32, u32)> {
    use crate::studio::song::BuiltinInstrument;
    let source = wb.path.with_file_name("试奏.wav");
    let samples = (0..48000).flat_map(|i| {
        let t = i as f64 / 48000.;
        let x = 0.4
            * (t * std::f64::consts::TAU * 330.).sin()
            * if drum { (-t / 0.06).exp() } else { 1. };
        [x, x]
    });
    fs::write(&source, analysis::wave(samples, 48000, None))?;
    let reference = wb.import_audio(None, 0, &source)?;
    let track = wb.project.add_track(if drum {
        BuiltinInstrument::CustomDrums
    } else {
        BuiltinInstrument::Synth
    })?;
    let clip = wb.project.add_midi_take(
        track,
        0,
        BAR,
        vec![Note {
            id: 0,
            start: 0,
            length: if drum { 960 } else { BAR },
            pitch: if drum { 36 } else { 64 },
            velocity: 98,
        }],
        vec![],
    )?;
    Ok((reference, track, clip))
}

fn stage_tone(wb: &mut Workbench, request: serde_json::Value) -> Result<()> {
    use crate::studio::{session::BatchRequest, tone};
    let before = wb.project.clone();
    let result = tone::run(wb, serde_json::from_value(request)?, None)?;
    assert!(wb.project == before);
    let groups = &result["optimization"]["groups"];
    assert!(groups[0]["args"]["tone_evidence"].is_string());
    let batch: BatchRequest = serde_json::from_value(serde_json::json!({
        "expected_revision":before.revision,"expected_candidate":null,"groups":groups
    }))?;
    batch.stage(wb)?;
    assert!(wb.project == before);
    Ok(())
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_14_legacy_drum_pad_uses_verified_frames() -> Result<()> {
    let (_dir, mut wb) = project()?;
    let (reference, track, clip) = measured_phrase(&mut wb, true)?;
    let pattern = wb.project.editable_pattern(clip)?;
    pattern.notes[0].pitch = 37;
    pattern.midi_chain = serde_json::from_str(r#"[{"kind":"transpose","semitones":-1}]"#)?;
    let samples = (0..24000).flat_map(|i| {
        let x = 0.4 * (i as f64 * std::f64::consts::TAU * 330. / 48000.).sin();
        [x, x]
    });
    let wav = analysis::wave(samples, 24000, None);
    for key in [36, 37] {
        wb.set_drum_pad(track, key, Some(("鼓.wav", &wav)), false)?;
    }
    let mut pad = wb.project.tracks[1].drum_pads[&36].clone();
    pad.frames = 23;
    assert!(wb.sample_info(&pad).is_err());
    wb.project.tracks[1].drum_pads.get_mut(&36).unwrap().frames = 0;
    let other = wb.project.tracks[1].drum_pads[&37].clone();
    stage_tone(
        &mut wb,
        serde_json::json!({"clip":reference,"track":track,"first_bar":1,
        "last_bar":1,"sample_key":36,"optimize":true}),
    )?;
    wb.accept()?;
    assert_eq!(wb.project.tracks[1].drum_pads[&36].frames, 24000);
    assert_eq!(wb.project.tracks[1].drum_pads[&37], other);
    wb.dispatch(Command::Undo)?;
    assert_eq!(wb.project.tracks[1].drum_pads[&36].frames, 0);
    Ok(())
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_16_trial_rechecks_final_projection() -> Result<()> {
    use crate::studio::agent_evidence::{ClipRead, ReadEvidence};
    use crate::studio::song::MidiControlPoint;
    let (_dir, mut wb) = project()?;
    let (reference, track, clip) = measured_phrase(&mut wb, false)?;
    let limited = crate::studio::tone::run(
        &wb,
        serde_json::from_value(serde_json::json!({"clip":reference,"track":track,
            "first_bar":1,"last_bar":1,"profiles":["builtin:synth/bright_lead"],
            "optimize":true,"render_budget":1}))?,
        None,
    )?;
    assert_eq!(limited["render_budget"]["used"], 1);
    assert_eq!(limited["optimization"]["status"], "budget_exhausted");
    assert!(wb.render_ceiling.get().is_none() && wb.candidate.is_none());
    stage_tone(
        &mut wb,
        serde_json::json!({"clip":reference,"track":track,"first_bar":1,
        "last_bar":1,"profiles":["builtin:synth/bright_lead"],"optimize":true}),
    )?;
    let measured = wb.candidate.clone().unwrap();
    let read = ReadEvidence::Clip(ClipRead::capture(&wb.project, clip, 0..BAR)?);
    let mut draft = wb.project.clone();
    draft.editable_pattern(clip)?.midi_chain = serde_json::from_str(r#"[{"kind":"transpose","semitones":12}]"#)?;
    wb.commit(draft, History::New("调整 MIDI 处理链".into()), false)?;
    assert!(read.check(&wb.project).is_err());
    assert!(wb.candidate_preview(&measured).is_err());
    wb.dispatch(Command::Undo)?;
    read.check(&wb.project)?;
    wb.candidate_preview(&measured)?;
    let other = wb.dispatch(Command::Edit(Change::AddTrack))?.unwrap();
    proposal(
        &mut wb,
        Change::Mix {
            track: other,
            mix: Mix {
                db: -17,
                ..Default::default()
            },
        },
    )?;
    let independent = wb.candidate.clone().unwrap();
    wb.install_variants(
        vec![("试奏".into(), measured), ("独立".into(), independent)],
        true,
    )?;
    wb.dispatch(Command::Edit(Change::SetMidiControls {
        clip,
        controller: MidiController::Cc(11),
        points: vec![MidiControlPoint {
            tick: 24,
            value: 45,
        }],
    }))?;
    assert!(wb.accept().is_err());
    wb.select_variant(1)?;
    wb.candidate_preview(wb.candidate.as_ref().unwrap())?;
    let independent_review = wb.review_id()?;
    assert!(wb.select_variant(0).is_err());
    assert_eq!(wb.variant, 1);
    assert_eq!(wb.review_id()?, independent_review);
    wb.candidate_preview(wb.candidate.as_ref().unwrap())?;
    wb.dispatch(Command::Undo)?;
    wb.select_variant(0)?;
    wb.project.track_mut(other)?.name = "伴奏".into();
    wb.accept()?;
    assert_eq!(wb.project.track_mut(other)?.name, "伴奏");
    Ok(())
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_23_matched_review_preserves_project() -> Result<()> {
    let (_dir, mut wb) = project()?;
    let track = signal(&mut wb, 2, 24000)?;
    let mut mix = wb.project.track_mut(track)?.mix;
    mix.db += 6;
    proposal(&mut wb, Change::Mix { track, mix })?;
    let original = wb.project.clone();
    let candidate = wb.candidate_preview(wb.candidate.as_ref().unwrap())?;
    let request = serde_json::from_str(r#"{"first_bar":1,"last_bar":1}"#)?;
    let (report, _, _) = analysis::review_pair(
        &wb,
        &original,
        &candidate,
        request,
        "bench",
        false,
        analysis::ReviewLevel::LoudnessMatched,
    )?;
    assert_eq!(report["level_mode"], "loudness_matched");
    assert!(report["loudness_match"]["delta_lu"].as_f64().unwrap().abs() <= 0.1);
    assert!(original == wb.project);
    Ok(())
}

#[test]
#[ignore = "需要同版本引擎"]
fn bs_26_desktop_and_external_agent_share_review() -> Result<()> {
    use crate::studio::{protocol::Client, session::Action};
    use serde_json::{Value, json};

    let dir = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
    let path = dir.path().join("在线.bar");
    let mut session = StudioSession::open(path.clone())?;
    let clip = session.dispatch(Action::CreateFirstClip { track: None })?.unwrap();
    let mut client = Client::attached();
    let mut request = |session: &mut StudioSession, value: Value| {
        let bytes = serde_json::to_vec(&value).unwrap();
        let size = bytes.len();
        client.handle(session, (bytes, size)).expect("非测量命令应立即完成").0
    };
    let before = fs::read(&path)?;
    let context = session.context_id()?;
    let query = json!({"op":"agent_tool","context_id":context,"name":"time_map","args":{"tick":960}});
    let clock = request(&mut session, query.clone());
    let mut expected=request(&mut session, json!({"op":"time_map","tick":960}))["data"].clone();
    expected["tool_calls_left"]=json!(crate::studio::tool_contract::TOOL_CALLS-1);
    assert_eq!(clock["data"]["result"],expected);
    let note = Note { id: 0, start: 0, pitch: 68, length: 240, velocity: 88 };
    let proposal = request(&mut session, json!({"op":"agent_tool","context_id":context,
        "name":"propose_note_batch","args":{"clip":clip,"title":"动机",
        "operations":[{"kind":"insert","note":note}]}}));
    assert_eq!(proposal["ok"], true, "{proposal}");
    let id = proposal["data"]["candidate_review_id"].as_str();
    assert_eq!(id, session.desktop_snapshot(Some(0))["candidate"]["reviewId"].as_str());
    assert_eq!(request(&mut session, query)["error_info"]["code"], "STALE_CONTEXT");
    for kind in ["accept", "discard", "add_track"] {
        let denied = request(&mut session, json!({"op":"dispatch","action":{"kind":kind}}));
        assert_eq!(denied["error_info"]["code"], "CANDIDATE_ONLY");
    }
    let replace = || Action::ProposeInsert { clip, notes: vec![note.clone()], replace: true };
    session.checked_dispatch(replace(), id)?;
    let installed = session.review_id()?;
    let version = session.workbench.candidate_version_id()?;
    let review = session.prepare_blind_review(true, 0, Default::default())?;
    session.checked_dispatch(replace(), installed.as_deref())?;
    assert_eq!(version, session.workbench.candidate_version_id()?);
    assert!(session.submit_blind_review(review["review_id"].as_str().unwrap(), "无法区分", None).is_err());
    assert!(session.checked_dispatch(Action::Accept, installed.as_deref()).is_err());
    let reply = request(&mut session, json!({"op":"quit"}));
    assert_eq!(reply["ok"], true);
    assert!(StudioSession::open(path.clone()).is_err());
    assert_eq!(fs::read(path)?, before);
    Ok(())
}
