//! One test per defect fixed in the review pass, so each stays fixed.
use genex_dom_player::{
    bundle,
    calibration::MeshHistory,
    media::{self, LoadJob},
    mesh::WarpMesh,
    prefs::Prefs,
    projection,
    show::cue_progress,
    state::{CueSettings, Output, PlaylistItem, Projection, Session, View},
};
use image::{Rgba, RgbaImage};
use std::time::{Duration, Instant};

#[test]
fn mesh_header_must_name_a_real_projection_and_may_follow_a_byte_order_mark() {
    let text = WarpMesh::identity(3, 3, 1.).to_text();
    assert!(WarpMesh::parse(&format!("\u{feff}{text}")).is_ok());
    // Code 6 is the app's own "prewarped" marker, never a mesh type.
    let (_, body) = text.split_once('\n').unwrap();
    let error = WarpMesh::parse(&format!("6\n{body}")).unwrap_err();
    assert!(error.to_string().contains("header 6"), "{error}");
}

#[test]
fn redo_during_an_open_edit_keeps_history_intact() {
    let first = WarpMesh::identity(3, 3, 1.);
    let second = WarpMesh::identity(4, 4, 1.);
    let mut current = Some(first.clone());
    let mut history = MeshHistory::new(&current);
    history.apply(&mut current, second.clone()).unwrap();
    history.undo(&mut current);
    assert_eq!(current.as_ref(), Some(&first));
    // The calibration panel opens an edit snapshot before the Redo button is pressed.
    history.begin_edit(&current);
    history.redo(&mut current);
    history.end_edit(&current);
    assert_eq!(current.as_ref(), Some(&second));
    history.undo(&mut current);
    assert_eq!(current.as_ref(), Some(&first));
    assert!(!history.can_undo(), "redo left a spurious undo step");
    assert!(history.can_redo());
}

#[test]
fn edit_snapshot_is_built_once_per_edit() {
    let mut current = Some(WarpMesh::identity(3, 3, 1.));
    let before = current.clone();
    let mut history = MeshHistory::new(&current);
    let mut built = 0;
    for _ in 0..3 {
        history.begin_edit_with(|| {
            built += 1;
            before.clone()
        });
        current.as_mut().unwrap().nodes[4].x += 0.01;
    }
    history.end_edit(&current);
    assert_eq!(built, 1);
    history.undo(&mut current);
    assert_eq!(current, before);
}

#[test]
fn cue_progress_counts_media_time_for_movies_and_held_time_for_stills() {
    let mut cue = CueSettings::default();
    assert_eq!(cue_progress(&cue, false, 0., 2., 8., 0.), Some((2., 8.)));
    assert_eq!(
        cue_progress(&cue, true, 30., 99., 8., 120.),
        Some((30., 120.))
    );
    // A live stream has no end to count towards.
    assert_eq!(cue_progress(&cue, true, 30., 0., 8., 0.), None);
    cue.duration_seconds = Some(45.);
    assert_eq!(
        cue_progress(&cue, true, 50., 0., 8., 120.),
        Some((45., 45.))
    );
    assert_eq!(cue_progress(&cue, true, 10., 0., 8., 20.), Some((10., 20.)));
    assert_eq!(cue_progress(&cue, false, 0., 50., 8., 0.), Some((45., 45.)));
}

#[test]
fn recent_sessions_are_unique_newest_first_and_capped() {
    let dir = tempfile::tempdir().unwrap();
    let mut prefs = Prefs::default();
    for index in 0..10 {
        prefs.remember(&dir.path().join(format!("show{index}.json")));
    }
    assert_eq!(prefs.recent_sessions.len(), 8);
    assert!(prefs.recent_sessions[0].ends_with("show9.json"));
    prefs.remember(&dir.path().join("show5.json"));
    assert_eq!(prefs.recent_sessions.len(), 8);
    assert!(prefs.recent_sessions[0].ends_with("show5.json"));
    assert!(prefs.recent_sessions.iter().all(|path| path.is_absolute()));
    prefs.forget(&dir.path().join("show5.json"));
    assert_eq!(prefs.recent_sessions.len(), 7);

    let file = dir.path().join("nested").join("prefs.json");
    prefs.show_remaining = true;
    prefs.save(&file).unwrap();
    assert_eq!(Prefs::load(&file), prefs);
    std::fs::write(&file, "not json").unwrap();
    assert_eq!(Prefs::load(&file), Prefs::default());
    assert_eq!(
        Prefs::load(&dir.path().join("absent.json")),
        Prefs::default()
    );
}

#[test]
fn source_field_of_view_stays_inside_what_each_projection_can_render() {
    let mut view = View {
        input: Projection::Perspective,
        source_fov: 180.,
        ..Default::default()
    };
    view.normalize_source_fov();
    assert_eq!(view.source_fov, 90.);
    view.input = Projection::Cylindrical;
    view.source_fov = 360.;
    view.normalize_source_fov();
    assert_eq!(
        view.source_fov,
        View::max_source_fov(Projection::Cylindrical)
    );
    view.input = Projection::Fisheye;
    view.source_fov = 220.;
    view.normalize_source_fov();
    assert_eq!(view.source_fov, 220.);
}

#[test]
fn blackout_is_never_saved_but_its_fade_time_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("show.genexdomplayer.json");
    let mut session = Session::default();
    session.view.blackout = true;
    session.blackout_fade = 2.5;
    session.save(&path).unwrap();
    let loaded = Session::load(&path).unwrap();
    // A show must not reopen with the projector silently black.
    assert!(!loaded.view.blackout);
    assert_eq!(loaded.blackout_fade, 2.5);
    session.blackout_fade = 11.;
    assert!(session.validate().is_err());
}

#[cfg(windows)]
#[test]
fn relinking_matches_windows_file_names_without_regard_to_case() {
    let dir = tempfile::tempdir().unwrap();
    RgbaImage::from_pixel(4, 4, Rgba([9, 9, 9, 255]))
        .save(dir.path().join("Sky.PNG"))
        .unwrap();
    let mut session = Session {
        playlist: vec![PlaylistItem::new(
            "old-drive/sky.png".into(),
            Projection::Fisheye,
        )],
        ..Default::default()
    };
    let report = bundle::relink_folder(&mut session, dir.path()).unwrap();
    assert_eq!(report.linked, 1);
    assert!(session.playlist[0].path.is_file());
}

#[test]
fn threaded_export_matches_any_size_including_fewer_rows_than_cores() {
    let mut source = RgbaImage::new(7, 5);
    for (x, y, pixel) in source.enumerate_pixels_mut() {
        *pixel = Rgba([(x * 30) as u8, (y * 50) as u8, (x + y) as u8, 255]);
    }
    let view = View {
        input: Projection::Prewarped,
        output: Output::Source,
        ..Default::default()
    };
    for (width, height) in [(7, 5), (7, 1), (1, 5), (14, 10)] {
        let out = projection::render_cpu(&source, &view, None, width, height).unwrap();
        assert_eq!(out.dimensions(), (width, height));
        // Every row was written by exactly one worker: none left transparent.
        assert!(out.pixels().all(|pixel| pixel[3] == 255));
    }
    let same = projection::render_cpu(&source, &view, None, 7, 5).unwrap();
    for (x, y, pixel) in same.enumerate_pixels() {
        assert_eq!(pixel, source.get_pixel(x, y), "pixel {x},{y}");
    }
}

#[test]
fn stills_larger_than_the_gpu_texture_limit_are_scaled_to_fit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wide.png");
    RgbaImage::from_pixel(2048, 16, Rgba([200, 40, 10, 255]))
        .save(&path)
        .unwrap();
    media::set_max_texture_size(1024);
    let job = LoadJob::start(path.to_string_lossy().into_owned(), 0., 4320);
    let deadline = Instant::now() + Duration::from_secs(10);
    let result = loop {
        if let Some(result) = job.poll() {
            break result;
        }
        assert!(Instant::now() < deadline, "Load did not finish");
        std::thread::sleep(Duration::from_millis(5));
    };
    media::set_max_texture_size(16384);
    let (info, frame) = result.unwrap();
    assert_eq!(frame.dimensions(), (1024, 8));
    assert_eq!((info.width, info.height), (1024, 8));
    assert!(!info.is_video);
}
