use super::*;
use crate::preferences::{Paths, Prefs};
use tempfile::TempDir;
use winshot_canvas::{Annotation, Color, Tool, pt};

fn setup() -> Result<(TempDir, Host, Editor)> {
    let dir = tempfile::tempdir()?;
    let mut prefs = Prefs::default();
    prefs.set("historySize", 6);
    prefs.set("showFloatingThumbnail", false);
    let host = Host::create(Paths::isolated(dir.path()), prefs, true)?;
    let project = Project::new(RgbaImage::from_pixel(
        180,
        100,
        image::Rgba([22, 64, 55, 255]),
    ));
    let doc = Document::from_project(project, &host.prefs, true)?;
    let editor = Editor::new(doc, None, None, true);
    Ok((dir, host, editor))
}

fn mark(editor: &mut Editor) {
    let n = editor.doc.canvas.annotations().count() as f64;
    editor.doc.canvas.add(Annotation::new(
        Tool::Arrow,
        pt(n + 3., 8.),
        pt(80., 32. + n),
        Color::RED,
        3.,
    ));
}

fn save(editor: &mut Editor, host: &mut Host, path: &Path) -> Result<()> {
    let project = editor.doc.project()?;
    assert_eq!(
        editor.queue_write(
            host,
            project,
            editor.doc.save_state(),
            Some(path.to_owned()),
            After::default()
        )?,
        Flow::Keep
    );
    Ok(())
}

fn acknowledge(host: &mut Host, editor: &mut Editor) -> Result<Flow> {
    host.wait_for_history()?;
    host.tick();
    editor.poll_write(host)
}

#[test]
fn save_as_keeps_different_targets_and_coalesces_repeated_commands() -> Result<()> {
    let (dir, mut host, mut editor) = setup()?;
    let a = dir.path().join("first.winshot");
    let b = dir.path().join("second.winshot");
    mark(&mut editor);
    save(&mut editor, &mut host, &a)?;
    mark(&mut editor);
    save(&mut editor, &mut host, &b)?;
    mark(&mut editor);
    editor.action(&mut host, Edit::Project)?;
    assert!(editor.edits(Some(&a), None) && editor.edits(Some(&b), None));
    assert_eq!(editor.saves.queue.len(), 2);
    assert_eq!(acknowledge(&mut host, &mut editor)?, Flow::Keep);
    assert!(!editor.can_quit());
    assert_eq!(editor.path.as_deref(), Some(a.as_path()));
    let id = editor.id.clone().unwrap();
    assert_eq!(acknowledge(&mut host, &mut editor)?, Flow::Keep);
    assert!(editor.can_quit());
    assert!(!editor.edits(Some(&a), None));
    assert_eq!(editor.path.as_deref(), Some(b.as_path()));
    assert_eq!(Project::open(a)?.annotations.as_array().unwrap().len(), 1);
    assert_eq!(Project::open(b)?.annotations.as_array().unwrap().len(), 3);
    assert_eq!(editor.id.as_deref(), Some(id.as_str()));
    assert_eq!(host.history.list(true)?.len(), 1);
    assert_eq!(
        host.history
            .load(&id)?
            .annotations
            .as_array()
            .unwrap()
            .len(),
        3
    );
    Ok(())
}

#[test]
fn drawing_after_done_does_not_close_the_editor_or_mark_the_new_edit_saved() -> Result<()> {
    let (_dir, mut host, mut editor) = setup()?;
    mark(&mut editor);
    assert_eq!(editor.action(&mut host, Edit::Done)?, Flow::Keep);
    mark(&mut editor);
    assert_eq!(acknowledge(&mut host, &mut editor)?, Flow::Keep);
    assert!(editor.doc.dirty());
    assert!(!editor.can_quit());
    editor.doc.canvas.undo();
    assert!(editor.can_quit());
    Ok(())
}

#[test]
fn locked_file_keeps_the_original_and_an_unsaved_editor_available_for_retry() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let (dir, mut host, mut editor) = setup()?;
    let path = dir.path().join("locked.winshot");
    std::fs::write(&path, b"keep")?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)?;
    mark(&mut editor);
    save(&mut editor, &mut host, &path)?;
    assert!(!editor.close(&mut host));
    assert!(acknowledge(&mut host, &mut editor).is_err());
    drop(lock);
    assert_eq!(std::fs::read(&path)?, b"keep");
    assert!(!editor.can_quit() && !editor.pending_writes());
    assert!(editor.path.is_none());
    save(&mut editor, &mut host, &path)?;
    assert!(!editor.close(&mut host));
    assert_eq!(acknowledge(&mut host, &mut editor)?, Flow::Close);
    assert_eq!(
        Project::open(path)?.annotations.as_array().unwrap().len(),
        1
    );
    Ok(())
}

#[test]
fn a_clear_during_a_save_does_not_resurrect_the_old_history_entry() -> Result<()> {
    let (_dir, mut host, mut editor) = setup()?;
    mark(&mut editor);
    editor.action(&mut host, Edit::Done)?;
    host.clear_history();
    assert!(acknowledge(&mut host, &mut editor).is_err());
    assert!(!editor.can_quit());
    assert!(host.history.list(false)?.is_empty());
    Ok(())
}

#[test]
fn quit_waits_for_the_saved_window_even_without_redraws() -> Result<()> {
    let (dir, mut host, mut editor) = setup()?;
    let path = dir.path().join("exit.winshot");
    mark(&mut editor);
    save(&mut editor, &mut host, &path)?;
    host.open(editor);
    assert!(host.focus_editor(Some(&path), None));
    host.quit();
    assert!(!host.is_quitting());
    host.wait_for_history()?;
    host.tick();
    assert!(host.is_quitting() && !host.has(Role::Editor));
    assert_eq!(
        Project::open(path)?.annotations.as_array().unwrap().len(),
        1
    );
    Ok(())
}
