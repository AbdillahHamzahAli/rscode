//! The tabs' names and descriptions per `workbench.editor.labelFormat` (multiEditorTabsControl.ts `computeTabLabels`,
//! `shortenTabLabels`, `getLabelConfigFlags`; `EditorInput.getDescription`).

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

use crate::diff_editor::{DiffInput, Side};
use crate::editor::{OpenEditor, split_query};
use crate::notebook::NOTEBOOK_EDITOR_SCHEME;
use crate::quick_input::{path_label, shorten};
use crate::workbench::Workbench;

/// editor.ts `Verbosity`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Verbosity {
    Short,
    Medium,
    Long,
}

/// One tab's `IEditorInputLabel`.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct TabLabel {
    /// The editor's index in its group.
    pub index: usize,
    pub name: String,
    pub description: Option<String>,
    /// `EditorInputCapabilities.ForceDescription`.
    force_description: bool,
}

impl Workbench {
    /// `computeTabLabels` for the tabs of one bar: multiRowEditorTabsControl.ts gives each of two bars its own control,
    /// so a name repeated in the other bar does not count.
    pub(super) fn tab_labels(&self, tabs: Range<usize>) -> Vec<TabLabel> {
        let editors = &self.editors.editors;
        let mut labels: Vec<TabLabel> = tabs
            .map(|index| {
                let force_description = self.editors.diffs.get(&editors[index].model_id).is_some_and(|diff| self.diff_forces_description(diff));
                TabLabel { index, name: self.editor_name(&editors[index]), description: None, force_description }
            })
            .collect();
        let verbosity = match self.setting("workbench.editor.labelFormat").as_str() {
            Some("short") => Some(Verbosity::Short),
            Some("medium") => Some(Verbosity::Medium),
            Some("long") => Some(Verbosity::Long),
            _ => None,
        };
        let describe = |index: usize, verbosity| self.editor_description(&editors[index], verbosity);
        match verbosity {
            Some(verbosity) => labels.iter_mut().for_each(|label| label.description = describe(label.index, verbosity)),
            None => shorten_tab_labels(&mut labels, describe),
        }
        for label in &mut labels {
            // labels.ts `setFile`: an untitled model without a path shows its own description, shortened or not.
            if let Some(description) = self.untitled_description(&editors[label.index]) {
                label.description = Some(description);
            }
            label.description.take_if(|description| description.is_empty());
        }
        labels
    }

    /// `EditorInput.getDescription`: the folder of the editor's resource, `None` for an input without one.
    pub(super) fn editor_description(&self, editor: &OpenEditor, verbosity: Verbosity) -> Option<String> {
        if let Some(diff) = self.editors.diffs.get(&editor.model_id) {
            return self.diff_description(diff, verbosity);
        }
        if let Some(merge) = self.editors.merges.get(&editor.model_id) {
            return Some(self.folder_label(&merge.result.path, verbosity));
        }
        let document = editor.document();
        match document.scheme.as_str() {
            "untitled" if !editor.text_model().associated_file => self.untitled_description(editor),
            "untitled" => Some(self.folder_label(&document.path, verbosity)),
            NOTEBOOK_EDITOR_SCHEME => {
                let model = self.host.notebooks.model(&document.path.to_string_lossy())?;
                (model.uri["scheme"] == "file").then(|| self.folder_label(Path::new(&crate::uri::json_fs_path(&model.uri)), verbosity))
            }
            scheme if self.has_file_system_provider(scheme) => Some(self.folder_label(split_query(scheme, &document.path).0, verbosity)),
            // `CustomEditorInput` and the media previews.
            _ => Some(self.folder_label(&self.webview_resource(&document.path)?, verbosity)),
        }
    }

    /// resourceEditorInput.ts `shortDescription`, `mediumDescription` and `longDescription`: the folder's name, its path
    /// in the workspace, or its whole path.
    fn folder_label(&self, resource: &Path, verbosity: Verbosity) -> String {
        let Some(folder) = resource.parent() else { return String::new() };
        match verbosity {
            Verbosity::Short => folder.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            Verbosity::Medium => path_label(folder, self.workspace()),
            Verbosity::Long => path_label(folder, None),
        }
    }

    fn side_description(&self, side: &Side, verbosity: Verbosity) -> Option<String> {
        (side.scheme != "untitled").then(|| self.folder_label(split_query(&side.scheme, &side.path).0, verbosity))
    }

    /// diffEditorInput.ts `computeLabels`: both sides' descriptions, the medium ones cut to what tells them apart.
    fn diff_description(&self, diff: &DiffInput, verbosity: Verbosity) -> Option<String> {
        let mut sides = [self.side_description(&diff.original, verbosity)?, self.side_description(&diff.modified, verbosity)?];
        if verbosity == Verbosity::Medium && sides.iter().any(|side| !side.is_empty()) {
            sides = shorten(&sides).try_into().expect("one label per path");
        }
        let [original, modified] = sides;
        match (original.is_empty() || modified.is_empty(), original == modified) {
            (true, _) => None,
            (false, true) => Some(modified),
            (false, false) => Some(format!("{original} - {modified}")),
        }
    }

    /// diffEditorInput.ts `forceDescription`: the sides have one name, no label tells them apart and their folders differ.
    fn diff_forces_description(&self, diff: &DiffInput) -> bool {
        if diff.label.is_some() || diff.original.name() != diff.modified.name() {
            return false;
        }
        match (self.side_description(&diff.original, Verbosity::Medium), self.side_description(&diff.modified, Verbosity::Medium)) {
            (Some(original), Some(modified)) => !original.is_empty() && !modified.is_empty() && original != modified,
            _ => false,
        }
    }
}

/// `shortenTabLabels`: tabs with the same name get the shortest part of their description that tells them apart, the
/// others none unless forced. `describe` is asked only for the tabs that can show a description, as this runs for each
/// frame of the tab bar.
fn shorten_tab_labels(labels: &mut [TabLabel], describe: impl Fn(usize, Verbosity) -> Option<String>) {
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::with_capacity(labels.len());
    for (at, label) in labels.iter().enumerate() {
        by_name.entry(&label.name).or_default().push(at);
    }
    let groups: Vec<Vec<usize>> = by_name.into_values().filter(|group| group.len() > 1 || labels[group[0]].force_description).collect();
    for group in groups {
        let described: Vec<(usize, String)> = group.into_iter().filter_map(|at| Some((at, describe(labels[at].index, Verbosity::Medium)?))).collect();
        if described.is_empty() || described.len() == 1 && !labels[described[0].0].force_description {
            continue;
        }
        let mut by_description = group_by_description(described);
        // Editors with one description whose long ones differ: every editor of the name takes its long one.
        let long = |at: usize| describe(labels[at].index, Verbosity::Long).unwrap_or_default();
        let ambiguous = by_description.iter().any(|(_, group)| group.len() > 1 && group[1..].iter().any(|&at| long(at) != long(group[0])));
        if ambiguous {
            by_description = group_by_description(by_description.into_iter().flat_map(|(_, group)| group).map(|at| (at, long(at))).collect());
        }
        let (descriptions, groups): (Vec<String>, Vec<Vec<usize>>) = by_description.into_iter().unzip();
        let single = descriptions.len() == 1;
        let shown = if single { descriptions } else { shorten(&descriptions) };
        for (description, group) in shown.into_iter().zip(groups) {
            for at in group {
                if !single || labels[at].force_description {
                    labels[at].description = Some(description.clone());
                }
            }
        }
    }
}

/// The tabs of each description, in the order the descriptions first appear.
fn group_by_description(described: Vec<(usize, String)>) -> Vec<(String, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (at, description) in described {
        match groups.iter_mut().find(|(other, _)| *other == description) {
            Some((_, group)) => group.push(at),
            None => groups.push((description, vec![at])),
        }
    }
    groups
}

#[cfg(test)]
mod tests;
