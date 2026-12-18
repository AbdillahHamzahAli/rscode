use std::path::PathBuf;

use config::workspace::Workspace;
use exthost::scan::scan_extension;
use gpui::{Entity, TestAppContext, VisualTestContext, px};
use serde_json::{Value, json};

use super::*;
use crate::{host_sync::HostSync, languages::Languages, theme::load_theme};

/// `shorten_tab_labels` over (name, forced, medium and long description), with `/` as `SEP`.
fn shortened(editors: &[(&str, bool, Option<&str>, &str)]) -> Vec<Option<String>> {
    let native = |path: &str| path.replace('/', std::path::MAIN_SEPARATOR_STR);
    let mut labels: Vec<TabLabel> = editors.iter().enumerate().map(|(index, (name, force, ..))| TabLabel { index, name: name.to_string(), description: None, force_description: *force }).collect();
    shorten_tab_labels(&mut labels, |index, verbosity| match verbosity {
        Verbosity::Long => Some(native(editors[index].3)),
        _ => editors[index].2.map(native),
    });
    labels.into_iter().map(|label| label.description.map(|description| description.replace(std::path::MAIN_SEPARATOR, "/"))).collect()
}

fn some(descriptions: &[&str]) -> Vec<Option<String>> {
    descriptions.iter().map(|description| Some(description.to_string())).collect()
}

#[test]
fn only_repeated_names_get_the_part_of_their_folder_that_differs() {
    let editors = [("Cargo.toml", false, Some("crates/demo"), ""), ("main.rs", false, Some("crates/demo/src"), ""), ("Cargo.toml", false, Some("crates/lib"), "")];
    assert_eq!(shortened(&editors), [Some("…/demo".into()), None, Some("…/lib".into())]);
    let root = [("Cargo.toml", false, Some(""), ""), ("Cargo.toml", false, Some("lib"), "")];
    assert_eq!(shortened(&root), some(&["./", "lib"]));
}

#[test]
fn a_name_without_another_folder_keeps_no_description_unless_forced() {
    assert_eq!(shortened(&[("a", false, Some("x"), "/x"), ("a", false, Some("x"), "/x")]), [None, None], "one folder twice");
    assert_eq!(shortened(&[("a", false, Some("x"), "/x"), ("a", false, None, "")]), [None, None], "an input without a description does not count");
    assert_eq!(shortened(&[("a", true, Some("x - y"), ""), ("b", false, Some("x"), "")]), [Some("x - y".into()), None]);
}

#[test]
fn equal_descriptions_with_different_long_ones_take_the_long_ones() {
    let editors = [("a", false, Some("src"), "/one/src"), ("a", false, Some("src"), "/two/src")];
    assert_eq!(shortened(&editors), some(&["/one/…", "/two/…"]));
}

struct Tabs<'a> {
    dir: PathBuf,
    workbench: Entity<Workbench>,
    cx: &'a mut VisualTestContext,
}

impl Drop for Tabs<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl<'a> Tabs<'a> {
    /// A workspace folder with `files` open, the last one active.
    fn new(name: &str, files: &[&str], cx: &'a mut TestAppContext) -> Self {
        let dir = std::env::temp_dir().join(format!("rscode-tab-labels-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("User")).unwrap();
        let root = PathBuf::from(env!("VSCODE_SRC"));
        let theme = load_theme(&[scan_extension(&root.join("extensions/theme-defaults"), true).unwrap()], "Dark Modern").unwrap();
        let workspace = Workspace::folder(dir.join("project"));
        let settings = config::service::Settings::load(config::registry::Registry::with_extensions(&[]), dir.join("User"), Some(workspace.clone()));
        let settings = std::sync::Arc::new(std::sync::Mutex::new(settings));
        let paths: Vec<PathBuf> = files.iter().map(|file| dir.join("project").join(file)).collect();
        for path in &paths {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "text").unwrap();
        }
        let (workbench, cx) = cx.add_window_view(|window, cx| {
            let mut workbench = Workbench::new(theme, root, Some(workspace), Languages::new(&[]), settings, HostSync::new(std::sync::mpsc::channel().0), cx);
            paths.into_iter().for_each(|path| workbench.open_file(path, true, window, cx));
            workbench
        });
        cx.run_until_parked();
        Tabs { dir, workbench, cx }
    }

    fn set(&mut self, key: &str, value: Value) {
        self.workbench.update(self.cx, |workbench, cx| {
            workbench.update_setting(key, value);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn descriptions(&mut self) -> Vec<Option<String>> {
        self.workbench.read_with(self.cx, |workbench, _| workbench.tab_labels(0..workbench.editors.editors.len()).into_iter().map(|label| label.description).collect())
    }

    fn width(&mut self, selector: &'static str) -> Option<gpui::Pixels> {
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        self.cx.debug_bounds(selector).map(|bounds| bounds.size.width)
    }
}

/// rscode#1076: two Cargo.toml tabs show their folders, and no longer once one of them closes.
#[gpui::test]
fn tabs_with_one_name_show_their_folders(cx: &mut TestAppContext) {
    let mut tabs = Tabs::new("folders", &["demo/Cargo.toml", "lib/Cargo.toml", "lib/main.rs"], cx);
    assert_eq!(tabs.descriptions(), [Some("demo".into()), Some("lib".into()), None]);
    assert!(tabs.width("tab-description-0").is_some_and(|width| width > px(0.)), "the tab draws its folder");
    assert!(tabs.width("tab-description-2").is_none());

    tabs.workbench.update_in(tabs.cx, |workbench, window, cx| drop(workbench.close_editors(vec![1], window, cx)));
    tabs.cx.run_until_parked();
    assert_eq!(tabs.descriptions(), [None, None]);
}

#[gpui::test]
fn the_label_format_gives_every_tab_its_folder(cx: &mut TestAppContext) {
    let mut tabs = Tabs::new("format", &["src/app/main.rs", "README.md"], cx);
    let nested = PathBuf::from("src").join("app").to_string_lossy().into_owned();
    let folder = tabs.dir.join("project");
    tabs.set("workbench.editor.labelFormat", json!("short"));
    assert_eq!(tabs.descriptions(), some(&["app", "project"]));
    tabs.set("workbench.editor.labelFormat", json!("medium"));
    assert_eq!(tabs.descriptions(), [Some(nested), None], "a file in the workspace folder has an empty description");
    tabs.set("workbench.editor.labelFormat", json!("long"));
    let long = [folder.join("src").join("app"), folder].map(|folder| Some(path_label(&folder, None)));
    assert_eq!(tabs.descriptions(), long);
}

/// multiRowEditorTabsControl.ts: the pinned tabs' own bar has its own labels.
#[gpui::test]
fn a_name_repeated_in_the_other_tab_bar_does_not_count(cx: &mut TestAppContext) {
    let mut tabs = Tabs::new("bars", &["demo/Cargo.toml", "lib/Cargo.toml"], cx);
    tabs.workbench.update_in(tabs.cx, |workbench, window, cx| _ = workbench.execute_command("workbench.action.pinEditor", Vec::new(), window, cx));
    tabs.cx.run_until_parked();
    assert!(tabs.width("tab-description-0").is_some() && tabs.width("tab-description-1").is_some(), "one bar");
    tabs.set("workbench.editor.pinnedTabsOnSeparateRow", json!(true));
    assert!(tabs.width("tab-description-0").is_none() && tabs.width("tab-description-1").is_none(), "two bars");
    tabs.set("workbench.editor.pinnedTabsOnSeparateRow", json!(false));
    tabs.set("workbench.editor.pinnedTabSizing", json!("compact"));
    assert!(tabs.width("tab-description-0").is_none(), "a compact pinned tab has no description");
    assert!(tabs.width("tab-description-1").is_some());
}

/// iconlabel.css cuts the label at its end: a tab at its maximum width loses its description before its name.
#[gpui::test]
fn a_long_description_gives_way_before_the_name(cx: &mut TestAppContext) {
    let (one, two) = (format!("{}/a.rs", "one".repeat(40)), format!("{}/a.rs", "two".repeat(40)));
    let tabs = Tabs::new("ellipsis", &[&one, &two, "src/a.rs"], cx);
    let (long, short) = (tabs.cx.debug_bounds("tab-name-0").unwrap(), tabs.cx.debug_bounds("tab-name-2").unwrap());
    let (cut, whole) = (tabs.cx.debug_bounds("tab-description-0").unwrap(), tabs.cx.debug_bounds("tab-description-2").unwrap());
    assert_eq!(cut.left() - long.left(), whole.left() - short.left(), "the name keeps its width");
    assert!(cut.right() <= long.right() + px(0.5), "the description ends in the label: {cut:?} in {long:?}");
}

/// diffEditorInput.test.ts: a diff of two files with one name shows both folders, also as the only tab.
#[gpui::test]
fn a_diff_of_files_with_one_name_shows_both_folders(cx: &mut TestAppContext) {
    let mut tabs = Tabs::new("diff", &["demo/a.rs", "lib/a.rs", "lib/b.rs"], cx);
    let project = tabs.dir.join("project");
    let side = |path: &str| Side { scheme: "file".into(), path: project.join(path) };
    let describe = |original: &str, modified: &str, label: Option<&str>, tabs: &mut Tabs| {
        let diff = DiffInput::new(side(original), side(modified), label.map(str::to_owned));
        tabs.workbench.read_with(tabs.cx, |workbench, _| (workbench.diff_description(&diff, Verbosity::Medium), workbench.diff_forces_description(&diff)))
    };
    assert_eq!(describe("demo/a.rs", "lib/a.rs", None, &mut tabs), (Some("demo - lib".into()), true));
    assert_eq!(describe("demo/a.rs", "lib/a.rs", Some("label"), &mut tabs), (Some("demo - lib".into()), false));
    assert_eq!(describe("lib/a.rs", "lib/b.rs", None, &mut tabs), (Some("lib".into()), false));
    tabs.workbench.update_in(tabs.cx, |workbench, window, cx| workbench.show_diff_editor(side("demo/a.rs"), side("lib/a.rs"), None, None, &json!({}), window, cx));
    tabs.cx.run_until_parked();
    assert_eq!(tabs.descriptions().last().unwrap().as_deref(), Some("demo - lib"));
}
