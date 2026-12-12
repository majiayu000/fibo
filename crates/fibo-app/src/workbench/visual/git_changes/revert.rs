//! Opt-in only. Refuse to send even a preview unless the temporary demo host,
//! its generated marker, the selected pane and the throwaway folder all agree.
use super::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;

fn files(project: &Path) -> BTreeMap<String, String> {
    fs::read_dir(project)
        .unwrap()
        .map(Result::unwrap)
        .filter(|e| e.file_name() != ".git")
        .map(|entry| {
            (
                entry.file_name().into_string().unwrap(),
                fs::read_to_string(entry.path()).unwrap(),
            )
        })
        .collect()
}

impl Workbench {
    pub(crate) fn visual_revert_evidence(
        handle: WindowHandle<Self>,
        directory: &Path,
        click: fn(&mut Window, &mut App, Point<Pixels>, gpui::MouseButton),
        cx: &mut App,
    ) {
        let directory = directory.to_owned();
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = move |ms| executor.timer(Duration::from_millis(ms));
            wait(2400).await;
            fs::create_dir_all(&directory).unwrap();
            let project = handle
                .update(cx, |workbench, window, cx| {
                    let root = workbench.store.socket().parent().unwrap().parent().unwrap();
                    let token = std::env::var("FIBO_REVERT_FIXTURE").unwrap();
                    assert_eq!(
                        fs::read_to_string(root.join("revert-fixture")).unwrap(),
                        token
                    );
                    let project = root.join("projects/mooring").canonicalize().unwrap();
                    let session = workbench.pane_session("p9").unwrap();
                    assert_eq!(
                        (
                            session.cli_session_id.as_str(),
                            Path::new(&session.cwd),
                            workbench.host.attached()
                        ),
                        ("demo-9", project.as_path(), false)
                    );
                    workbench.show_tab("tab9", window, cx);
                    project
                })
                .unwrap();
            let index = fs::read(project.join(".git/index")).unwrap();
            let all = BTreeMap::from([
                ("00-script.txt".into(), "script\nuntouched\n".into()),
                ("alpha.txt".into(), "after\nuntouched\n".into()),
                ("beta.txt".into(), "after\nmanual change\n".into()),
                ("new.txt".into(), "created\n".into()),
            ]);
            assert_eq!(files(&project), all);
            let draw = |cx: &mut AsyncApp| {
                cx.update_window(handle.into(), |_, w, app| {
                    w.refresh();
                    w.draw(app).clear(app);
                })
                .unwrap();
            };
            let shot = |name: &str, cx: &mut AsyncApp| {
                draw(cx);
                cx.update_window(handle.into(), |_, w, _| {
                    w.render_to_image()
                        .unwrap()
                        .save(directory.join(name))
                        .unwrap();
                })
                .unwrap();
            };
            let press = |id: &str, cx: &mut AsyncApp| {
                Self::visual_take_git_button(id);
                draw(cx);
                let point =
                    Self::visual_take_git_button(id).unwrap_or_else(|| panic!("missing {id}"));
                cx.update_window(handle.into(), |_, window, cx| {
                    click(window, cx, point, gpui::MouseButton::Left)
                })
                .unwrap();
            };
            macro_rules! expect {
                ($want:expr) => {{
                    let want = $want;
                    let mut got = serde_json::Value::Null;
                    for _ in 0..150 {
                        wait(100).await;
                        draw(cx);
                        got = handle
                            .update(cx, |v, _, app| v.visual_revert_state("p9", app))
                            .unwrap();
                        if got == want || got.get("error").is_some() {
                            break;
                        }
                    }
                    assert_eq!(got, want);
                    eprintln!("PASS git-revert {want}");
                }};
            }
            wait(600).await;
            press("p9", cx);
            expect!(json!({"selected":"00-script.txt","reviewed":false}));
            press("changes-reviewed", cx);
            expect!(json!({"selected":"00-script.txt","reviewed":true}));
            press("changes-refresh", cx);
            expect!(json!({"selected":"00-script.txt","reviewed":true}));
            shot("01-reviewed.png", cx);

            let preview =
                json!({"preview":[{"path":"00-script.txt","status":"Restore"}],"can_confirm":true});
            press("changes-preview", cx);
            expect!(preview.clone());
            shot("02-preview.png", cx);
            press("changes-cancel", cx);
            expect!(json!({"selected":"00-script.txt","reviewed":true}));
            assert_eq!(files(&project), all);
            press("changes-preview", cx);
            expect!(preview);
            press("changes-apply", cx);
            expect!(
                json!({"results":[{"path":"00-script.txt","status":"Restored"}],"can_undo":true})
            );
            let mut one = all.clone();
            one.insert("00-script.txt".into(), "before\nuntouched\n".into());
            assert_eq!(files(&project), one);
            press("changes-cancel", cx);
            expect!(json!({"selected":"alpha.txt","reviewed":false}));
            shot("03-after-file.png", cx);
            press("changes-undo", cx);
            expect!(
                json!({"results":[{"path":"00-script.txt","status":"Undone"}],"can_undo":false})
            );
            assert_eq!(files(&project), all);
            press("changes-cancel", cx);
            handle
                .update(cx, |workbench, window, cx| {
                    let session = workbench.pane_session("p9").unwrap().clone();
                    workbench.toggle_changes("p9", &session, window, cx);
                })
                .unwrap();
            expect!(json!({"turn":"demo-9-t","note":null}));
            shot("04-turn.png", cx);
            press("changes-preview", cx);
            expect!(json!({"preview":[
                {"path":"alpha.txt","status":"Restore"},
                {"path":"beta.txt","status":"Conflict"},
                {"path":"new.txt","status":"Trash"}],"can_confirm":true}));
            assert_eq!(files(&project), all);
            shot("05-conflict.png", cx);
            press("changes-apply", cx);
            expect!(json!({"results":[
                {"path":"alpha.txt","status":"Restored"},
                {"path":"beta.txt","status":"Conflict"},
                {"path":"new.txt","status":"Trashed"}],"can_undo":true}));
            let mut turn = all.clone();
            turn.insert("alpha.txt".into(), "before\nuntouched\n".into());
            turn.remove("new.txt");
            assert_eq!(files(&project), turn);
            shot("06-restored.png", cx);
            press("changes-apply", cx);
            expect!(json!({"results":[
                {"path":"alpha.txt","status":"Undone"},
                {"path":"new.txt","status":"Undone"}],"can_undo":false}));
            assert_eq!(
                (
                    files(&project),
                    fs::read(project.join(".git/index")).unwrap()
                ),
                (all, index)
            );
            shot("07-undone.png", cx);
            eprintln!("PASS git-revert complete. All files and the index restored.");
            cx.update(|app| app.quit());
        })
        .detach();
    }
}
