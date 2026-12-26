//! Hand-drawn vector icons (24 pt view box) painted with Rune's `Shape` paths.
//!
//! Icons are decorative (`a11y_hidden`); every interactive control carries its own accessible
//! label and tooltip. No emoji or third-party icon fonts are used.

use std::cell::RefCell;
use std::collections::HashMap;

use rune::{Color, El, LineCap, Shape, canvas};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Terminal,
    Server,
    Key,
    Shield,
    ShieldCheck,
    Search,
    Plus,
    Minus,
    Lock,
    Sun,
    Moon,
    PanelLeft,
    PanelRight,
    X,
    Star,
    StarFill,
    Folder,
    File,
    FileText,
    FileScript,
    Archive,
    ImageFile,
    Upload,
    Download,
    Refresh,
    Trash,
    Pencil,
    Copy,
    Check,
    ChevronRight,
    ChevronDown,
    ChevronLeft,
    ArrowRight,
    Sliders,
    Snippets,
    Forward,
    Transfer,
    Warning,
    Info,
    Eye,
    EyeOff,
    Bolt,
    Globe,
    Wifi,
}

struct IconSpec {
    path: &'static str,
    filled: bool,
}

fn spec(kind: Icon) -> IconSpec {
    let (path, filled) = match kind {
        Icon::Terminal => (
            "M4.5 5.5 h15 a2 2 0 0 1 2 2 v9 a2 2 0 0 1 -2 2 h-15 a2 2 0 0 1 -2 -2 v-9 a2 2 0 0 1 2 -2 z M7 10 l3.2 2.6 -3.2 2.6 M12.8 15.6 h4.6",
            false,
        ),
        Icon::Server => (
            "M5.5 4.5 h13 a1.5 1.5 0 0 1 1.5 1.5 v3 a1.5 1.5 0 0 1 -1.5 1.5 h-13 a1.5 1.5 0 0 1 -1.5 -1.5 v-3 a1.5 1.5 0 0 1 1.5 -1.5 z M5.5 13.5 h13 a1.5 1.5 0 0 1 1.5 1.5 v3 a1.5 1.5 0 0 1 -1.5 1.5 h-13 a1.5 1.5 0 0 1 -1.5 -1.5 v-3 a1.5 1.5 0 0 1 1.5 -1.5 z M7.5 7.5 h.01 M7.5 16.5 h.01 M11 7.5 h4.5 M11 16.5 h4.5",
            false,
        ),
        Icon::Key => (
            "M4.5 8.5 a4 4 0 1 1 8 0 a4 4 0 1 1 -8 0 M11.4 11.4 L19.5 19.5 M15.8 15.8 l2.4 -2.4 M18 18 l2.4 -2.4",
            false,
        ),
        Icon::Shield => (
            "M12 3.2 L19 5.8 V11.8 C19 16 16.2 19.4 12 21 C7.8 19.4 5 16 5 11.8 V5.8 Z",
            false,
        ),
        Icon::ShieldCheck => (
            "M12 3.2 L19 5.8 V11.8 C19 16 16.2 19.4 12 21 C7.8 19.4 5 16 5 11.8 V5.8 Z M9 11.8 l2.2 2.2 L15.4 9.6",
            false,
        ),
        Icon::Search => (
            "M10.5 4.5 a6 6 0 1 1 0 12 a6 6 0 1 1 0 -12 M15 15 L20 20",
            false,
        ),
        Icon::Plus => ("M12 5 v14 M5 12 h14", false),
        Icon::Minus => ("M5 12 h14", false),
        Icon::Lock => (
            "M6.5 10.5 h11 a1 1 0 0 1 1 1 v7 a1 1 0 0 1 -1 1 h-11 a1 1 0 0 1 -1 -1 v-7 a1 1 0 0 1 1 -1 z M8.5 10.5 V8 a3.5 3.5 0 0 1 7 0 v2.5 M12 14.2 v2.4",
            false,
        ),
        Icon::Sun => (
            "M12 8 a4 4 0 1 1 0 8 a4 4 0 1 1 0 -8 M12 2.6 v2.1 M12 19.3 v2.1 M2.6 12 h2.1 M19.3 12 h2.1 M5.4 5.4 l1.5 1.5 M17.1 17.1 l1.5 1.5 M18.6 5.4 l-1.5 1.5 M6.9 17.1 l-1.5 1.5",
            false,
        ),
        Icon::Moon => (
            "M20 14.2 A8.5 8.5 0 1 1 9.8 4 A6.8 6.8 0 0 0 20 14.2 Z",
            false,
        ),
        Icon::PanelLeft => (
            "M4.5 5.5 h15 a1 1 0 0 1 1 1 v11 a1 1 0 0 1 -1 1 h-15 a1 1 0 0 1 -1 -1 v-11 a1 1 0 0 1 1 -1 z M9.5 5.5 v13",
            false,
        ),
        Icon::PanelRight => (
            "M4.5 5.5 h15 a1 1 0 0 1 1 1 v11 a1 1 0 0 1 -1 1 h-15 a1 1 0 0 1 -1 -1 v-11 a1 1 0 0 1 1 -1 z M14.5 5.5 v13",
            false,
        ),
        Icon::X => ("M6.5 6.5 L17.5 17.5 M17.5 6.5 L6.5 17.5", false),
        Icon::Star => (
            "M12 3.8 l2.55 5.17 5.7 0.83 -4.13 4.02 0.98 5.68 L12 16.82 6.9 19.5 7.88 13.82 3.75 9.8 9.45 8.97 Z",
            false,
        ),
        Icon::StarFill => (
            "M12 3.8 l2.55 5.17 5.7 0.83 -4.13 4.02 0.98 5.68 L12 16.82 6.9 19.5 7.88 13.82 3.75 9.8 9.45 8.97 Z",
            true,
        ),
        Icon::Folder => (
            "M3.5 7.5 a2 2 0 0 1 2 -2 h3.9 a2 2 0 0 1 1.6 0.8 l0.9 1.2 h6.6 a2 2 0 0 1 2 2 v7.5 a2 2 0 0 1 -2 2 h-13 a2 2 0 0 1 -2 -2 z",
            false,
        ),
        Icon::File => (
            "M7 3.5 h6.8 l4.2 4.2 v11.8 a1 1 0 0 1 -1 1 h-10 a1 1 0 0 1 -1 -1 v-15 a1 1 0 0 1 1 -1 z M13.5 3.5 v4.5 h4.5",
            false,
        ),
        Icon::FileText => (
            "M7 3.5 h6.8 l4.2 4.2 v11.8 a1 1 0 0 1 -1 1 h-10 a1 1 0 0 1 -1 -1 v-15 a1 1 0 0 1 1 -1 z M13.5 3.5 v4.5 h4.5 M8.8 12.2 h6.4 M8.8 15.6 h6.4 M8.8 8.9 h2.2",
            false,
        ),
        Icon::FileScript => (
            "M7 3.5 h6.8 l4.2 4.2 v11.8 a1 1 0 0 1 -1 1 h-10 a1 1 0 0 1 -1 -1 v-15 a1 1 0 0 1 1 -1 z M13.5 3.5 v4.5 h4.5 M10.2 12 l-1.9 2.4 1.9 2.4 M13.8 12 l1.9 2.4 -1.9 2.4",
            false,
        ),
        Icon::Archive => (
            "M4 8 h16 v11 a1 1 0 0 1 -1 1 h-14 a1 1 0 0 1 -1 -1 z M3 4.5 h18 v3.5 h-18 z M10 12 h4",
            false,
        ),
        Icon::ImageFile => (
            "M4.5 5.5 h15 a1.5 1.5 0 0 1 1.5 1.5 v10 a1.5 1.5 0 0 1 -1.5 1.5 h-15 a1.5 1.5 0 0 1 -1.5 -1.5 v-10 a1.5 1.5 0 0 1 1.5 -1.5 z M8.6 10 a1.2 1.2 0 1 1 0 -2.4 a1.2 1.2 0 1 1 0 2.4 M3.5 16.2 l5 -4.6 4 3.6 3 -2.6 4.5 4",
            false,
        ),
        Icon::Upload => ("M12 15.5 V4.5 M7.5 9 L12 4.5 L16.5 9 M5 19.5 h14", false),
        Icon::Download => ("M12 4.5 V15.5 M7.5 11 L12 15.5 L16.5 11 M5 19.5 h14", false),
        Icon::Refresh => ("M19.5 12 a7.5 7.5 0 1 1 -2.4 -5.5 M19.8 4.5 v4 h-4", false),
        Icon::Trash => (
            "M4.5 6.8 h15 M9.2 6.8 V4.5 h5.6 v2.3 M6.8 6.8 l0.9 12.7 h8.6 l0.9 -12.7 M10 10.8 v5 M14 10.8 v5",
            false,
        ),
        Icon::Pencil => (
            "M4 20 l1 -4.6 L16.2 4.2 a1.3 1.3 0 0 1 1.8 0 l1.8 1.8 a1.3 1.3 0 0 1 0 1.8 L8.6 19 Z M14.3 6.1 l3.6 3.6",
            false,
        ),
        Icon::Copy => (
            "M9 9 h10.5 v10.5 h-10.5 z M15 9 V4.5 h-10.5 v10.5 h4.5",
            false,
        ),
        Icon::Check => ("M5 12.6 l4.6 4.6 L19 7", false),
        Icon::ChevronRight => ("M9.5 5.5 L16 12 l-6.5 6.5", false),
        Icon::ChevronDown => ("M5.5 9.5 L12 16 l6.5 -6.5", false),
        Icon::ChevronLeft => ("M14.5 5.5 L8 12 l6.5 6.5", false),
        Icon::ArrowRight => ("M4 12 h15 M13 6 l6 6 -6 6", false),
        Icon::Sliders => (
            "M4 7 h3.3 M10.7 7 h9.3 M4 12 h9.3 M17.3 12 h2.7 M4 17 h1.3 M7.7 17 h12.3 M9 5.2 a1.8 1.8 0 1 1 0 3.6 a1.8 1.8 0 1 1 0 -3.6 M15 10.2 a1.8 1.8 0 1 1 0 3.6 a1.8 1.8 0 1 1 0 -3.6 M7 15.2 a1.8 1.8 0 1 1 0 3.6 a1.8 1.8 0 1 1 0 -3.6",
            false,
        ),
        Icon::Snippets => (
            "M8.5 7.5 L4 12 l4.5 4.5 M15.5 7.5 L20 12 l-4.5 4.5 M13.6 5.5 l-3.2 13",
            false,
        ),
        Icon::Forward => (
            "M4 8.5 h16 M16.5 5 l3.5 3.5 -3.5 3.5 M20 15.5 H4 M7.5 12 L4 15.5 7.5 19",
            false,
        ),
        Icon::Transfer => (
            "M12 3.5 v11 M8 10.5 l4 4 4 -4 M4.5 16.5 v2.5 a1.5 1.5 0 0 0 1.5 1.5 h12 a1.5 1.5 0 0 0 1.5 -1.5 v-2.5",
            false,
        ),
        Icon::Warning => (
            "M12 3.8 L21.3 19.8 H2.7 Z M12 9.5 v4.6 M12 17.1 v0.01",
            false,
        ),
        Icon::Info => (
            "M12 3.5 a8.5 8.5 0 1 1 0 17 a8.5 8.5 0 1 1 0 -17 M12 11 v5.5 M12 7.6 v0.01",
            false,
        ),
        Icon::Eye => (
            "M2.8 12 C5.2 7.4 8.5 5.2 12 5.2 s6.8 2.2 9.2 6.8 c-2.4 4.6 -5.7 6.8 -9.2 6.8 s-6.8 -2.2 -9.2 -6.8 z M12 9.2 a2.8 2.8 0 1 1 0 5.6 a2.8 2.8 0 1 1 0 -5.6",
            false,
        ),
        Icon::EyeOff => (
            "M2.8 12 C5.2 7.4 8.5 5.2 12 5.2 s6.8 2.2 9.2 6.8 c-2.4 4.6 -5.7 6.8 -9.2 6.8 s-6.8 -2.2 -9.2 -6.8 z M12 9.2 a2.8 2.8 0 1 1 0 5.6 a2.8 2.8 0 1 1 0 -5.6 M4 4 L20 20",
            false,
        ),
        Icon::Bolt => ("M13.4 2.4 L4.6 13.6 h6 L9.2 21.6 19.4 10.2 h-6 z", true),
        Icon::Globe => (
            "M12 3.5 a8.5 8.5 0 1 1 0 17 a8.5 8.5 0 1 1 0 -17 M3.5 12 h17 M12 3.5 c2.5 2.4 3.8 5.3 3.8 8.5 s-1.3 6.1 -3.8 8.5 c-2.5 -2.4 -3.8 -5.3 -3.8 -8.5 s1.3 -6.1 3.8 -8.5 z",
            false,
        ),
        Icon::Wifi => (
            "M3.5 9.2 C8.2 4.9 15.8 4.9 20.5 9.2 M6.6 12.6 C9.6 9.8 14.4 9.8 17.4 12.6 M9.7 16 C11 14.8 13 14.8 14.3 16 M12 19.2 v0.01",
            false,
        ),
    };
    IconSpec { path, filled }
}

type IconShapeKey = (u8, u8, [u32; 4]);
type IconShapeCache = RefCell<HashMap<IconShapeKey, Shape>>;

thread_local! {
    /// Parsed and stroked icon geometry, keyed by icon kind, stroke-width bucket and RGBA bits.
    /// `Shape::stroke_svg`/`fill_svg` parse and tessellate the SVG path on every call, and a view
    /// rebuild asks for dozens of icons; keeping the finished `Shape` makes each repeat a clone.
    static ICON_SHAPES: IconShapeCache = RefCell::new(HashMap::new());
}

fn stroke_width(size: f32) -> (u8, f32) {
    if size >= 18.0 {
        (0, 1.7)
    } else if size >= 14.0 {
        (1, 1.55)
    } else {
        (2, 1.45)
    }
}

fn cached_shape(kind: Icon, color: Color, bucket: u8, width: f32) -> Shape {
    let key = (
        kind as u8,
        bucket,
        [
            color.r.to_bits(),
            color.g.to_bits(),
            color.b.to_bits(),
            color.a.to_bits(),
        ],
    );
    if let Some(shape) = ICON_SHAPES.with(|cache| cache.borrow().get(&key).cloned()) {
        return shape;
    }
    let spec = spec(kind);
    let shape = if spec.filled {
        Shape::new().view_box(24.0, 24.0).fill_svg(spec.path, color)
    } else {
        Shape::new()
            .view_box(24.0, 24.0)
            .stroke_svg(spec.path, width, LineCap::Round, color)
    };
    ICON_SHAPES.with(|cache| {
        cache.borrow_mut().insert(key, shape.clone());
    });
    shape
}

/// Paint `kind` at `size` points in `color`.
#[must_use]
pub fn icon(kind: Icon, color: Color, size: f32) -> El {
    let (bucket, width) = stroke_width(size);
    let shape = cached_shape(kind, color, bucket, width);
    canvas(shape).size(size, size).a11y_hidden()
}

// ---------------------------------------------------------------------------------------------
// RustyTerm brand mark
// ---------------------------------------------------------------------------------------------

/// Brand navy `#003473`: the loop of the mark on light surfaces (see `branding/logo-mark.svg`).
/// The app's own mark sites (brand-navy sidebar, onboarding/unlock navy field) use the navy
/// variant below; the light-surface pair stays available for light artwork (brand docs/About).
#[allow(dead_code)]
#[must_use]
pub fn brand_navy() -> Color {
    Color::srgb_u8(0x00, 0x34, 0x73)
}

/// Electric azure `#0061FF`: the cursor bar of the mark on light surfaces (never on navy: 2.4:1).
#[allow(dead_code)]
#[must_use]
pub fn brand_azure() -> Color {
    Color::srgb_u8(0x00, 0x61, 0xFF)
}

/// Bright azure `#5AA2FF`: the cursor bar of the mark on navy surfaces
/// (see `branding/logo-mark-dark.svg`).
#[must_use]
pub fn brand_azure_bright() -> Color {
    Color::srgb_u8(0x5A, 0xA2, 0xFF)
}

/// Closed loop resolving into the tangent prompt point, 64-unit brand grid
/// (`branding/logo-mark.svg`, loop path with its rounded join).
const MARK_LOOP: &str = "M 56.39 27.75 L 40.3 13.26 A 19.5 19.5 0 1 0 40.3 42.24 Z";

/// Cursor bar waiting under the prompt point, 64-unit brand grid.
const MARK_CURSOR: &str = "M 41.5 55.75 H 55.75";

/// The RustyTerm symbol: one closed loop that resolves into a terminal prompt point, with a
/// rounded cursor bar beneath it — "the prompt that connects" (`branding/brand-guide.md` §3).
///
/// `loop_color` paints the loop and its chevron, `accent` paints the cursor bar, and `size` is
/// the side of the square 64-unit brand grid in points (the mark itself fills ~89% of it).
/// Every mark site in the app sits on navy (the always-navy sidebar and the onboarding/unlock
/// field), so pass `Color::WHITE` with [`brand_azure_bright`]; on light surfaces pass
/// [`brand_navy`] with [`brand_azure`]. Widths stay in points, so the 8.5-unit stroke scales
/// with `size` exactly like the SVG.
#[must_use]
pub fn brand_mark(loop_color: Color, accent: Color, size: f32) -> El {
    let stroke = 8.5 * size / 64.0;
    let shape = Shape::new()
        .view_box(64.0, 64.0)
        .stroke_svg(MARK_LOOP, stroke, LineCap::Round, loop_color)
        .stroke_svg(MARK_CURSOR, stroke, LineCap::Round, accent);
    canvas(shape).size(size, size).a11y_hidden()
}
