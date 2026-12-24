use super::{
    Settings,
    config::{ACTIONS, ENABLED_TOOLS, Switches, TOOLS, ToolbarAction},
    widgets::*,
};
use crate::{host::Host, preferences::Prefs};
use anyhow::Result;
use egui::*;
use winshot_canvas::Color;
use winshot_resources::tr;
use winshot_vision::PII_TYPES;

const MAX_COLORS: usize = 24;
const REDACT_TYPES: &str = "enabledRedactTypes";

const DEFAULT_COLORS: [Color; 12] = [
    Color::RED,
    Color::ORANGE,
    Color::YELLOW,
    Color::GREEN,
    Color::BLUE,
    Color::PURPLE,
    Color::PINK,
    Color::WHITE,
    Color::rgb(170, 170, 170),
    Color::rgb(128, 128, 128),
    Color::rgb(85, 85, 85),
    Color::BLACK,
];

/// An absent palette uses defaults. Removing the final swatch saves an empty palette.
fn palette(prefs: &Prefs) -> Vec<Color> {
    let Some(saved) = prefs.get::<Vec<serde_json::Value>>("presetColors") else {
        return DEFAULT_COLORS.into();
    };
    saved
        .iter()
        .filter_map(|value| {
            value
                .as_str()
                .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(Color::parse_hex)
        })
        .take(MAX_COLORS)
        .collect()
}

fn save_palette(prefs: &mut Prefs, colors: &[Color]) {
    prefs.set(
        "presetColors",
        colors
            .iter()
            .map(|c| c.hex()[1..].to_owned())
            .collect::<Vec<_>>(),
    );
}

/// Without a saved list, every type is on.
fn redacts(prefs: &Prefs, id: &str) -> bool {
    prefs
        .get::<Vec<String>>(REDACT_TYPES)
        .is_none_or(|on| on.iter().any(|t| t == id))
}

fn set_redacts(prefs: &mut Prefs, id: &str, on: bool) {
    let types: Vec<_> = PII_TYPES
        .iter()
        .map(|(t, _)| *t)
        .filter(|t| if *t == id { on } else { redacts(prefs, t) })
        .collect();
    prefs.set(REDACT_TYPES, types);
}

/// Checkboxes in two columns.
fn switch_grid(ui: &mut Ui, id: &str, items: &[(&str, bool)]) -> Option<(usize, bool)> {
    let mut switched = None;
    group(ui, |ui| {
        ui.push_id(id, |ui| {
            ui.columns(2, |columns| {
                for column in columns.iter_mut() {
                    column.spacing_mut().item_spacing.y = 11.;
                    column.add_space(3.);
                }
                for (index, (label, on)) in items.iter().enumerate() {
                    let mut value = *on;
                    if check(&mut columns[index % 2], &mut value, tr(label)).changed() {
                        switched = Some((index, value));
                    }
                }
            });
        });
    });
    switched
}

fn switches(ui: &mut Ui, prefs: &mut Prefs, id: &str, list: &Switches, items: &[(i64, &str)]) {
    let on = list.read(prefs);
    let shown: Vec<_> = items
        .iter()
        .map(|(value, label)| (*label, on.contains(value)))
        .collect();
    if let Some((index, on)) = switch_grid(ui, id, &shown) {
        list.set(prefs, items[index].0, on);
    }
}

impl Settings {
    pub(super) fn tools(&mut self, ui: &mut Ui, host: &mut Host) -> Result<()> {
        let prefs = &mut host.prefs;
        toggle(
            ui,
            prefs,
            "Hide the bottom toolbar",
            "hideBottomToolbar",
            false,
        );
        hint(ui, tr("Pick tools with their keyboard shortcuts instead."));

        section(ui, "Annotation Tools");
        hint(ui, tr("Hidden tools are removed from the bottom toolbar."));
        switches(
            ui,
            prefs,
            "tools",
            &ENABLED_TOOLS,
            &TOOLS.map(|(tool, label)| (tool as i64, label)),
        );

        section(ui, "Bottom Toolbar Actions");
        hint(
            ui,
            tr("Hidden actions are removed from the bottom toolbar."),
        );
        switches(
            ui,
            prefs,
            "bottom",
            &ACTIONS,
            &ToolbarAction::BOTTOM.map(|a| (a as i64, a.label())),
        );

        section(ui, "Right Toolbar Actions");
        hint(ui, tr("Hidden actions are removed from the right toolbar."));
        switches(
            ui,
            prefs,
            "right",
            &ACTIONS,
            &ToolbarAction::RIGHT.map(|a| (a as i64, a.label())),
        );

        section(ui, "Default Colors");
        hint(ui, tr("The preset swatches in the color picker."));
        colors(ui, prefs);

        section(ui, "Auto-Redact sensitive data");
        let types: Vec<_> = PII_TYPES
            .iter()
            .map(|(id, label)| (*label, redacts(prefs, id)))
            .collect();
        if let Some((index, on)) = switch_grid(ui, "redact", &types) {
            set_redacts(prefs, PII_TYPES[index].0, on);
        }

        Ok(())
    }
}

fn colors(ui: &mut Ui, prefs: &mut Prefs) {
    let mut colors = palette(prefs);
    let mut removed = None;
    let mut changed = false;
    if colors.is_empty() {
        hint(ui, tr("No default colors."));
    }
    // Swatch and button stay together, so the rows are split here.
    let per_row = ((ui.available_width() / 72.) as usize).clamp(1, 6);
    for (row, colors) in colors.chunks_mut(per_row).enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            for (column, color) in colors.iter_mut().enumerate() {
                let index = row * per_row + column;
                changed |= color_well(ui, Id::new(("preset color", index)), color, "Color", true);
                if small_button(ui, "minus.circle.fill", "Delete", 16.).clicked() {
                    removed = Some(index);
                }
                ui.add_space(12.);
            }
        });
    }
    ui.add_space(4.);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(colors.len() < MAX_COLORS, Button::new(tr("Add Color")))
            .clicked()
        {
            colors.push(colors.last().copied().unwrap_or(Color::RED));
            changed = true;
        }
        if let Some(index) = removed {
            colors.remove(index);
            changed = true;
        }
        if changed {
            save_palette(prefs, &colors);
        }
        if ui.link(tr("Reset to default")).clicked() {
            prefs.remove("presetColors");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn redaction_types_start_on_and_switch_alone() {
        let mut p = Prefs::default();
        assert!(PII_TYPES.iter().all(|(id, _)| redacts(&p, id)));
        set_redacts(&mut p, "email", false);
        assert!(!redacts(&p, "email") && redacts(&p, "phone"));
        for (id, _) in PII_TYPES {
            set_redacts(&mut p, id, false);
        }
        assert_eq!(
            p.json()[REDACT_TYPES],
            json!([]),
            "none is not the same as unset"
        );
        assert!(!redacts(&p, "phone"));
    }

    #[test]
    fn palettes_skip_damage_and_stay_short() {
        let mut p = Prefs::default();
        assert_eq!(palette(&p), DEFAULT_COLORS);
        p.set(
            "presetColors",
            json!(["112233", 5, "#445566", "zzzzzz", "ABC", "aabbcc"]),
        );
        assert_eq!(
            palette(&p),
            [Color::rgb(0x11, 0x22, 0x33), Color::rgb(0xAA, 0xBB, 0xCC)]
        );
        p.set("presetColors", vec!["000000"; 40]);
        assert_eq!(palette(&p).len(), MAX_COLORS);
        save_palette(&mut p, &[Color::ORANGE]);
        assert_eq!(p.json()["presetColors"], json!(["FF9F0A"]));
        p.set("presetColors", json!([]));
        assert!(palette(&p).is_empty());
        p.remove("presetColors");
        assert_eq!(palette(&p), DEFAULT_COLORS);
    }
}
