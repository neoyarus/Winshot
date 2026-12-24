//! Applying colors, letter styles and tool options to what is selected or being typed.

use std::sync::Arc;

use crate::Canvas;
use crate::color::Color;
use crate::geom::Rect;
use crate::input::widened;
use crate::model::*;
use crate::text::Layout;
use crate::text_edit::{INSET, min_height};

impl Annotation {
    /// Changes the style of all text.
    fn restyle(&mut self, change: impl Fn(&mut TextStyle)) {
        self.rich_text = self.styled_text();
        for run in self.rich_text.iter_mut().flat_map(|r| &mut r.runs) {
            change(&mut run.style);
        }
    }

    fn natural_width(&self) -> f64 {
        let width = |rich: RichText| Layout::unwrapped(&rich, self.font_size).size().0;
        self.styled_text().map_or(0.0, width).ceil() + 2.0 * INSET
    }

    /// True when the box is too narrow for the longest line.
    pub(crate) fn text_wraps(&self) -> bool {
        self.text_rect.is_some_and(|r| self.natural_width() > r.w + 1.0)
    }

    fn set_text_rect(&mut self, r: Rect) {
        self.text_rect = Some(r);
        (self.start, self.end) = (r.min(), r.max());
    }

    fn text_height(&self, width: f64) -> f64 {
        let rich = self.styled_text().unwrap_or_default();
        let layout = Layout::new(&rich, width - 2.0 * INSET, self.font_size, self.color);
        (layout.size().1.ceil() + 2.0 * INSET).max(min_height(self.font_size))
    }

    /// Makes the box tall enough for its text.
    pub(crate) fn fit_text(&mut self) {
        if !self.has_text() {
            return;
        }
        self.text_image = None;
        if let Some(r) = self.text_rect {
            self.set_text_rect(Rect { h: r.h.max(self.text_height(r.w)), ..r });
        }
    }

    /// Changes something about the letters and fits the box again: text on one line stays on one line.
    pub(crate) fn change_letters(&mut self, change: impl FnOnce(&mut Annotation)) {
        let wrapped = self.text_wraps();
        change(self);
        if let Some(mut r) = self.text_rect {
            if !wrapped {
                r = widened(r, self.natural_width().max(20.0), self.align);
            }
            r.h = self.text_height(r.w);
            self.set_text_rect(r);
        }
    }

    pub(crate) fn same_text_look(&self, o: &Annotation) -> bool {
        let look = |a: &Annotation| {
            (a.font_size, a.font_family.clone(), a.align, a.text_background, a.text_outline, a.text_stroke)
        };
        look(self) == look(o)
    }
}

impl Canvas {
    pub(crate) fn reset_text_style(&mut self) {
        self.text_style = TextStyle { font_family: self.text_family(), ..TextStyle::default() };
    }

    fn text_family(&self) -> Option<Arc<str>> {
        Some(self.settings.text_font_family.as_str()).filter(|f| *f != "System" && !f.is_empty()).map(Into::into)
    }

    /// Makes the text tool look like `a`, so the toolbar shows and changes its style.
    pub(crate) fn adopt_text_style(&mut self, a: &Annotation) {
        let s = &mut self.settings;
        s.text_font_size = a.font_size;
        s.text_font_family = a.font_family.as_deref().unwrap_or("System").to_owned();
        s.text_background_enabled = a.text_background.is_some();
        s.text_background = a.text_background.unwrap_or(s.text_background);
        s.text_outline_enabled = a.text_outline.is_some();
        s.text_outline_color = a.text_outline.unwrap_or(s.text_outline_color);
        s.text_stroke_enabled = a.text_stroke.is_some();
        s.text_stroke_color = a.text_stroke.unwrap_or(s.text_stroke_color);
        self.text_align = a.align;
        self.text_style = a.default_text_style();
    }

    pub(crate) fn adopt_selected_text(&mut self) {
        if let Some(a) = self.selected().filter(|a| a.tool == Tool::Text).cloned() {
            self.adopt_text_style(&a);
        }
    }

    /// Changes the selected annotation. Changes with the same key in one drag are one undo step.
    pub(crate) fn style_selected(&mut self, key: &'static str, change: impl FnOnce(&mut Annotation)) {
        let Some(id) = self.selected().map(|a| a.id) else { return };
        self.history.checkpoint_merged(&mut self.doc, key);
        if let Some(a) = self.doc.get_mut(id) {
            change(a);
            if a.tool == Tool::Text && a.has_text() {
                a.text_image = crate::draw::text_snapshot(a);
            }
        }
        self.rebake(&[id]);
    }

    /// Picks the drawing color, and colors what is selected or being typed.
    pub fn set_color(&mut self, color: Color) {
        self.apply_color(color, None);
    }

    pub(crate) fn apply_color(&mut self, color: Color, opacity: Option<f64>) {
        self.settings.color = color.with_alpha(1.0);
        if let Some(opacity) = opacity {
            self.settings.opacity = opacity;
        }
        let ink = self.color_for(Tool::Text);
        self.text_style.color = Some(ink);
        if let Some(edit) = &mut self.text_edit {
            return edit.restyle(|s| s.color = Some(ink));
        }
        if self.selection.is_empty() {
            return;
        }
        self.history.checkpoint_merged(&mut self.doc, "color");
        let ids = self.selection.clone();
        for id in &ids {
            let Some(tool) = self.doc.get(*id).map(|a| a.tool) else { continue };
            let color = self.color_for(tool);
            if let Some(a) = self.doc.get_mut(*id) {
                a.color = color;
                if tool == Tool::Text {
                    a.restyle(|s| s.color = Some(color));
                    if a.has_text() {
                        a.text_image = crate::draw::text_snapshot(a);
                    }
                }
            }
        }
        self.rebake(&ids);
    }

    /// Changes the letters of the typed or selected text.
    fn restyle_letters(&mut self, key: &'static str, change: impl Fn(&mut TextStyle)) {
        change(&mut self.text_style);
        if let Some(edit) = &mut self.text_edit {
            return edit.restyle(change);
        }
        if self.selected().is_none_or(|a| a.tool != Tool::Text) {
            return;
        }
        // The box of the annotation is laid out with the new look, so give it that first.
        let look = {
            let mut probe = Annotation::new(Tool::Text, Default::default(), Default::default(), Color::BLACK, 0.0);
            self.style_text(&mut probe);
            probe
        };
        self.style_selected(key, |a| {
            a.change_letters(|a| {
                a.restyle(&change);
                (a.font_size, a.font_family) = (look.font_size, look.font_family);
                (a.bold, a.italic) = (look.bold, look.italic);
                (a.underline, a.strikethrough) = (look.underline, look.strikethrough);
            });
        });
    }

    pub(crate) fn toggle_letters(&mut self, flag: impl Fn(&mut TextStyle) -> &mut bool) {
        let on = !*flag(&mut self.text_style.clone());
        self.restyle_letters("letters", |s| *flag(s) = on);
    }

    pub(crate) fn set_text_size(&mut self, size: f64) {
        self.settings.text_font_size = size.clamp(8.0, 200.0);
        let size = self.settings.text_font_size;
        self.restyle_letters("text size", |s| s.font_size = Some(size));
    }

    pub(crate) fn set_text_family(&mut self, family: &str) {
        self.settings.text_font_family = family.to_owned();
        let family = self.text_family();
        self.restyle_letters("font", |s| s.font_family = family.clone());
    }

    pub(crate) fn set_text_align(&mut self, align: TextAlign) {
        self.text_align = align;
        if let Some(edit) = &mut self.text_edit {
            edit.set_align(align);
        } else if self.selected().is_some_and(|a| a.tool == Tool::Text) {
            self.style_selected("align", |a| {
                a.align = align;
                a.rich_text = a.styled_text().map(|r| RichText { align, ..r });
            });
        }
    }

    /// Applies the text tool's box and stroke colors to the selected text.
    pub(crate) fn restyle_text_box(&mut self) {
        if self.text_edit.is_none() && self.selected().is_some_and(|a| a.tool == Tool::Text) {
            let s = &self.settings;
            let background = s.text_background_enabled.then_some(s.text_background);
            let outline = s.text_outline_enabled.then_some(s.text_outline_color);
            let stroke = s.text_stroke_enabled.then_some(s.text_stroke_color);
            self.style_selected("text box", |a| {
                (a.text_background, a.text_outline, a.text_stroke) = (background, outline, stroke);
            });
        }
    }
}
