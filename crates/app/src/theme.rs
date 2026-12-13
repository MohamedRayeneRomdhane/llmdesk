use std::path::PathBuf;
use std::sync::Arc;

use egui::epaint::text::{FallbackRequest, FontInsert, FontPriority, InsertFontFamily};
use egui::{Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Id, Stroke, TextStyle};
use llmdesk_core::launch::Kind;
use llmdesk_core::store;
use llmdesk_rich::{BOLD, ICONS, Palette};
use llmdesk_term::Scheme;

/// Colours of everything around the terminals.
#[derive(Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    /// Tab strip, sidebar and status bar.
    pub chrome: Color32,
    /// Dialogs and the command palette.
    pub raised: Color32,
    pub line: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub danger: Color32,
    /// Finished, added, fits.
    pub good: Color32,
    /// Conversations and pages.
    pub surface: Color32,
    /// What the user wrote.
    pub bubble: Color32,
    claude: Color32,
    antigravity: Color32,
    local: Color32,
    shell: Color32,
    pub terminal: &'static Scheme,
    pub rich: &'static Palette,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

static DARK: Theme = Theme {
    dark: true,
    chrome: hex(0x1b1d23),
    raised: hex(0x24272f),
    line: hex(0x2e323b),
    text: hex(0xe3e5ea),
    dim: hex(0x979dab),
    accent: hex(0xe9b872),
    danger: hex(0xe8818a),
    good: hex(0x8cc98f),
    surface: hex(0x14161b),
    bubble: hex(0x262a34),
    claude: hex(0xe08a6b),
    antigravity: hex(0x7cb3ee),
    local: hex(0x7fcfae),
    shell: hex(0x8a91a0),
    terminal: &llmdesk_term::DARK,
    rich: &DARK_TEXT,
};

static DARK_TEXT: Palette = Palette {
    text: hex(0xe3e5ea),
    dim: hex(0x979dab),
    link: hex(0x8fbdf2),
    line: hex(0x2e323b),
    well: hex(0x1d2027),
    keyword: hex(0xe0948a),
    string: hex(0x9fcf9a),
    number: hex(0xe5bd7d),
    comment: hex(0x8d94a4),
    function: hex(0x8fbdf2),
    type_name: hex(0x7fcfc4),
};

static LIGHT: Theme = Theme {
    dark: false,
    chrome: hex(0xefede6),
    raised: hex(0xffffff),
    line: hex(0xdad6cb),
    text: hex(0x2b2e36),
    dim: hex(0x62666f),
    accent: hex(0xa05a08),
    danger: hex(0xb3303b),
    good: hex(0x2b6e38),
    surface: hex(0xfaf9f5),
    bubble: hex(0xe9e5da),
    claude: hex(0xa5461f),
    antigravity: hex(0x1f62ab),
    local: hex(0x1a6b52),
    shell: hex(0x6b707b),
    terminal: &llmdesk_term::LIGHT,
    rich: &LIGHT_TEXT,
};

static LIGHT_TEXT: Palette = Palette {
    text: hex(0x2b2e36),
    dim: hex(0x62666f),
    link: hex(0x1f62ab),
    line: hex(0xdad6cb),
    well: hex(0xf1eee6),
    keyword: hex(0xa5321f),
    string: hex(0x2b6e38),
    number: hex(0x8a5200),
    comment: hex(0x62666f),
    function: hex(0x1f62ab),
    type_name: hex(0x17675f),
};

impl Theme {
    pub fn get(choice: store::Theme) -> &'static Self {
        match choice {
            store::Theme::Dark => &DARK,
            store::Theme::Light => &LIGHT,
        }
    }

    pub fn kind(&self, kind: Kind) -> Color32 {
        match kind {
            Kind::Claude => self.claude,
            Kind::Antigravity => self.antigravity,
            Kind::Ollama => self.local,
            Kind::File => self.dim,
            _ => self.shell,
        }
    }

    /// Background of hovered (`0.5`) and selected (`1.0`) rows.
    pub fn highlight(&self, amount: f32) -> Color32 {
        self.text.gamma_multiply(0.10 * amount)
    }

    pub fn apply(&self, ctx: &Context) {
        let choice = if self.dark { egui::Theme::Dark } else { egui::Theme::Light };
        ctx.set_theme(choice);
        ctx.style_mut_of(choice, |style| {
            let visuals = &mut style.visuals;
            visuals.panel_fill = self.chrome;
            visuals.window_fill = self.raised;
            visuals.window_stroke = Stroke::new(1.0, self.line);
            visuals.window_corner_radius = CornerRadius::same(10);
            visuals.menu_corner_radius = CornerRadius::same(8);
            visuals.extreme_bg_color = self.terminal.background;
            visuals.text_edit_bg_color = Some(self.highlight(0.6));
            visuals.selection.bg_fill = self.accent.gamma_multiply(0.30);
            visuals.selection.stroke = Stroke::new(1.0, self.text);
            visuals.override_text_color = Some(self.text);
            visuals.hyperlink_color = self.accent;
            let widgets = &mut visuals.widgets;
            for (widget, fill, border) in [
                (&mut widgets.noninteractive, self.chrome, self.line),
                (&mut widgets.inactive, self.highlight(0.6), Color32::TRANSPARENT),
                (&mut widgets.hovered, self.highlight(1.2), self.line),
                (&mut widgets.active, self.highlight(1.8), self.accent),
                (&mut widgets.open, self.highlight(1.2), self.line),
            ] {
                widget.bg_fill = fill;
                widget.weak_bg_fill = fill;
                widget.bg_stroke = Stroke::new(1.0, border);
                widget.corner_radius = CornerRadius::same(6);
                widget.expansion = 0.0;
            }
            // Empty checkboxes and slider rails need more than buttons with a label.
            widgets.inactive.bg_fill = self.highlight(1.8);
            style.spacing.button_padding = egui::vec2(12.0, 6.0);
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.text_styles = [
                (TextStyle::Small, FontId::proportional(12.0)),
                (TextStyle::Body, FontId::proportional(14.0)),
                (TextStyle::Button, FontId::proportional(14.0)),
                (TextStyle::Heading, FontId::proportional(20.0)),
                (TextStyle::Monospace, FontId::monospace(13.0)),
            ]
            .into();
        });
    }
}

/// Short eased transitions. With reduced motion everything jumps to its end state, and egui asks
/// for no extra frames either way once a value has settled.
#[derive(Clone, Copy)]
pub struct Motion {
    pub reduced: bool,
}

impl Motion {
    const SECONDS: f32 = 0.15;

    fn seconds(self) -> f32 {
        if self.reduced { 0.0 } else { Self::SECONDS }
    }

    /// 0 to 1 and back, following `on`.
    pub fn toggle(self, ctx: &Context, id: Id, on: bool) -> f32 {
        ctx.animate_bool_with_time_and_easing(id, on, self.seconds(), egui::emath::easing::cubic_out)
    }

    pub fn slide(self, ctx: &Context, id: Id, target: f32) -> f32 {
        ctx.animate_value_with_time(id, target, self.seconds())
    }
}

fn fonts_dir() -> PathBuf {
    std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_default().join("Fonts")
}

/// Uses fonts that ship with Windows, so none are bundled.
pub fn install_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::empty();
    for (family, candidates) in [
        (FontFamily::Proportional, ["segoeui.ttf", "tahoma.ttf"]),
        (FontFamily::Monospace, ["CascadiaMono.ttf", "consola.ttf"]),
        (FontFamily::Name(BOLD.into()), ["seguisb.ttf", "tahomabd.ttf"]),
        (FontFamily::Name(ICONS.into()), ["SegoeIcons.ttf", "segmdl2.ttf"]),
    ] {
        let found = candidates.iter().find_map(|name| Some((*name, std::fs::read(fonts_dir().join(name)).ok()?)));
        if let Some((name, bytes)) = found {
            let mut data = FontData::from_owned(bytes);
            if name == "CascadiaMono.ttf" {
                // Its regular weight looks bold next to Segoe UI.
                data.tweak.coords.push(b"wght", 350.0);
            }
            fonts.font_data.insert(name.into(), Arc::new(data));
            fonts.families.insert(family, vec![name.into()]);
        }
    }
    // A family without fonts would end the program when used.
    let normal = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for name in [BOLD, ICONS] {
        fonts.families.entry(FontFamily::Name(name.into())).or_insert_with(|| normal.clone());
    }
    ctx.set_fonts(fonts);
    // Loaded only when a character needs it: agent interfaces use many symbols, shells hardly any.
    ctx.add_font_provider(Arc::new(symbol_font));
}

fn symbol_font(request: &FallbackRequest<'_>) -> Option<FontInsert> {
    const NAME: &str = "seguisym.ttf";
    let c = request.cluster.chars().next()?;
    // The ranges Segoe UI Symbol covers. Anything else goes to the system font lookup.
    let covered = matches!(c as u32, 0x2000..=0x2bff | 0x4dc0..=0x4dff | 0x1d300..=0x1d7ff);
    if !covered {
        return None;
    }
    let bytes = std::fs::read(fonts_dir().join(NAME)).ok()?;
    let families = vec![InsertFontFamily { family: request.family.clone(), priority: FontPriority::Lowest }];
    Some(FontInsert::new(NAME, FontData::from_owned(bytes), families))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_readable_in_both_themes() {
        let luminance = |c: Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        for theme in [&DARK, &LIGHT] {
            for background in [theme.chrome, theme.raised, theme.surface] {
                let providers = [theme.claude, theme.antigravity, theme.local];
                for text in [theme.text, theme.dim, theme.accent, theme.danger, theme.good].into_iter().chain(providers)
                {
                    let (a, b) = (luminance(text), luminance(background));
                    let contrast = f32::max(a / b, b / a);
                    assert!(contrast >= 4.5, "{text:?} on {background:?} is {contrast:.1}");
                }
            }
            let code = theme.rich;
            for text in [code.text, code.dim, code.link, code.keyword, code.string, code.number, code.comment] {
                let (a, b) = (luminance(text), luminance(code.well));
                assert!(f32::max(a / b, b / a) >= 4.5, "{text:?} in code");
            }
        }
    }
}
