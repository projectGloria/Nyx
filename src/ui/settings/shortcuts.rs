//! The shortcut and icon manager.
//!
//! Each entry is a collapsing block rather than a row in a grid: a shortcut has eight fields, and
//! eight columns across is unreadable at any window width anyone actually uses.

use super::widgets;
use super::State;
use crate::config::schema::ShortcutConfig;
use crate::theme::visuals::to_color32;
use crate::theme::{Rgba, Theme};
use crate::ui::icons::{self, Builtin, Icon};

pub fn show(ui: &mut egui::Ui, state: &mut State, theme: &Theme) -> bool {
    let mut changed = false;
    let mut remove: Option<usize> = None;
    let mut swap: Option<(usize, usize)> = None;
    let count = state.draft.shortcuts.len();

    // Partition indices into root-folder groups (preserving first-seen order) and manual shortcuts.
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    let mut manual: Vec<usize> = Vec::new();
    for (i, shortcut) in state.draft.shortcuts.iter().enumerate() {
        if let Some(group) = shortcut
            .group
            .as_deref()
            .map(str::trim)
            .filter(|g| !g.is_empty())
        {
            if let Some((_, list)) = groups
                .iter_mut()
                .find(|(name, _)| name.eq_ignore_ascii_case(group))
            {
                list.push(i);
            } else {
                groups.push((group.to_string(), vec![i]));
            }
        } else {
            manual.push(i);
        }
    }

    // Split before rendering entries: `draft.shortcuts` is mutated by index while `icons_cache`
    // and `icon_message` are borrowed alongside it.
    let State {
        draft,
        icons: icons_cache,
        icon_message,
        ..
    } = state;

    ui.label(egui::RichText::new("Sub-folders").strong());
    ui.add_space(4.0);
    if groups.is_empty() {
        ui.label(
            egui::RichText::new(
                "No subfolder groups yet — use Bulk shortcuts below to add a folder's subfolders.",
            )
            .small()
            .weak(),
        );
    } else {
        for (root_name, indices) in &groups {
            egui::CollapsingHeader::new(
                egui::RichText::new(format!("{root_name} ({})", indices.len())).strong(),
            )
            .id_salt(("nyx.settings.shortcut.group", root_name))
            .default_open(groups.len() <= 2)
            .show(ui, |ui| {
                for (pos, &i) in indices.iter().enumerate() {
                    let shortcut = &mut draft.shortcuts[i];
                    let prev_idx = pos.checked_sub(1).map(|p| indices[p]);
                    let next_idx = indices.get(pos + 1).copied();
                    render_shortcut_entry(
                        ui,
                        i,
                        shortcut,
                        indices.len() <= 3,
                        prev_idx,
                        next_idx,
                        theme,
                        icons_cache,
                        icon_message,
                        &mut changed,
                        &mut swap,
                        &mut remove,
                    );
                }
            });
        }
    }

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(8.0);
    ui.label(egui::RichText::new("Manual shortcuts").strong());
    ui.add_space(4.0);
    if manual.is_empty() {
        ui.label(egui::RichText::new("No manual shortcuts yet.").small().weak());
    } else {
        for (pos, &i) in manual.iter().enumerate() {
            let shortcut = &mut draft.shortcuts[i];
            let prev_idx = pos.checked_sub(1).map(|p| manual[p]);
            let next_idx = manual.get(pos + 1).copied();
            render_shortcut_entry(
                ui,
                i,
                shortcut,
                count <= 3 || manual.len() <= 3,
                prev_idx,
                next_idx,
                theme,
                icons_cache,
                icon_message,
                &mut changed,
                &mut swap,
                &mut remove,
            );
        }
    }

    ui.add_space(8.0);
    if ui.button("Add a shortcut").clicked() {
        let id = unique_id(&state.draft.shortcuts);
        state.draft.shortcuts.push(ShortcutConfig {
            sigil: format!("@{id}"),
            label: id.clone(),
            id,
            icon: "builtin:folder".into(),
            path: dirs::home_dir()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            group: None,
            ..Default::default()
        });
        changed = true;
    }

    if let Some((a, b)) = swap {
        // Order is what the footer menu and the palette sort by, so reordering has to move the numbers
        // rather than only the list — otherwise the change is invisible everywhere but here.
        state.draft.shortcuts.swap(a, b);
        for (i, s) in state.draft.shortcuts.iter_mut().enumerate() {
            s.order = (i as i32 + 1) * 10;
        }
        changed = true;
    }
    if let Some(i) = remove {
        state.draft.shortcuts.remove(i);
        changed = true;
    }

    ui.add_space(8.0);
    ui.label(
        egui::RichText::new(
            "The sigil is what you type on the command line: \"cd @tibet\" then space. It is \
             rewritten for whichever shell the pane is running.",
        )
        .small()
        .weak(),
    );

    ui.add_space(12.0);
    egui::Grid::new("nyx.settings.shortcut.behaviour")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            widgets::heading(ui, "At the prompt");
            changed |= widgets::toggle(
                ui,
                "Completion menu",
                &mut state.draft.expand.completion,
                "offer matching shortcuts as you type",
            );
            changed |= widgets::toggle(
                ui,
                "Hint",
                &mut state.draft.expand.hint,
                "describe the line under the cursor",
            );
        });
    ui.label(
        egui::RichText::new(
            "The menu is the only part of Nyx that takes Tab, Escape, Enter and the arrows from \
             whatever is running. Where a shell reports what it is doing, it stands down by \
             itself while a command runs; in a plain cmd.exe, WSL or ssh pane nothing can tell \
             it, so turn it off if you work in programs that give \"@\" a meaning of their own. \
             Expansion on space is unaffected.",
        )
        .small()
        .weak(),
    );

    ui.add_space(16.0);
    ui.separator();
    ui.add_space(8.0);
    ui.label(egui::RichText::new("Bulk shortcuts").strong());
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(
            "Pick a parent folder (for example C:\\Users\\you\\Desktop\\projectGloria) to add \
             every subfolder as a shortcut. Existing paths are skipped, and each repo's .ico \
             file is attached automatically when found.",
        )
        .small()
        .weak(),
    );
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.bulk_folder)
                .desired_width(340.0)
                .hint_text(r"C:\Users\you\Desktop\projectGloria"),
        );
        if ui.button("Browse…").clicked() {
            match crate::win::assets::choose_folder("Choose a parent folder for bulk shortcuts") {
                Ok(Some(path)) => {
                    state.bulk_folder = path.to_string_lossy().into_owned();
                    state.bulk_message = None;
                }
                Ok(None) => {}
                Err(err) => {
                    state.bulk_message = Some(format!("Could not open folder picker: {err}"));
                }
            }
        }
        let can_add = !state.bulk_folder.trim().is_empty();
        if ui
            .add_enabled(can_add, egui::Button::new("Add subfolders"))
            .clicked()
        {
            let folder = std::path::PathBuf::from(state.bulk_folder.trim());
            match add_bulk_shortcuts(&mut state.draft.shortcuts, &folder) {
                Ok(summary) => {
                    if summary.added > 0 || summary.grouped > 0 {
                        changed = true;
                    }
                    state.bulk_message = Some(summary.describe());
                }
                Err(err) => {
                    state.bulk_message = Some(err);
                }
            }
        }
    });
    if let Some(message) = &state.bulk_message {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(message.as_str()).small());
    }

    changed
}

#[allow(clippy::too_many_arguments)]
fn render_shortcut_entry(
    ui: &mut egui::Ui,
    index: usize,
    shortcut: &mut ShortcutConfig,
    default_open: bool,
    prev_idx: Option<usize>,
    next_idx: Option<usize>,
    theme: &Theme,
    icons_cache: &mut icons::Cache,
    icon_message: &mut Option<String>,
    changed: &mut bool,
    swap: &mut Option<(usize, usize)>,
    remove: &mut Option<usize>,
) {
    let title = if shortcut.label.trim().is_empty() {
        shortcut.id.clone()
    } else {
        shortcut.label.clone()
    };

    let response = egui::CollapsingHeader::new(if title.trim().is_empty() {
        format!("shortcut {}", index + 1)
    } else {
        title
    })
    .id_salt(("nyx.settings.shortcut", index))
    .default_open(default_open)
    .show(ui, |ui| {
        ui.horizontal(|ui| {
            preview(ui, shortcut, theme, icons_cache);
            ui.vertical(|ui| {
                *changed |= fields(ui, index, shortcut, theme, icon_message);
            });
        });

        ui.horizontal(|ui| {
            // Words rather than arrow glyphs: egui's default proportional face has no
            // U+2191/U+2193 and draws them as tofu boxes.
            if ui
                .add_enabled(prev_idx.is_some(), egui::Button::new("Move up"))
                .clicked()
            {
                if let Some(prev) = prev_idx {
                    *swap = Some((index, prev));
                }
            }
            if ui
                .add_enabled(next_idx.is_some(), egui::Button::new("Move down"))
                .clicked()
            {
                if let Some(next) = next_idx {
                    *swap = Some((index, next));
                }
            }
            if ui.button("Remove").clicked() {
                *remove = Some(index);
            }
        });
    });
    response
        .header_response
        .on_hover_text(shortcut.path.clone());
}

fn fields(
    ui: &mut egui::Ui,
    index: usize,
    shortcut: &mut ShortcutConfig,
    theme: &Theme,
    message: &mut Option<String>,
) -> bool {
    let mut changed = false;

    egui::Grid::new(("nyx.settings.shortcut.grid", index))
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            changed |= widgets::text(ui, "Label", &mut shortcut.label, 240.0);
            changed |= widgets::text(ui, "Id", &mut shortcut.id, 160.0);
            // Empty is not "no sigil", it is "@<id>" — worth saying, since a blank field
            // otherwise reads as a feature that is switched off.
            let default_sigil = format!("@{}", shortcut.id);
            changed |=
                widgets::text_hinted(ui, "Sigil", &mut shortcut.sigil, 160.0, &default_sigil);
            changed |= widgets::text(ui, "Path", &mut shortcut.path, 380.0);
            let mut group_buf = shortcut.group.clone().unwrap_or_default();
            if widgets::text_hinted(ui, "Group", &mut group_buf, 200.0, "manual (none)") {
                shortcut.group = (!group_buf.trim().is_empty()).then_some(group_buf);
                changed = true;
            }

            ui.label("Icon");
            ui.horizontal(|ui| {
                let current = Icon::parse(&shortcut.icon);
                let label = match &current {
                    Icon::Builtin(b) => b.name().to_string(),
                    Icon::File(_) => "file…".to_string(),
                    Icon::Exe(_) => "a program…".to_string(),
                };
                egui::ComboBox::from_id_salt(("nyx.settings.icon", index))
                    .width(140.0)
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for builtin in Builtin::ALL {
                            if ui
                                .selectable_label(current == Icon::Builtin(builtin), builtin.name())
                                .clicked()
                            {
                                shortcut.icon = format!("builtin:{}", builtin.name());
                                changed = true;
                            }
                        }
                    });
                if ui.button("Upload from PC").clicked() {
                    match crate::win::assets::choose()
                        .and_then(|path| path.map(|p| crate::win::assets::import(&p)).transpose())
                    {
                        Ok(Some(spec)) => {
                            shortcut.icon = spec;
                            changed = true;
                            *message = None;
                        }
                        Ok(None) => {}
                        Err(err) => *message = Some(format!("Could not import icon: {err}")),
                    }
                }
                // The raw spec, so `file:C:\icons\thing.png` is reachable without a file dialog.
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut shortcut.icon)
                            .desired_width(240.0)
                            .font(egui::TextStyle::Monospace),
                    )
                    .changed()
                {
                    changed = true;
                }
            });
            ui.end_row();

            changed |= widgets::optional_hex(
                ui,
                "Icon colour",
                &mut shortcut.color,
                "#7aa2f7",
                "the theme's accent",
                theme,
            );

            ui.label("Order");
            let mut order = shortcut.order as f32;
            if ui
                .add(egui::DragValue::new(&mut order).speed(1.0))
                .changed()
            {
                shortcut.order = order as i32;
                changed = true;
            }
            ui.end_row();
        });

    if let Some(message) = message {
        ui.colored_label(to_color32(theme.palette[1]), message.as_str());
    }
    changed
}

/// The icon as the footer menu will actually draw it, at the size it draws it.
fn preview(ui: &mut egui::Ui, shortcut: &ShortcutConfig, theme: &Theme, cache: &mut icons::Cache) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(48.0, 48.0), egui::Sense::hover());
    let color = shortcut
        .color
        .as_deref()
        .and_then(Rgba::parse_hex)
        .unwrap_or(theme.accent);
    match Icon::parse(&shortcut.icon) {
        Icon::Builtin(builtin) => {
            icons::draw_builtin(ui.painter(), rect, builtin, to_color32(color));
        }
        // The real icon, not a placeholder: this one Nyx loads itself, so the preview can show
        // exactly what the menu will.
        Icon::Exe(path) => match cache.exe(ui.ctx(), &path) {
            Some(texture) => {
                ui.painter().image(
                    texture.id(),
                    icons::fitted_rect(rect, texture),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            None => {
                icons::draw_builtin(
                    ui.painter(),
                    rect,
                    icons::Builtin::Folder,
                    to_color32(color),
                );
                ui.painter().text(
                    rect.center_bottom(),
                    egui::Align2::CENTER_BOTTOM,
                    "no icon",
                    egui::FontId::monospace(9.0),
                    to_color32(theme.palette[1]),
                );
            }
        },
        // Also the real icon. This used to be a "file" placeholder because nothing could load one
        // — now that `icons::Cache` does, the preview shows what the menu will draw, which is the
        // whole point of a preview.
        Icon::File(path) => match cache.file(ui.ctx(), &path) {
            Some(texture) => {
                ui.painter().image(
                    texture.id(),
                    icons::fitted_rect(rect, texture),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            None => {
                icons::draw_builtin(
                    ui.painter(),
                    rect,
                    icons::Builtin::Folder,
                    to_color32(color),
                );
                ui.painter().text(
                    rect.center_bottom(),
                    egui::Align2::CENTER_BOTTOM,
                    "no image",
                    egui::FontId::monospace(9.0),
                    to_color32(theme.palette[1]),
                );
            }
        },
    }
}

/// `shortcut`, `shortcut2`, … — never a duplicate, because two shortcuts with the same id make
/// `shortcut.<id>` chords and the palette ambiguous.
fn unique_id(existing: &[ShortcutConfig]) -> String {
    unique_id_for(existing, "shortcut")
}

fn unique_id_for(existing: &[ShortcutConfig], base: &str) -> String {
    let taken = |candidate: &str| {
        let sigil = format!("@{candidate}");
        existing.iter().any(|s| {
            s.id.eq_ignore_ascii_case(candidate)
                || s.sigil.eq_ignore_ascii_case(&sigil)
                || (s.sigil.trim().is_empty() && s.id.eq_ignore_ascii_case(candidate))
        })
    };
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}{n}"))
        .find(|id| !taken(id))
        .unwrap_or_else(|| base.to_string())
}

/// Turn a subfolder name into a clean ASCII shortcut id (usable as `@<id>`).
fn sanitize_id(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if ch == '_' {
            out.push('_');
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "repo".to_string()
    } else {
        trimmed
    }
}

fn normalize_path_key(path: &str) -> String {
    path.trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BulkSummary {
    added: usize,
    grouped: usize,
    skipped: usize,
}

impl BulkSummary {
    fn describe(self) -> String {
        match (self.added, self.grouped, self.skipped) {
            (0, 0, 0) => "No subfolders found in that folder.".to_string(),
            (0, 0, s) => format!("All {s} subfolders already have shortcuts."),
            (0, g, _) => format!(
                "Grouped {g} existing {}.",
                if g == 1 { "shortcut" } else { "shortcuts" }
            ),
            (a, 0, 0) => format!(
                "Added {a} {}.",
                if a == 1 { "shortcut" } else { "shortcuts" }
            ),
            (a, g, s) => {
                let mut parts = vec![format!(
                    "Added {a} {}",
                    if a == 1 { "shortcut" } else { "shortcuts" }
                )];
                if g > 0 {
                    parts.push(format!("{g} grouped"));
                }
                if s > 0 {
                    parts.push(format!("{s} already existed"));
                }
                format!("{}.", parts.join(", "))
            }
        }
    }
}

/// Scan `root`'s immediate subfolders and append a shortcut for each one that is not already in
/// `shortcuts`. Hidden/dot folders are skipped; repo `.ico` files are attached automatically, and
/// each shortcut is grouped under `root`'s folder name.
fn add_bulk_shortcuts(
    shortcuts: &mut Vec<ShortcutConfig>,
    root: &std::path::Path,
) -> Result<BulkSummary, String> {
    if !root.is_dir() {
        return Err(format!("Folder does not exist: {}", root.display()));
    }
    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| root.to_string_lossy().into_owned());
    let entries = std::fs::read_dir(root)
        .map_err(|err| format!("Could not read {}: {err}", root.display()))?;

    let mut subdirs: Vec<(String, std::path::PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.trim().is_empty() {
            continue;
        }
        subdirs.push((name, entry.path()));
    }
    subdirs.sort_by_key(|a| a.0.to_ascii_lowercase());

    let mut next_order = shortcuts.iter().map(|s| s.order).max().unwrap_or(0) + 10;
    let mut added = 0usize;
    let mut grouped = 0usize;
    let mut skipped = 0usize;

    for (name, path) in subdirs {
        let path_str = path.to_string_lossy().into_owned();
        let key = normalize_path_key(&path_str);
        if let Some(existing) = shortcuts
            .iter_mut()
            .find(|s| normalize_path_key(&s.path) == key)
        {
            if existing
                .group
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
            {
                existing.group = Some(root_name.clone());
                grouped += 1;
            } else {
                skipped += 1;
            }
            continue;
        }

        let base_id = sanitize_id(&name);
        let id = unique_id_for(shortcuts, &base_id);
        let icon = crate::win::repo_icon::find_in_dir(&path)
            .map(|ico| format!("file:{}", ico.display()))
            .unwrap_or_else(|| "builtin:folder".into());

        shortcuts.push(ShortcutConfig {
            sigil: format!("@{id}"),
            label: name,
            id,
            path: path_str,
            icon,
            color: None,
            group: Some(root_name.clone()),
            order: next_order,
        });
        next_order += 10;
        added += 1;
    }

    Ok(BulkSummary {
        added,
        grouped,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "nyx-bulk-shortcuts-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn bulk_shortcuts_adds_subfolders_skips_hidden_and_attaches_repo_icons() {
        let root = temp_dir("basic");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("Draco/assets")).unwrap();
        std::fs::create_dir_all(root.join("Nyx")).unwrap();
        std::fs::write(root.join("README.md"), b"not a dir").unwrap();
        let draco_ico = root.join("Draco").join("assets").join("Draco.ico");
        std::fs::write(&draco_ico, b"ico").unwrap();

        let mut list = Vec::new();
        let summary = add_bulk_shortcuts(&mut list, &root).unwrap();
        assert_eq!(
            summary,
            BulkSummary {
                added: 2,
                grouped: 0,
                skipped: 0
            }
        );
        assert_eq!(list.len(), 2);

        let expected_group = root.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(list[0].label, "Draco");
        assert_eq!(list[0].id, "draco");
        assert_eq!(list[0].sigil, "@draco");
        assert_eq!(list[0].icon, format!("file:{}", draco_ico.display()));
        assert_eq!(list[0].group.as_deref(), Some(expected_group.as_str()));

        assert_eq!(list[1].label, "Nyx");
        assert_eq!(list[1].id, "nyx");
        assert_eq!(list[1].sigil, "@nyx");
        assert_eq!(list[1].icon, "builtin:folder");
        assert_eq!(list[1].group.as_deref(), Some(expected_group.as_str()));

        // Re-running on the same folder skips all existing grouped paths.
        let again = add_bulk_shortcuts(&mut list, &root).unwrap();
        assert_eq!(
            again,
            BulkSummary {
                added: 0,
                grouped: 0,
                skipped: 2
            }
        );
        assert_eq!(list.len(), 2);

        // Clearing `group` (like pre-0.1.5 shortcuts) and re-running backfills the group name.
        list[0].group = None;
        let backfilled = add_bulk_shortcuts(&mut list, &root).unwrap();
        assert_eq!(
            backfilled,
            BulkSummary {
                added: 0,
                grouped: 1,
                skipped: 1
            }
        );
        assert_eq!(list[0].group.as_deref(), Some(expected_group.as_str()));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sanitize_id_produces_valid_ascii_sigils() {
        assert_eq!(sanitize_id("Draco"), "draco");
        assert_eq!(sanitize_id("My Cool Repo!"), "my-cool-repo");
        assert_eq!(sanitize_id("foo_bar"), "foo_bar");
        assert_eq!(sanitize_id("..."), "repo");
    }
}
