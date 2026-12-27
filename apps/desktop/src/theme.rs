//! Design tokens for RustyTerm: "Navy & Azure".
//!
//! Every colour, type style and spacing step the UI uses comes from this module. `Palette::new`
//! resolves the dark ("Noche") or light ("Día") theme from `branding/tokens.json`
//! (`themes.dark.palette` / `themes.light.palette`). The sidebar keeps its own brand-navy token
//! set (`SidebarPalette`, resolved through `Palette::sidebar`) in both themes, so the rail always
//! reads as the brand while the rest of the UI follows the theme (and the OS when the preference
//! is System). The terminal keeps its own deep-navy "Noche" palette in both themes so the shell
//! stays the protagonist.
//!
//! Fonts: Montserrat (UI) and JetBrains Mono (terminal / code), both SIL OFL 1.1, bundled
//! under `apps/desktop/assets/fonts/` and registered through `AppSpec::fonts`. Rune resolves the
//! typographic family (name ID 16), so the five Montserrat files register as one family.

use rune::Color;

/// Font family names registered with Rune's text engine.
pub const FONT_SANS: &str = "Montserrat";
pub const FONT_MONO: &str = "JetBrains Mono";

/// Spacing, radius and control-size steps (4 pt grid, controls 6–10 pt radii).
#[allow(dead_code)] // Complete token scale: some steps are reserved for upcoming panels.
pub mod metrics {
    pub const S1: f32 = 4.0;
    pub const S2: f32 = 8.0;
    pub const S3: f32 = 12.0;
    pub const S4: f32 = 16.0;
    pub const S5: f32 = 20.0;
    pub const S6: f32 = 24.0;
    pub const S8: f32 = 32.0;

    pub const R_XS: f32 = 4.0;
    pub const R_SM: f32 = 6.0;
    pub const R_MD: f32 = 8.0;
    pub const R_LG: f32 = 10.0;
    pub const R_XL: f32 = 12.0;

    pub const SIDEBAR_W: f32 = 292.0;
    pub const TAB_STRIP_H: f32 = 44.0;
    pub const STATUS_H: f32 = 30.0;
    pub const CONTROL_H: f32 = 32.0;
    pub const INPUT_H: f32 = 34.0;
    pub const ROW_H: f32 = 52.0;
}

/// Type scale. Weights stay within the bundled faces (400 / 500 / 600 / 700 / 800 for
/// Montserrat, 400 / 500 / 700 for JetBrains Mono). Sentence case everywhere; no all-caps
/// labels.
#[allow(dead_code)] // Complete type scale: larger display steps are reserved for future screens.
pub mod ts {
    use rune::tok::TextStyle;

    pub const DISPLAY: TextStyle = TextStyle::new(28.0, 700.0).lh(35.0).tracking(-0.3);
    pub const TITLE_LG: TextStyle = TextStyle::new(26.0, 700.0).lh(33.0).tracking(-0.3);
    pub const HERO: TextStyle = TextStyle::new(32.0, 700.0).lh(40.0).tracking(-0.4);
    pub const H1: TextStyle = TextStyle::new(20.0, 600.0).lh(27.0).tracking(-0.1);
    pub const H2: TextStyle = TextStyle::new(14.0, 600.0).lh(20.0);
    pub const H3: TextStyle = TextStyle::new(13.0, 600.0).lh(19.0);
    pub const BODY: TextStyle = TextStyle::new(13.0, 400.0).lh(19.0);
    pub const BODY_MEDIUM: TextStyle = TextStyle::new(13.0, 500.0).lh(19.0);
    pub const BODY_SEMI: TextStyle = TextStyle::new(13.0, 600.0).lh(19.0);
    pub const SMALL: TextStyle = TextStyle::new(12.0, 400.0).lh(17.0);
    pub const SMALL_MEDIUM: TextStyle = TextStyle::new(12.0, 500.0).lh(17.0);
    pub const LABEL: TextStyle = TextStyle::new(12.0, 500.0).lh(16.0);
    pub const MICRO: TextStyle = TextStyle::new(11.0, 600.0).lh(15.0);
    pub const BRAND: TextStyle = TextStyle::new(17.0, 700.0).lh(22.0).tracking(-0.2);
    pub const MONO: TextStyle = TextStyle::new(12.0, 400.0).lh(18.0).mono();
    pub const MONO_MEDIUM: TextStyle = TextStyle::new(12.0, 500.0).lh(18.0).mono();
    pub const MONO_MED: TextStyle = TextStyle::new(12.0, 500.0).lh(18.0).mono();
    pub const MONO_MICRO: TextStyle = TextStyle::new(11.0, 400.0).lh(16.0).mono();
    pub const TERM_BOLD_WEIGHT: f32 = 700.0;

    /// Terminal face for a configured pixel size; line box is 1.52× for a dense operator grid.
    pub const fn term(px: f32) -> TextStyle {
        TextStyle::new(px, 400.0).mono().lh(px * 1.52)
    }
}

/// Resolved colours for one appearance. Copyable and cheap; build with [`Palette::new`].
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,

    // Chrome
    pub bg: Color,
    pub panel: Color,
    pub raised: Color,
    pub raised_2: Color,
    pub bar: Color,
    pub hairline: Color,
    pub hairline_soft: Color,
    pub overlay_border: Color,

    // Text
    pub text: Color,
    pub text_soft: Color,
    pub muted: Color,
    pub faint: Color,
    pub disabled: Color,

    // Accent & status
    pub accent: Color,
    pub accent_ink: Color,
    pub accent_soft: Color,
    pub accent_line: Color,
    pub accent_text: Color,
    pub success: Color,
    pub success_soft: Color,
    pub success_text: Color,
    pub danger: Color,
    pub danger_ink: Color,
    pub danger_soft: Color,
    pub danger_text: Color,
    pub warning: Color,
    pub warning_soft: Color,
    pub warning_text: Color,
    pub focus: Color,

    // Interaction & elevation
    pub hover: Color,
    pub press: Color,
    pub input_bg: Color,
    pub kbd_bg: Color,
    pub scrim: Color,
    pub shadow: Color,
    pub shadow_soft: Color,

    // Terminal canvas (identical in both themes: the deep-navy "Noche" terminal)
    pub term_bg: Color,
    pub term_bg_soft: Color,
    pub term_line: Color,
    pub term_fg: Color,
    pub term_dim: Color,
    pub term_faint: Color,
    pub term_green: Color,
    pub term_cyan: Color,
    pub term_blue: Color,
    pub term_yellow: Color,
    pub term_red: Color,
    pub term_magenta: Color,
    pub term_white: Color,
    /// Terminal text selection highlight (`themes.dark.terminal.selection.bg`; Noche).
    pub term_sel_bg: Color,
    /// Ink for selected terminal text (`themes.dark.terminal.selection.fg`; Noche).
    pub term_sel_fg: Color,
}

fn c(r: u8, g: u8, b: u8) -> Color {
    Color::srgb_u8(r, g, b)
}

fn ca(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::srgb_u8(r, g, b).alpha(a)
}

impl Palette {
    #[must_use]
    pub fn new(dark: bool) -> Self {
        let chrome = if dark {
            // "Noche": deep navy ink field, bright azure accent.
            Chrome {
                bg: c(0x00, 0x1B, 0x3F),
                panel: c(0x00, 0x21, 0x4D),
                raised: c(0x00, 0x29, 0x5C),
                raised_2: c(0x00, 0x2F, 0x6C),
                bar: c(0x00, 0x14, 0x30),
                hairline: ca(0x8F, 0xBC, 0xFF, 0.20),
                hairline_soft: ca(0x8F, 0xBC, 0xFF, 0.10),
                overlay_border: ca(0x8F, 0xBC, 0xFF, 0.24),
                text: c(0xF2, 0xF7, 0xFF),
                text_soft: c(0xC9, 0xD9, 0xF2),
                muted: c(0x9D, 0xB3, 0xD6),
                faint: c(0x83, 0x9C, 0xC6),
                disabled: ca(0xF2, 0xF7, 0xFF, 0.36),
                accent: c(0x5A, 0xA2, 0xFF),
                accent_ink: c(0x00, 0x1B, 0x3F),
                accent_soft: ca(0x5A, 0xA2, 0xFF, 0.16),
                accent_line: ca(0x5A, 0xA2, 0xFF, 0.56),
                accent_text: c(0x8F, 0xBC, 0xFF),
                success: c(0x4F, 0xD6, 0xA0),
                success_soft: ca(0x4F, 0xD6, 0xA0, 0.14),
                success_text: c(0x4F, 0xD6, 0xA0),
                danger: c(0xFF, 0x7A, 0x7A),
                danger_ink: c(0x2A, 0x08, 0x08),
                danger_soft: ca(0xFF, 0x7A, 0x7A, 0.15),
                danger_text: c(0xFF, 0x8A, 0x8A),
                warning: c(0xFF, 0xB4, 0x54),
                warning_soft: ca(0xFF, 0xB4, 0x54, 0.14),
                warning_text: c(0xFF, 0xB4, 0x54),
                focus: c(0x8F, 0xBC, 0xFF),
                hover: ca(0x8F, 0xBC, 0xFF, 0.07),
                press: ca(0x8F, 0xBC, 0xFF, 0.12),
                input_bg: c(0x00, 0x17, 0x3A),
                kbd_bg: c(0x00, 0x30, 0x6A),
                scrim: ca(0x00, 0x08, 0x18, 0.64),
                shadow: ca(0x00, 0x06, 0x14, 0.55),
                shadow_soft: ca(0x00, 0x06, 0x14, 0.35),
            }
        } else {
            // "Día": cool mist and white panels, electric azure accent.
            Chrome {
                bg: c(0xF3, 0xF6, 0xFB),
                panel: c(0xFF, 0xFF, 0xFF),
                raised: c(0xF7, 0xFA, 0xFD),
                raised_2: c(0xEA, 0xF1, 0xF9),
                bar: c(0xEA, 0xF0, 0xF8),
                hairline: c(0xD7, 0xE1, 0xEE),
                hairline_soft: c(0xE6, 0xED, 0xF6),
                overlay_border: ca(0x00, 0x1B, 0x3F, 0.14),
                text: c(0x0B, 0x1F, 0x3A),
                text_soft: c(0x2C, 0x42, 0x63),
                muted: c(0x4B, 0x5E, 0x78),
                faint: c(0x5A, 0x6D, 0x87),
                disabled: ca(0x0B, 0x1F, 0x3A, 0.38),
                accent: c(0x00, 0x61, 0xFF),
                accent_ink: c(0xFF, 0xFF, 0xFF),
                accent_soft: c(0xE6, 0xF0, 0xFF),
                accent_line: ca(0x00, 0x61, 0xFF, 0.42),
                accent_text: c(0x00, 0x52, 0xD9),
                success: c(0x0F, 0x7A, 0x4F),
                success_soft: c(0xE4, 0xF5, 0xED),
                success_text: c(0x0B, 0x6B, 0x45),
                danger: c(0xC4, 0x32, 0x2B),
                danger_ink: c(0xFF, 0xFF, 0xFF),
                danger_soft: c(0xFD, 0xEC, 0xEA),
                danger_text: c(0xB4, 0x23, 0x18),
                warning: c(0xF2, 0xA9, 0x3B),
                warning_soft: c(0xFF, 0xF3, 0xDE),
                warning_text: c(0x8A, 0x56, 0x08),
                focus: c(0x00, 0x47, 0xBF),
                hover: ca(0x0B, 0x1F, 0x3A, 0.045),
                press: ca(0x0B, 0x1F, 0x3A, 0.08),
                input_bg: c(0xFF, 0xFF, 0xFF),
                kbd_bg: c(0xE8, 0xEE, 0xF7),
                scrim: ca(0x03, 0x0F, 0x24, 0.48),
                shadow: ca(0x06, 0x18, 0x36, 0.22),
                shadow_soft: ca(0x06, 0x18, 0x36, 0.10),
            }
        };

        Self {
            dark,
            bg: chrome.bg,
            panel: chrome.panel,
            raised: chrome.raised,
            raised_2: chrome.raised_2,
            bar: chrome.bar,
            hairline: chrome.hairline,
            hairline_soft: chrome.hairline_soft,
            overlay_border: chrome.overlay_border,
            text: chrome.text,
            text_soft: chrome.text_soft,
            muted: chrome.muted,
            faint: chrome.faint,
            disabled: chrome.disabled,
            accent: chrome.accent,
            accent_ink: chrome.accent_ink,
            accent_soft: chrome.accent_soft,
            accent_line: chrome.accent_line,
            accent_text: chrome.accent_text,
            success: chrome.success,
            success_soft: chrome.success_soft,
            success_text: chrome.success_text,
            danger: chrome.danger,
            danger_ink: chrome.danger_ink,
            danger_soft: chrome.danger_soft,
            danger_text: chrome.danger_text,
            warning: chrome.warning,
            warning_soft: chrome.warning_soft,
            warning_text: chrome.warning_text,
            focus: chrome.focus,
            hover: chrome.hover,
            press: chrome.press,
            input_bg: chrome.input_bg,
            kbd_bg: chrome.kbd_bg,
            scrim: chrome.scrim,
            shadow: chrome.shadow,
            shadow_soft: chrome.shadow_soft,
            // Terminal: the deep-navy "Noche" table, identical in both themes.
            term_bg: c(0x00, 0x1B, 0x3F),
            term_bg_soft: c(0x00, 0x21, 0x4D),
            term_line: c(0x0E, 0x3B, 0x70),
            term_fg: c(0xE6, 0xF0, 0xFF),
            term_dim: c(0x8C, 0xA5, 0xCB),
            term_faint: c(0x6C, 0x88, 0xB5),
            term_green: c(0x4F, 0xD6, 0xA0),
            term_cyan: c(0x56, 0xD9, 0xEA),
            term_blue: c(0x5A, 0xA2, 0xFF),
            term_yellow: c(0xFF, 0xC4, 0x6B),
            term_red: c(0xFF, 0x7A, 0x85),
            term_magenta: c(0xB7, 0x9C, 0xFF),
            term_white: c(0xC9, 0xD8, 0xEE),
            // The terminal always uses Noche, so selection uses its dark table in both themes.
            term_sel_bg: c(0x1F, 0x4E, 0x97),
            term_sel_fg: c(0xFF, 0xFF, 0xFF),
        }
    }

    /// Sidebar rail palette: the brand navy in every theme (Noche and Día alike). Mirrors
    /// `branding/tokens.json` → `sidebar`; the rest of the UI keeps using `Palette::new(dark)`.
    /// `dark` is true because the rail is a dark surface for shared widgets (hover/press logic),
    /// not because of the selected theme.
    #[must_use]
    pub fn sidebar(&self) -> Self {
        let s = SidebarPalette::new();
        Self {
            dark: true,
            bg: s.bg,
            panel: s.bg,
            raised: s.raised,
            raised_2: s.raised,
            bar: s.press,
            hairline: s.hairline,
            hairline_soft: s.hairline_soft,
            overlay_border: s.overlay_border,
            text: s.text,
            text_soft: s.text_soft,
            muted: s.muted,
            faint: s.faint,
            disabled: s.disabled,
            accent: s.accent,
            accent_ink: s.accent_ink,
            accent_soft: s.accent_soft,
            accent_line: s.accent_line,
            accent_text: s.accent_text,
            success: s.success,
            success_soft: s.success_soft,
            success_text: s.success_text,
            danger: s.danger,
            danger_ink: s.danger_ink,
            danger_soft: s.danger_soft,
            danger_text: s.danger_text,
            warning: s.warning,
            warning_soft: s.warning_soft,
            warning_text: s.warning_text,
            focus: s.focus,
            hover: s.hover,
            press: s.press,
            input_bg: s.input_bg,
            kbd_bg: s.kbd_bg,
            scrim: s.scrim,
            shadow: s.shadow,
            shadow_soft: s.shadow_soft,
            // Unused inside the rail; keep the active theme's terminal table.
            term_bg: self.term_bg,
            term_bg_soft: self.term_bg_soft,
            term_line: self.term_line,
            term_fg: self.term_fg,
            term_dim: self.term_dim,
            term_faint: self.term_faint,
            term_green: self.term_green,
            term_cyan: self.term_cyan,
            term_blue: self.term_blue,
            term_yellow: self.term_yellow,
            term_red: self.term_red,
            term_magenta: self.term_magenta,
            term_white: self.term_white,
            term_sel_bg: self.term_sel_bg,
            term_sel_fg: self.term_sel_fg,
        }
    }
}

/// Brand-navy sidebar tokens, identical in both themes. Every contrast pair used by the rail
/// meets WCAG 2.2 AA on `#003473`: text 11.2:1, soft text 8.8:1, muted 7.1:1, sky 6.2:1
/// (4.8:1 on the selected wash), accent ink on bright azure 6.6:1, status dots 4.6–6.9:1 and
/// the sky focus ring 6.2:1. Mirrors `branding/tokens.json` → `sidebar`.
#[derive(Clone, Copy)]
pub struct SidebarPalette {
    /// Brand navy field (navy.700).
    pub bg: Color,
    /// Lifted navy for open rows and the empty-state tile.
    pub raised: Color,
    /// Sunken navy for the search field (ink.800).
    pub input_bg: Color,
    /// Keyboard-shortcut chip.
    pub kbd_bg: Color,
    /// Ice wash for hover states.
    pub hover: Color,
    /// Sunken navy press state (ink.850).
    pub press: Color,
    pub hairline: Color,
    pub hairline_soft: Color,
    pub overlay_border: Color,
    /// Primary text (azure.050).
    pub text: Color,
    /// Secondary text (azure.200).
    pub text_soft: Color,
    /// Metadata and inactive icons (soft ice).
    pub muted: Color,
    /// Placeholders and counts (azure.300 sky).
    pub faint: Color,
    pub disabled: Color,
    /// Bright azure fill for primary actions and connecting dots (azure.400).
    pub accent: Color,
    /// Ink text/icons on the azure fill (ink.900).
    pub accent_ink: Color,
    /// Selected row, chip and active tool background.
    pub accent_soft: Color,
    /// Selected row, chip and active tool border.
    pub accent_line: Color,
    /// Accent text and icons on navy (azure.300 sky).
    pub accent_text: Color,
    pub success: Color,
    pub success_soft: Color,
    pub success_text: Color,
    pub danger: Color,
    pub danger_ink: Color,
    pub danger_soft: Color,
    pub danger_text: Color,
    pub warning: Color,
    pub warning_soft: Color,
    pub warning_text: Color,
    /// Focus ring on navy (azure.300 sky).
    pub focus: Color,
    pub scrim: Color,
    pub shadow: Color,
    pub shadow_soft: Color,
}

impl SidebarPalette {
    #[must_use]
    pub fn new() -> Self {
        Self {
            bg: c(0x00, 0x34, 0x73),
            raised: c(0x00, 0x41, 0x8A),
            input_bg: c(0x00, 0x29, 0x5C),
            kbd_bg: c(0x00, 0x30, 0x6A),
            hover: ca(0xC9, 0xDE, 0xFF, 0.10),
            press: c(0x00, 0x21, 0x4D),
            hairline: ca(0xC9, 0xDE, 0xFF, 0.30),
            hairline_soft: ca(0xC9, 0xDE, 0xFF, 0.14),
            overlay_border: ca(0xC9, 0xDE, 0xFF, 0.34),
            text: c(0xF2, 0xF7, 0xFF),
            text_soft: c(0xC9, 0xDE, 0xFF),
            muted: c(0xA9, 0xC8, 0xF5),
            faint: c(0x8F, 0xBC, 0xFF),
            disabled: ca(0xF2, 0xF7, 0xFF, 0.40),
            accent: c(0x5A, 0xA2, 0xFF),
            accent_ink: c(0x00, 0x1B, 0x3F),
            accent_soft: ca(0x5A, 0xA2, 0xFF, 0.16),
            accent_line: ca(0x8F, 0xBC, 0xFF, 0.60),
            accent_text: c(0x8F, 0xBC, 0xFF),
            success: c(0x4F, 0xD6, 0xA0),
            success_soft: ca(0x4F, 0xD6, 0xA0, 0.16),
            success_text: c(0x4F, 0xD6, 0xA0),
            danger: c(0xFF, 0x7A, 0x7A),
            danger_ink: c(0x2A, 0x08, 0x08),
            danger_soft: ca(0xFF, 0x7A, 0x7A, 0.16),
            danger_text: c(0xFF, 0x8A, 0x8A),
            warning: c(0xFF, 0xB4, 0x54),
            warning_soft: ca(0xFF, 0xB4, 0x54, 0.16),
            warning_text: c(0xFF, 0xB4, 0x54),
            focus: c(0x8F, 0xBC, 0xFF),
            scrim: ca(0x00, 0x08, 0x18, 0.64),
            shadow: ca(0x00, 0x06, 0x14, 0.55),
            shadow_soft: ca(0x00, 0x06, 0x14, 0.35),
        }
    }
}

impl Default for SidebarPalette {
    fn default() -> Self {
        Self::new()
    }
}

struct Chrome {
    bg: Color,
    panel: Color,
    raised: Color,
    raised_2: Color,
    bar: Color,
    hairline: Color,
    hairline_soft: Color,
    overlay_border: Color,
    text: Color,
    text_soft: Color,
    muted: Color,
    faint: Color,
    disabled: Color,
    accent: Color,
    accent_ink: Color,
    accent_soft: Color,
    accent_line: Color,
    accent_text: Color,
    success: Color,
    success_soft: Color,
    success_text: Color,
    danger: Color,
    danger_ink: Color,
    danger_soft: Color,
    danger_text: Color,
    warning: Color,
    warning_soft: Color,
    warning_text: Color,
    focus: Color,
    hover: Color,
    press: Color,
    input_bg: Color,
    kbd_bg: Color,
    scrim: Color,
    shadow: Color,
    shadow_soft: Color,
}
