//! Custom command-line snippets with optional per-command conditions.

use super::State;
use crate::config::schema::{SnippetConditionConfig, SnippetConfig};

pub fn show(ui: &mut egui::Ui, state: &mut State) -> bool {
    let mut changed = false;
    let mut remove_snippet: Option<usize> = None;
    let mut swap_snippet: Option<(usize, usize)> = None;
    let count = state.draft.snippets.len();

    ui.label(
        egui::RichText::new(
            "Snippets expand anywhere on a command line when you press Space or Enter. Add \
             conditions to change what a trigger expands to depending on the command (for example, \
             \"--bypass\" -> \"--dangerously-skip-permissions\" for agy/claude, or \"--yolo\" for \
             codex).",
        )
        .small()
        .weak(),
    );
    ui.add_space(8.0);

    for (i, snippet) in state.draft.snippets.iter_mut().enumerate() {
        let header = snippet_header(snippet, i);
        egui::CollapsingHeader::new(header)
            .id_salt(("nyx.settings.snippet", i))
            .default_open(count <= 4)
            .show(ui, |ui| {
                egui::Grid::new(("nyx.settings.snippet.grid", i))
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Trigger");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut snippet.trigger)
                                    .desired_width(180.0)
                                    .font(egui::TextStyle::Monospace)
                                    .hint_text("--bypass"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        ui.label("Default expansion");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut snippet.expansion)
                                    .desired_width(360.0)
                                    .font(egui::TextStyle::Monospace)
                                    .hint_text("--dangerously-skip-permissions (optional)"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();
                    });

                ui.add_space(6.0);
                ui.label(egui::RichText::new("Conditions").strong().small());
                ui.label(
                    egui::RichText::new(
                        "Checked in order before the default. List one command or separate \
                         multiple with commas (e.g. \"agy, claude\").",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(4.0);

                let mut remove_cond: Option<usize> = None;
                for (j, cond) in snippet.conditions.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label("If command is");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut cond.command)
                                    .id_salt(("nyx.settings.snippet.cond.cmd", i, j))
                                    .desired_width(150.0)
                                    .font(egui::TextStyle::Monospace)
                                    .hint_text("codex"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.label("->");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut cond.expansion)
                                    .id_salt(("nyx.settings.snippet.cond.exp", i, j))
                                    .desired_width(240.0)
                                    .font(egui::TextStyle::Monospace)
                                    .hint_text("--yolo"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui.button("Remove").clicked() {
                            remove_cond = Some(j);
                        }
                    });
                }
                if let Some(j) = remove_cond {
                    snippet.conditions.remove(j);
                    changed = true;
                }

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Add condition").clicked() {
                        snippet.conditions.push(SnippetConditionConfig::default());
                        changed = true;
                    }
                    ui.separator();
                    if ui
                        .add_enabled(i > 0, egui::Button::new("Move up"))
                        .clicked()
                    {
                        swap_snippet = Some((i, i - 1));
                    }
                    if ui
                        .add_enabled(i + 1 < count, egui::Button::new("Move down"))
                        .clicked()
                    {
                        swap_snippet = Some((i, i + 1));
                    }
                    if ui.button("Remove").clicked() {
                        remove_snippet = Some(i);
                    }
                });
            });
    }

    ui.add_space(8.0);
    if ui.button("Add a snippet").clicked() {
        state.draft.snippets.push(SnippetConfig::default());
        changed = true;
    }

    if let Some((a, b)) = swap_snippet {
        state.draft.snippets.swap(a, b);
        changed = true;
    }
    if let Some(i) = remove_snippet {
        state.draft.snippets.remove(i);
        changed = true;
    }

    changed
}

fn snippet_header(snippet: &SnippetConfig, index: usize) -> String {
    let trigger = snippet.trigger.trim();
    if trigger.is_empty() {
        return format!("snippet {}", index + 1);
    }
    let default_exp = snippet.expansion.trim();
    let cond_count = snippet.conditions.len();
    match (default_exp.is_empty(), cond_count) {
        (false, 0) => format!("{trigger}  ->  {default_exp}"),
        (false, 1) => format!("{trigger}  ->  {default_exp}  (+1 condition)"),
        (false, n) => format!("{trigger}  ->  {default_exp}  (+{n} conditions)"),
        (true, 0) => trigger.to_string(),
        (true, 1) => format!("{trigger}  (1 condition)"),
        (true, n) => format!("{trigger}  ({n} conditions)"),
    }
}
