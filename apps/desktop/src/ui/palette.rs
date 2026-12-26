//! Command palette / quick connect (Ctrl K).
//!
//! One search field drives hosts, snippets, actions and `user@host[:port]` quick-connect rows.
//! Keyboard focus stays in the field; Up/Down/Enter are captured in the preview phase, the
//! highlighted row is exposed as the listbox's active descendant, and Enter either runs an action,
//! opens a host, or starts a one-off session.

use rune::{
    Color, El, Key, KeyEvent, ScrollSpec, TextStyle, Tx, col, el, memo, row, text, text_input,
};

use crate::icons::{Icon, icon};
use crate::state::{AppState, PaletteItem, PaletteKind};
use crate::theme::{Palette, metrics::*, ts};
use crate::ui::{IconBtnKind, LayerAlign, icon_btn_sz, kbd, overlay_layer};

fn item_for(t: &Palette, item: &PaletteItem, i: usize, selected: bool) -> El {
    let (type_label, is_connect) = match &item.kind {
        PaletteKind::QuickConnect { .. } => ("Connect once", true),
        PaletteKind::Host(_) => ("Host", false),
        PaletteKind::Snippet(_) => ("Snippet", false),
        PaletteKind::Action(_) => ("Action", false),
    };
    let icon_bg = if selected { t.panel } else { t.raised };
    let icon_color = if selected { t.accent_text } else { t.muted };

    let mut right = row().items_center().gap(6.0);
    if is_connect {
        right = right.child(kbd(t, "Enter"));
    } else {
        right = right.child(text(type_label).font(ts::SMALL).color(if selected {
            t.accent_text
        } else {
            t.muted
        }));
    }

    row()
        .role("option")
        .label(format!("{} — {}", item.title, item.detail))
        .a11y_selected(selected)
        .cursor(rune::Cursor::Pointer)
        .w_full()
        .min_h(46.0)
        .items_center()
        .gap(10.0)
        .px(9.0)
        .py(6.0)
        .radius(R_SM)
        .fill(if selected {
            t.accent_soft
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(if selected {
            t.accent.alpha(0.18)
        } else {
            t.hover
        })
        .press_fill(t.press)
        .border(
            1.0,
            if selected {
                t.accent_line
            } else {
                Color::TRANSPARENT
            },
        )
        .motion(rune::tok::motion::SNAPPY)
        .on_press(move |s: &mut AppState, tx: &mut Tx| s.palette_run(i, tx))
        .child(
            el().size(30.0, 30.0)
                .radius(R_SM)
                .fill(icon_bg)
                .border(1.0, t.hairline_soft)
                .center()
                .child(icon(item.icon, icon_color, 16.0)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(item.title.clone())
                        .font(ts::BODY_MEDIUM)
                        .color(t.text)
                        .truncate(),
                )
                .child(
                    text(item.detail.clone())
                        .font(ts::SMALL)
                        .color(t.muted)
                        .truncate(),
                ),
        )
        .child(right)
}

pub fn palette_overlay(s: &AppState, t: &Palette) -> El {
    let results = s.palette_results();
    let selected = s.palette.selected.min(results.len().saturating_sub(1));
    let query = s.palette.query.text.trim().to_owned();

    let search_style = TextStyle::new(14.5, 400.0).lh(20.0);
    let has_query = !s.palette.query.text.is_empty();
    let field = text_input(&s.palette.query, search_style)
        .key("palette-input")
        .label("Search hosts, snippets, actions, or type user@host")
        .color(t.text)
        .fill(Color::TRANSPARENT)
        .w_full()
        .h(34.0)
        .single_line()
        .align_y(rune::Align::Center)
        .autofocus()
        .on_edit(|s: &mut AppState| &mut s.palette.query)
        .on_input_change(|s: &mut AppState, _| s.palette_changed());
    // The placeholder is drawn beside the field instead of inside it so the autofocus caret
    // never overlaps its first glyph.
    let field_box = el()
        .key("palette-field")
        .grow(1.0)
        .min_w(0.0)
        .h(34.0)
        .items_center()
        .child(field)
        .children((!has_query).then(|| {
            text("Search hosts, snippets, actions — or type user@host")
                .absolute(7.0, 7.0)
                .font(search_style)
                .color(t.faint)
                .a11y_hidden()
        }));

    let search_row = row()
        .key("palette-search")
        .w_full()
        .h(54.0)
        .min_h(54.0)
        .items_center()
        .gap(10.0)
        .pl(16.0)
        .pr(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
        .child(icon(Icon::Search, t.muted, 18.0))
        .child(field_box)
        .child(
            icon_btn_sz(
                t,
                "palette-clear",
                Icon::X,
                "Clear search",
                IconBtnKind::Ghost,
                26.0,
                13.0,
            )
            .on_press(|s: &mut AppState| {
                s.palette.query.replace_text("");
                s.palette.selected = 0;
            }),
        )
        .child(kbd(t, "Esc"));

    let mut list = col().key("palette-list").w_full().gap(1.0).padding(6.0);
    if results.is_empty() {
        list = list.child(
            col()
                .key("palette-empty")
                .w_full()
                .items_center()
                .justify_center()
                .gap(6.0)
                .py(34.0)
                .px(24.0)
                .child(
                    el().size(40.0, 40.0)
                        .radius(R_MD)
                        .fill(t.raised)
                        .border(1.0, t.hairline)
                        .center()
                        .child(icon(Icon::Search, t.muted, 19.0)),
                )
                .child(
                    text(format!("No matches for “{query}”"))
                        .font(ts::BODY_MEDIUM)
                        .color(t.text_soft),
                )
                .child(
                    text("Try a host label, a snippet name, or type user@host to connect once.")
                        .font(ts::SMALL)
                        .color(t.muted)
                        .align(rune::Align::Center)
                        .wrap()
                        .max_w(360.0),
                ),
        );
    } else {
        for (i, item) in results.iter().enumerate() {
            let selected_row = i == selected;
            // Reuse unchanged rows when only the highlighted index or footer changes; every input
            // the row paints (or its press handler captures) is in the version.
            let kind = match &item.kind {
                PaletteKind::QuickConnect { .. } => 0u8,
                PaletteKind::Host(_) => 1,
                PaletteKind::Snippet(_) => 2,
                PaletteKind::Action(_) => 3,
            };
            let version = (
                selected_row,
                kind,
                item.icon as u8,
                item.hint,
                item.title.as_str(),
                item.detail.as_str(),
                t.dark,
            );
            // The memo key is the row's own `pal-item-{i}` key (the builder omits it), so keys,
            // active-descendant references and accessibility paths are identical to an
            // unmemoised row.
            list = list.child(memo(format!("pal-item-{i}"), version, || {
                item_for(t, item, i, selected_row)
            }));
        }
    }

    let viewport = col()
        .key("palette-results")
        .role("listbox")
        .label("Palette results")
        .active_descendant(format!("pal-item-{selected}"))
        .w_full()
        .max_h(386.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(list);

    let footer = row()
        .key("palette-footer")
        .w_full()
        .h(36.0)
        .min_h(36.0)
        .items_center()
        .justify_between()
        .gap(10.0)
        .px(14.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
        .child(
            text(format!(
                "{} result{}",
                results.len(),
                if results.len() == 1 { "" } else { "s" }
            ))
            .font(ts::SMALL)
            .color(t.muted),
        )
        .child(
            row()
                .items_center()
                .gap(12.0)
                .child(
                    row()
                        .items_center()
                        .gap(5.0)
                        .child(kbd(t, "↑↓"))
                        .child(text("Move").font(ts::SMALL).color(t.muted)),
                )
                .child(
                    row()
                        .items_center()
                        .gap(5.0)
                        .child(kbd(t, "Enter"))
                        .child(text("Run").font(ts::SMALL).color(t.muted)),
                )
                .child(
                    row()
                        .items_center()
                        .gap(5.0)
                        .child(kbd(t, "Esc"))
                        .child(text("Close").font(ts::SMALL).color(t.muted)),
                ),
        );

    let panel = col()
        .key("palette-panel")
        .role("dialog")
        .label("Command palette")
        .w(640.0)
        .max_w_full()
        .max_h_full()
        .fill(t.panel)
        .radius(R_LG)
        .border(1.0, t.overlay_border)
        .shadow(24.0, 64.0, t.shadow)
        .shadow(2.0, 8.0, t.shadow_soft)
        .modal_tx(true, AppState::close_overlay)
        .on_escape(AppState::close_overlay)
        .focus_return(s.overlay_return.clone())
        .on_key_preview(|s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| -> bool {
            match &ev.key {
                Key::Down => {
                    s.palette_move(1, tx);
                    true
                }
                Key::Up => {
                    s.palette_move(-1, tx);
                    true
                }
                Key::Enter => {
                    let idx = s.palette.selected;
                    s.palette_run(idx, tx);
                    true
                }
                Key::Tab => true,
                _ => false,
            }
        })
        .child(search_row)
        .child(viewport)
        .child(footer);

    overlay_layer("overlay-layer-palette", t, LayerAlign::Top, panel)
}
