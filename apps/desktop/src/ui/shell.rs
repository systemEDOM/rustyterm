//! Workspace shell: sidebar, tab strip, terminal area (single + split), SFTP host, status bar
//! and the toast stack. The terminal itself is rendered by `ui::terminal_view`.

use std::hash::{Hash, Hasher};

use rune::tok::motion;
use rune::{Align, Color, Cursor, El, ScrollSpec, Tx, col, el, memo, row, text};

use crate::icons::{Icon, brand_azure_bright, brand_mark, icon};
use crate::live_dnd::{self, DropHover};
use crate::live_updater::{
    UpdatePhase, restart_blocked_reason, restart_confirm_message, strip_visible,
};
use crate::model::host_target;
use crate::state::{AppMode, AppState, Overlay, SidebarFilter, ToastKind};
use crate::terminal::{ConnStatus, Tab};
use crate::theme::{Palette, metrics::*, ts};
use crate::ui::terminal_view::terminal_surface;
use crate::ui::{
    BtnKind, IconBtnKind, LayerAlign, btn, btn_icon, btn_sm, btn_sm_icon, btn_sm_off_icon, chip,
    dialog_surface, dot, icon_btn, icon_btn_sz, kbd, overlay_layer,
};
use rustyterm_core::Host;

// ---------------------------------------------------------------------------------------------
// Workspace root
// ---------------------------------------------------------------------------------------------

pub fn workspace_view(s: &AppState, t: &Palette, width: f32) -> El {
    let files_side_by_side = s.files_dock_side_by_side(width);
    let main_content = if files_side_by_side {
        // Terminal region (single pane or terminal split) beside the docked Files panel.
        let dock_w = (width * 0.42).clamp(480.0, 600.0).round();
        row()
            .key("workspace-split")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .items_stretch()
            .child(
                col()
                    .key("terminal-region")
                    .grow(1.0)
                    .min_w(0.0)
                    .h_full()
                    .min_h(0.0)
                    .child(terminal_area(s, t)),
            )
            .child(el().w(1.0).h_full().fill(t.hairline))
            .child(crate::ui::sftp::files_dock_view(s, t, dock_w))
    } else if s.files_panel_open() {
        // The full-window Files view, or the dock's full-window fallback on narrow workspaces.
        crate::ui::sftp::sftp_view(s, t)
    } else {
        terminal_area(s, t)
    };
    let main = col()
        .key("main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .fill(t.bg)
        .child(tab_strip(s, t))
        .child(main_content);

    let body = row()
        .key("workspace-body")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .children((!s.sidebar_collapsed).then(|| sidebar(s, t)))
        .child(main);

    col()
        .key("workspace")
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(t.bg)
        .child(body)
        .children(update_strip(s, t))
        .child(status_bar(s, t))
}

// ---------------------------------------------------------------------------------------------
// Sidebar
// ---------------------------------------------------------------------------------------------

fn sidebar(s: &AppState, t: &Palette) -> El {
    // The rail is brand navy in every theme; only its subtree gets the sidebar palette.
    let t = &t.sidebar();
    col()
        .key("sidebar")
        .role("complementary")
        .label("Hosts and tools")
        .w(SIDEBAR_W)
        .h_full()
        .min_h(0.0)
        .fill(t.panel)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.hairline)
        .child(sidebar_header(s, t))
        .child(sidebar_search(t))
        .child(sidebar_hosts_header(s, t))
        .children((!s.data.hosts.is_empty()).then(|| sidebar_filters(s, t)))
        .child(sidebar_host_list(s, t))
        .child(sidebar_tools(s, t))
}

fn sidebar_header(_s: &AppState, t: &Palette) -> El {
    // Brand navy in both themes: white loop + bright azure cursor (never #0061FF on navy).
    let mark = brand_mark(Color::WHITE, brand_azure_bright(), 28.0);
    row()
        .key("sidebar-header")
        .w_full()
        .h(54.0)
        .min_h(54.0)
        .items_center()
        .gap(8.0)
        .pl(14.0)
        .pr(8.0)
        .child(mark)
        .child(
            // Wordmark + credit share a baseline; the credit is smaller and quieter (muted ice).
            row()
                .key("sidebar-brand")
                .items_baseline()
                .gap(5.0)
                .child(text("RustyTerm").font(ts::BRAND).color(t.text))
                .child(
                    text("by OmSoft")
                        .key("sidebar-by-omsoft")
                        .font(ts::LABEL)
                        .color(t.muted),
                ),
        )
        .child(el().grow(1.0))
        .child(
            icon_btn(
                t,
                "collapse-sidebar",
                Icon::PanelLeft,
                "Collapse sidebar",
                IconBtnKind::Ghost,
            )
            .on_press(|s: &mut AppState| s.sidebar_collapsed = true),
        )
}

fn sidebar_search(t: &Palette) -> El {
    el().key("search-trigger")
        .role("button")
        .label("Search hosts, snippets and commands")
        .help("Search hosts, snippets and commands (Ctrl K)")
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(36.0)
        .mx(14.0)
        .mb(10.0)
        .px(10.0)
        .items_center()
        .gap(8.0)
        .radius(R_SM)
        .fill(t.input_bg)
        .hover_fill(t.raised)
        .press_fill(t.press)
        .border(1.0, t.hairline)
        .focus_ring(2.0, 2.0, t.focus)
        .motion(motion::SNAPPY)
        .on_press(|s: &mut AppState| s.open_palette("search-trigger"))
        .child(icon(Icon::Search, t.muted, 15.0))
        .child(
            text("Search or connect…")
                .font(ts::BODY)
                .color(t.faint)
                .grow(1.0)
                .truncate()
                .a11y_hidden(),
        )
        .child(kbd(t, "Ctrl K"))
}

fn sidebar_hosts_header(s: &AppState, t: &Palette) -> El {
    let label = text(format!("Hosts · {}", s.data.hosts.len()))
        .font(ts::LABEL)
        .color(t.muted);
    let mut header = row()
        .w_full()
        .items_center()
        .justify_between()
        .pl(14.0)
        .pr(10.0)
        .pb(8.0)
        .child(label);
    if !s.data.hosts.is_empty() {
        // With no hosts, the empty state below carries the single "Add host" call to action.
        header = header.child(
            btn_sm_icon(t, "new-host", "New host", Icon::Plus, BtnKind::Primary)
                .on_press(|s: &mut AppState| s.open_host_editor(None, "new-host")),
        );
    }
    header
}

fn sidebar_filters(s: &AppState, t: &Palette) -> El {
    let mut chips = row().w_full().flex_wrap().gap(6.0).px(14.0).pb(10.0);
    chips = chips.child(
        chip(
            t,
            "filter-all",
            "All",
            s.sidebar_filter == SidebarFilter::All,
        )
        .on_press(|s: &mut AppState| {
            s.sidebar_filter = SidebarFilter::All;
        }),
    );
    chips = chips.child(
        chip(
            t,
            "filter-favorites",
            "Favorites",
            s.sidebar_filter == SidebarFilter::Favorites,
        )
        .on_press(|s: &mut AppState| {
            s.sidebar_filter = SidebarFilter::Favorites;
        }),
    );
    for (i, group) in s.data.groups.iter().enumerate() {
        let id = group.id;
        let selected = s.sidebar_filter == SidebarFilter::Group(id);
        chips = chips.child(
            chip(t, &format!("filter-group-{i}"), &group.name, selected).on_press(
                move |s: &mut AppState| {
                    s.sidebar_filter = SidebarFilter::Group(id);
                },
            ),
        );
    }
    chips
}

fn sidebar_section_header(t: &Palette, name: &str, count: usize) -> El {
    row()
        .w_full()
        .items_center()
        .justify_between()
        .px(10.0)
        .pt(10.0)
        .pb(4.0)
        .child(text(name.to_owned()).font(ts::SMALL_MEDIUM).color(t.muted))
        .child(text(count.to_string()).font(ts::MONO_MICRO).color(t.faint))
}

fn sidebar_filter_empty(t: &Palette) -> El {
    col()
        .key("sidebar-filter-empty")
        .w_full()
        .items_center()
        .gap(8.0)
        .pt(26.0)
        .px(12.0)
        .child(
            text("Nothing here yet")
                .font(ts::BODY_MEDIUM)
                .color(t.text_soft),
        )
        .child(
            text("No hosts match this filter.")
                .font(ts::SMALL)
                .color(t.muted),
        )
        .child(
            btn_sm(t, "filter-reset", "Show all hosts", BtnKind::Subtle).on_press(
                |s: &mut AppState| {
                    s.sidebar_filter = SidebarFilter::All;
                },
            ),
        )
}

fn sidebar_empty_hosts(t: &Palette) -> El {
    col()
        .key("sidebar-hosts-empty")
        .w_full()
        .items_center()
        .gap(8.0)
        .pt(28.0)
        .px(14.0)
        .child(
            el().size(44.0, 44.0)
                .radius(R_LG)
                .fill(t.raised)
                .border(1.0, t.hairline)
                .center()
                .child(icon(Icon::Server, t.muted, 22.0)),
        )
        .child(
            text("No hosts yet")
                .font(ts::BODY_MEDIUM)
                .color(t.text_soft),
        )
        .child(
            text("Add a host, or import an export to fill your sidebar.")
                .font(ts::SMALL)
                .color(t.muted)
                .align(Align::Center)
                .wrap(),
        )
        .child(el().h(2.0))
        .child(
            btn_sm_icon(
                t,
                "sidebar-add-first",
                "Add host",
                Icon::Plus,
                BtnKind::Primary,
            )
            .on_press(|s: &mut AppState| {
                s.open_host_editor(None, "new-host");
            }),
        )
}

fn sidebar_host_list(s: &AppState, t: &Palette) -> El {
    let viewport = col()
        .key("host-list")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if s.data.hosts.is_empty() {
        return viewport.child(sidebar_empty_hosts(t));
    }
    let matches = |h: &Host| -> bool {
        match s.sidebar_filter {
            SidebarFilter::All => true,
            SidebarFilter::Favorites => h.favorite,
            SidebarFilter::Group(id) => h.group_id == Some(id),
        }
    };

    let mut list = col().key("host-sections").w_full().gap(2.0);
    let mut shown = 0usize;
    for group in &s.data.groups {
        let hosts: Vec<&Host> = s
            .data
            .hosts
            .iter()
            .filter(|h| h.group_id == Some(group.id) && matches(h))
            .collect();
        if hosts.is_empty() {
            continue;
        }
        shown += hosts.len();
        list = list.child(sidebar_section_header(t, &group.name, hosts.len()));
        for h in hosts {
            list = list.child(host_row(s, t, h));
        }
    }
    let ungrouped: Vec<&Host> = s
        .data
        .hosts
        .iter()
        .filter(|h| h.group_id.is_none() && matches(h))
        .collect();
    if !ungrouped.is_empty() {
        shown += ungrouped.len();
        list = list.child(sidebar_section_header(t, "Ungrouped", ungrouped.len()));
        for h in ungrouped {
            list = list.child(host_row(s, t, h));
        }
    }
    if shown == 0 {
        return viewport.child(sidebar_filter_empty(t));
    }
    viewport.padding(8.0).child(list)
}

fn host_row(s: &AppState, t: &Palette, host: &Host) -> El {
    let id = host.id;
    let label = host.label.clone();
    let (open, connected, connecting) = s.host_status(id);
    let focused_here = s
        .focused_tab()
        .and_then(|tid| s.tab(tid))
        .and_then(|tb| tb.profile.host_id)
        == Some(id);
    let target = host_target(&host.hostname, host.port, &host.username);
    let favorite = host.favorite;
    let status_word = if connected {
        "Connected"
    } else if connecting {
        "Connecting"
    } else {
        "Offline"
    };
    // Everything the row paints or captures is hashed here: identity/label/target, connection
    // state, focus highlight, favorite star and the resolved theme. The memo id is the row's own
    // element key, so keys, focus and accessibility paths are unchanged.
    let version = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        id.hash(&mut h);
        label.hash(&mut h);
        target.hash(&mut h);
        status_word.hash(&mut h);
        (open, connected, connecting, focused_here, favorite, t.dark).hash(&mut h);
        h.finish()
    };
    let row_key = format!("host-row-{label}");
    let palette = *t;
    memo(row_key, version, move || {
        let t = &palette;
        let row_key_handler = format!("host-row-{label}");
        let fav_key = format!("fav-{label}");
        let fav_label = if favorite {
            format!("Remove {label} from favorites")
        } else {
            format!("Add {label} to favorites")
        };
        let edit_key = format!("edit-{label}");
        let edit_label = format!("Edit {label}");
        let edit_key_handler = edit_key.clone();
        let tick_key = format!("tick-{label}");

        let dot_el = if connected {
            dot(t.success, 8.0)
        } else if connecting {
            dot(t.accent, 8.0)
        } else {
            el().size(8.0, 8.0).radius(4.0).border(1.5, t.faint)
        };

        let star = icon_btn_sz(
            t,
            &fav_key,
            if favorite { Icon::StarFill } else { Icon::Star },
            &fav_label,
            if favorite {
                IconBtnKind::Accent
            } else {
                IconBtnKind::Ghost
            },
            26.0,
            15.0,
        )
        .on_press(move |s: &mut AppState| s.toggle_sidebar_favorite(id));

        let edit = icon_btn_sz(
            t,
            &edit_key,
            Icon::Pencil,
            &edit_label,
            IconBtnKind::Ghost,
            26.0,
            13.0,
        )
        .on_press(move |s: &mut AppState| s.open_host_editor(Some(id), &edit_key_handler));

        let fill = if focused_here {
            t.accent_soft
        } else if open {
            t.raised
        } else {
            Color::TRANSPARENT
        };
        // 0.18 keeps sky text/icons at ≥ 4.5:1 on the selected wash over brand navy.
        let hover = if focused_here {
            t.accent.alpha(0.18)
        } else {
            t.hover
        };

        row()
            .role("button")
            .label(format!("{label}, {target}, {status_word}"))
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w_full()
            .h(ROW_H)
            .items_center()
            .gap(8.0)
            .pl(6.0)
            .pr(4.0)
            .radius(R_MD)
            .fill(fill)
            .hover_fill(hover)
            .press_fill(t.press)
            .border(
                1.0,
                if focused_here {
                    t.accent_line
                } else {
                    Color::TRANSPARENT
                },
            )
            .focus_ring(2.0, 1.0, t.focus)
            .motion(motion::SNAPPY)
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                s.open_host_click(id, &row_key_handler, tx)
            })
            .child(el().size(12.0, 12.0).center().child(dot_el))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(text(label).font(ts::BODY_MEDIUM).color(t.text).truncate())
                    .child(text(target).font(ts::MONO_MICRO).color(t.muted).truncate()),
            )
            .child(star)
            .child(edit)
            // Signal tick: 2 pt bright-azure bar on the selected row (brand "prompt" mark).
            // Last child so the existing children keep their tree paths; pinned at the left edge.
            .children(focused_here.then(|| {
                el().key(tick_key)
                    .pin(Some(0.0), Some(9.0), None, Some(9.0))
                    .w(2.0)
                    .radius(1.0)
                    .fill(t.accent)
                    .a11y_hidden()
            }))
    })
}

fn sidebar_tools(s: &AppState, t: &Palette) -> El {
    let tool = |key: &'static str, active: bool, ic: Icon, label: &'static str| -> El {
        icon_btn(
            t,
            key,
            ic,
            label,
            if active {
                IconBtnKind::Active
            } else {
                IconBtnKind::Ghost
            },
        )
    };
    let active = s.overlay;
    row()
        .key("sidebar-tools")
        .w_full()
        .items_center()
        .justify_between()
        .px(10.0)
        .py(7.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline)
        .child(
            tool(
                "tool-keys",
                active == Overlay::Keychain,
                Icon::Key,
                "Keychain",
            )
            .on_press(|s: &mut AppState| s.open_keychain("tool-keys")),
        )
        .child(
            tool(
                "tool-known-hosts",
                active == Overlay::KnownHosts,
                Icon::ShieldCheck,
                "Known hosts",
            )
            .on_press(|s: &mut AppState| s.open_known_hosts("tool-known-hosts")),
        )
        .child(
            tool(
                "tool-snippets",
                active == Overlay::Snippets,
                Icon::Snippets,
                "Snippets",
            )
            .on_press(|s: &mut AppState| s.open_snippets(None, "tool-snippets")),
        )
        .child(
            tool(
                "tool-forwards",
                active == Overlay::Forwarding,
                Icon::Forward,
                "Port forwarding",
            )
            .on_press(|s: &mut AppState| s.open_forwarding("tool-forwards")),
        )
        .child(
            tool(
                "tool-transfer",
                active == Overlay::ImportExport,
                Icon::Transfer,
                "Import and export",
            )
            .on_press(|s: &mut AppState| {
                s.open_import_export(crate::state::IeTab::Export, "tool-transfer")
            }),
        )
        .child(
            tool(
                "tool-settings",
                active == Overlay::Settings,
                Icon::Sliders,
                "Settings",
            )
            .on_press(|s: &mut AppState| s.open_settings("tool-settings")),
        )
}

// ---------------------------------------------------------------------------------------------
// Tab strip
// ---------------------------------------------------------------------------------------------

fn tab_strip(s: &AppState, t: &Palette) -> El {
    let mut tabs = row()
        .key("tabs")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .items_center()
        .gap(4.0)
        .pl(if s.sidebar_collapsed { 4.0 } else { 8.0 })
        .pr(4.0)
        .scroll_x();
    if s.tabs.is_empty() {
        tabs = tabs.child(
            text("No open sessions")
                .font(ts::SMALL)
                .color(t.muted)
                .a11y_hidden(),
        );
    } else {
        for tab in &s.tabs {
            tabs = tabs.child(tab_chip(s, t, tab));
        }
    }

    let plus = icon_btn(
        t,
        "new-tab",
        Icon::Plus,
        "Open quick connect",
        IconBtnKind::Ghost,
    )
    .on_press(|s: &mut AppState| {
        let rk = s.focus_return_key();
        s.open_palette(rk);
    });

    let has_tabs = !s.tabs.is_empty();
    // Files toggles the Files panel (dock on wide workspaces, full-window on narrow ones).
    let files = if s.files_panel_open() {
        btn_sm_icon(t, "open-sftp", "Files", Icon::Folder, BtnKind::Active)
            .on_press(|s: &mut AppState, tx: &mut Tx| s.toggle_files_panel(tx))
    } else if has_tabs {
        btn_sm_icon(t, "open-sftp", "Files", Icon::Folder, BtnKind::Subtle)
            .on_press(|s: &mut AppState, tx: &mut Tx| s.toggle_files_panel(tx))
    } else {
        btn_sm_off_icon(t, "open-sftp", "Files", Icon::Folder, BtnKind::Subtle)
    };
    // Split opens the Split menu ("Split terminal" / "Dock Files"); it reads as active while
    // either split is on.
    let split_active = s.split_tab.is_some() || s.files_dock;
    let split = if split_active {
        btn_sm_icon(
            t,
            "toggle-split",
            "Split",
            Icon::PanelRight,
            BtnKind::Active,
        )
    } else if has_tabs {
        btn_sm_icon(
            t,
            "toggle-split",
            "Split",
            Icon::PanelRight,
            BtnKind::Subtle,
        )
    } else {
        btn_sm_off_icon(
            t,
            "toggle-split",
            "Split",
            Icon::PanelRight,
            BtnKind::Subtle,
        )
    };
    let split = if has_tabs {
        let split = split.on_press(|s: &mut AppState| s.open_split_menu("toggle-split"));
        if s.overlay == Overlay::SplitMenu {
            split.expanded(true).has_popup(rune::HasPopup::Menu)
        } else {
            split
        }
    } else {
        split
    };

    row()
        .key("tab-strip")
        .w_full()
        .h(TAB_STRIP_H)
        .min_h(TAB_STRIP_H)
        .items_center()
        .fill(t.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline)
        .children(s.sidebar_collapsed.then(|| {
            row().pl(8.0).pr(2.0).child(
                icon_btn(
                    t,
                    "expand-sidebar",
                    Icon::PanelLeft,
                    "Show sidebar",
                    IconBtnKind::Ghost,
                )
                .on_press(|s: &mut AppState| s.sidebar_collapsed = false),
            )
        }))
        .child(tabs)
        .child(
            row()
                .items_center()
                .gap(4.0)
                .pl(6.0)
                .pr(10.0)
                .child(plus)
                .child(el().w(1.0).h(18.0).fill(t.hairline_soft).mx(2.0))
                .child(files)
                .child(split),
        )
}

fn tab_chip(s: &AppState, t: &Palette, tab: &Tab) -> El {
    let id = tab.id;
    let is_primary = s.active_tab == Some(id);
    let is_split = s.split_tab == Some(id);
    let split_open = s.split_tab.is_some();
    let active = (is_primary && !is_split && (!split_open || s.focus_pane == 0))
        || (is_split && split_open && s.focus_pane == 1);
    let label = tab.profile.label.clone();
    let status = tab.status;
    let status_word = match status {
        ConnStatus::Connected => "connected",
        ConnStatus::Connecting => "connecting",
        ConnStatus::WaitingHostKey => "checking host key",
        ConnStatus::Disconnected => "disconnected",
        ConnStatus::Failed => "connection failed",
    };
    // The chip's pixels and handlers depend on the tab identity/label/status, whether it is
    // active or the split secondary, whether a split is open, and the resolved theme.
    let version = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        id.hash(&mut h);
        label.hash(&mut h);
        status_word.hash(&mut h);
        (active, is_split, split_open, t.dark).hash(&mut h);
        h.finish()
    };
    let palette = *t;
    memo(format!("tab-wrap-{id}"), version, move || {
        let t = &palette;
        let (status_color, _) = match status {
            ConnStatus::Connected => (t.success, "connected"),
            ConnStatus::Connecting => (t.accent, "connecting"),
            ConnStatus::WaitingHostKey => (t.accent, "checking host key"),
            ConnStatus::Disconnected => (t.muted, "disconnected"),
            ConnStatus::Failed => (t.danger, "connection failed"),
        };
        let meta = format!("switch to {label} ({status_word})");
        let press = row()
            .key(format!("tab-{id}"))
            .role("tab")
            .label(meta)
            .a11y_selected(active)
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .h(26.0)
            .items_center()
            .gap(7.0)
            .pl(9.0)
            .pr(if is_split && split_open { 6.0 } else { 8.0 })
            .radius(R_XS)
            .focus_ring(2.0, 1.0, t.focus)
            .on_press(move |s: &mut AppState, tx: &mut Tx| s.click_tab(id, tx))
            .child(dot(status_color, 7.0))
            .child(
                text(label.clone())
                    .font(if active { ts::BODY_MEDIUM } else { ts::BODY })
                    .color(if active { t.text } else { t.muted })
                    .truncate()
                    .max_w(150.0),
            )
            .children(
                (is_split && split_open).then(|| icon(Icon::PanelRight, t.accent_text, 12.0)),
            );

        let close = icon_btn_sz(
            t,
            &format!("tab-close-{id}"),
            Icon::X,
            &format!("Close {label}"),
            IconBtnKind::Ghost,
            24.0,
            12.0,
        )
        .on_press(move |s: &mut AppState, tx: &mut Tx| s.close_tab(id, tx));

        row()
            .w_fit()
            .h(34.0)
            .items_center()
            .radius(R_SM)
            .fill(if active { t.panel } else { Color::TRANSPARENT })
            .hover_fill(if active { t.panel } else { t.hover })
            .border_sides([0.0, 0.0, if active { 2.0 } else { 0.0 }, 0.0], t.accent)
            .motion(motion::SNAPPY)
            .child(press)
            .child(close)
    })
}

// ---------------------------------------------------------------------------------------------
// Terminal area and empty states
// ---------------------------------------------------------------------------------------------

fn terminal_area(s: &AppState, t: &Palette) -> El {
    if s.tabs.is_empty() {
        return if s.data.hosts.is_empty() {
            empty_hosts_state(t)
        } else {
            empty_session_state(s, t)
        };
    }
    let first = s.active_tab.and_then(|id| s.tab(id));
    let second = s.split_tab.and_then(|id| s.tab(id));
    match (first, second) {
        (Some(a), Some(b)) => row()
            .key("split-view")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .items_stretch()
            .fill(t.term_bg)
            .child(split_pane(s, t, a, s.focus_pane == 0))
            .child(el().w(1.0).h_full().fill(t.term_line))
            .child(split_pane(s, t, b, s.focus_pane == 1)),
        (Some(a), None) => terminal_drop_wrap(
            s,
            a,
            terminal_surface(s, a, t, s.focused_terminal == Some(a.id)),
        ),
        _ => empty_session_state(s, t),
    }
}

/// Wraps a terminal in its file-drop target (live mode only) and draws the hover feedback: a thin
/// azure line along the pane bottom plus a "Drop to insert paths" hint. Demo tabs are returned
/// unchanged (no drop target in demo mode).
fn terminal_drop_wrap(s: &AppState, tab: &Tab, surface: El) -> El {
    let surface = surface.grow(1.0).min_h(0.0);
    if !s.is_live() {
        return surface;
    }
    let id = tab.id;
    let hovered = s.live_ui.drop_hover == DropHover::Terminal(id);
    let mut wrap = col()
        .key(format!("term-wrap-{id}"))
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .w_full()
        .accepts_drag(|s: &AppState, _| live_dnd::drop_gate(s.is_live(), s.mode, s.overlay))
        .on_drop_files(move |s: &mut AppState, paths, tx| s.live_drop_terminal(id, paths, tx))
        .on_drop_hover(move |s: &mut AppState, over, _tx| {
            s.live_drop_hover(DropHover::Terminal(id), over);
        })
        .child(surface);
    if hovered {
        // Pane chrome sits on the dark terminal canvas, so the feedback uses terminal tokens.
        let td = Palette::new(true);
        wrap = wrap
            .child(
                el().key(format!("term-drop-line-{id}"))
                    .pin(Some(0.0), None, Some(0.0), Some(0.0))
                    .h(3.0)
                    .fill(td.accent)
                    .a11y_hidden(),
            )
            .child(
                row()
                    .key(format!("term-drop-hint-{id}"))
                    .pin(None, None, Some(16.0), Some(14.0))
                    .h(28.0)
                    .px(11.0)
                    .items_center()
                    .gap(6.0)
                    .radius(14.0)
                    .fill(td.term_bg_soft)
                    .border(1.0, td.accent_line)
                    .child(icon(Icon::Upload, td.accent, 13.0))
                    .child(
                        text("Drop to insert paths")
                            .font(ts::SMALL_MEDIUM)
                            .color(td.term_white),
                    ),
            );
    }
    wrap
}

fn split_pane(s: &AppState, t: &Palette, tab: &Tab, pane_focused: bool) -> El {
    // Pane chrome sits on the terminal canvas, so it always uses dark terminal tokens.
    let td = Palette::new(true);
    let id = tab.id;
    let label = tab.profile.label.clone();
    let target = tab.profile.target_short();
    let (status_color, status_word) = match tab.status {
        ConnStatus::Connected => (td.success, "Connected"),
        ConnStatus::Connecting => (td.accent, "Connecting"),
        ConnStatus::WaitingHostKey => (td.accent, "Host key"),
        ConnStatus::Disconnected => (td.term_dim, "Disconnected"),
        ConnStatus::Failed => (td.danger, "Failed"),
    };
    let head = row()
        .key(format!("pane-head-{id}"))
        .w_full()
        .h(28.0)
        .min_h(28.0)
        .items_center()
        .gap(7.0)
        .pl(12.0)
        .pr(4.0)
        .fill(td.term_bg_soft)
        .border_sides(
            [0.0, 0.0, if pane_focused { 2.0 } else { 0.0 }, 0.0],
            td.accent,
        )
        .child(dot(status_color, 6.0))
        .child(
            text(label.clone())
                .font(ts::SMALL_MEDIUM)
                .color(td.term_white)
                .truncate()
                .max_w(160.0),
        )
        .child(
            text(target)
                .font(ts::MONO_MICRO)
                .color(td.term_dim)
                .truncate()
                .min_w(0.0),
        )
        .child(el().grow(1.0))
        .child(
            text(status_word)
                .font(ts::MICRO)
                .color(td.term_dim)
                .a11y_hidden(),
        )
        .child(
            icon_btn_sz(
                &td,
                &format!("pane-close-{id}"),
                Icon::X,
                &format!("Close pane {label}"),
                IconBtnKind::Ghost,
                24.0,
                12.0,
            )
            .on_press(move |s: &mut AppState, tx: &mut Tx| s.close_tab(id, tx)),
        );

    col()
        .key(format!("pane-{id}"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .fill(td.term_bg)
        .child(head)
        .child(terminal_drop_wrap(
            s,
            tab,
            terminal_surface(s, tab, t, pane_focused && s.focused_terminal == Some(id)),
        ))
}

fn empty_hosts_state(t: &Palette) -> El {
    col().key("empty-hosts-main")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .center()
        .gap(6.0)
        .px(32.0)
        .fill(t.bg)
        .child(el().size(64.0, 64.0).radius(18.0).fill(t.panel).border(1.0, t.hairline).center().child(icon(Icon::Server, t.accent_text, 28.0)))
        .child(el().h(10.0))
        .child(text("Add your first host").role("heading").level(2).font(ts::H1).color(t.text))
        .child(
            text("No hosts yet. Add one by hand, or import an export from another RustyTerm device. Everything stays in your local vault.")
                .font(ts::BODY)
                .color(t.text_soft)
                .wrap()
                .align(Align::Center)
                .max_w(440.0),
        )
        .child(el().h(10.0))
        .child(
            row().gap(8.0)
                .child(btn_icon(t, "empty-add-host", "Add your first host", Icon::Plus, BtnKind::Primary).on_press(|s: &mut AppState| {
                    s.open_host_editor(None, "empty-add-host");
                }))
                .child(btn_icon(t, "empty-import", "Import an export", Icon::Transfer, BtnKind::Secondary).on_press(|s: &mut AppState| {
                    s.open_import_export(crate::state::IeTab::Import, "empty-import");
                })),
        )
        .child(
            row().gap(7.0).items_center().mt(6.0)
                .child(kbd(t, "Ctrl Shift N"))
                .child(text("creates a host from anywhere").font(ts::SMALL).color(t.muted)),
        )
}

fn empty_session_state(s: &AppState, t: &Palette) -> El {
    let favs: Vec<&Host> = s.data.hosts.iter().filter(|h| h.favorite).take(4).collect();
    let mut box_col = col().key("empty-session")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .center()
        .gap(6.0)
        .px(32.0)
        .fill(t.bg)
        .child(el().size(64.0, 64.0).radius(18.0).fill(t.panel).border(1.0, t.hairline).center().child(icon(Icon::Terminal, t.accent_text, 28.0)))
        .child(el().h(10.0))
        .child(text("No open session").role("heading").level(2).font(ts::H1).color(t.text))
        .child(
            text("Choose a host from the sidebar, or search with Ctrl K. Sessions open in tabs and keep running while you switch.")
                .font(ts::BODY)
                .color(t.text_soft)
                .wrap()
                .align(Align::Center)
                .max_w(440.0),
        )
        .child(el().h(10.0))
        .child(
            row().gap(8.0)
                .child(btn_icon(t, "empty-quick-connect", "Quick connect", Icon::Bolt, BtnKind::Primary).on_press(|s: &mut AppState| {
                    let rk = s.focus_return_key();
                    s.open_palette(rk);
                }))
                .child(btn_icon(t, "empty-new-host", "New host", Icon::Plus, BtnKind::Secondary).on_press(|s: &mut AppState| {
                    s.open_host_editor(None, "empty-new-host");
                })),
        );

    if !favs.is_empty() {
        let mut fav_row = row()
            .w_full()
            .flex_wrap()
            .justify_center()
            .gap(6.0)
            .max_w(520.0)
            .mt(16.0)
            .child(text("Favorites").font(ts::LABEL).color(t.muted).mr(2.0));
        for h in favs {
            let id = h.id;
            let label = h.label.clone();
            let key = format!("empty-fav-{label}");
            let key2 = key.clone();
            fav_row = fav_row.child(
                el().key(key)
                    .role("button")
                    .label(format!("Open {label}"))
                    .focusable(true)
                    .press_on_return()
                    .cursor(Cursor::Pointer)
                    .h(28.0)
                    .px(10.0)
                    .center()
                    .gap(6.0)
                    .radius(14.0)
                    .fill(t.panel)
                    .hover_fill(t.raised)
                    .press_fill(t.press)
                    .border(1.0, t.hairline)
                    .focus_ring(2.0, 2.0, t.focus)
                    .motion(motion::SNAPPY)
                    .on_press(move |s: &mut AppState, tx: &mut Tx| s.open_host_click(id, &key2, tx))
                    .child(dot(t.accent, 6.0))
                    .child(text(label).font(ts::SMALL_MEDIUM).color(t.text)),
            );
        }
        box_col = box_col.child(fav_row);
    }
    box_col
}

// ---------------------------------------------------------------------------------------------
// Status bar
// ---------------------------------------------------------------------------------------------

fn demo_ping(label: &str) -> u32 {
    11 + label.bytes().fold(0u32, |acc, b| acc + u32::from(b)) % 14
}

fn status_bar(s: &AppState, t: &Palette) -> El {
    let focused = s.focused_tab().and_then(|id| s.tab(id));
    let mut left = row()
        .key("status-session")
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .gap(9.0);
    if let Some(tab) = focused {
        let (status_color, status_word, status_text) = match tab.status {
            ConnStatus::Connected => (t.success, "Connected", t.success_text),
            ConnStatus::Connecting => (t.accent, "Connecting…", t.accent_text),
            ConnStatus::WaitingHostKey => (t.accent, "Waiting for host key…", t.accent_text),
            ConnStatus::Disconnected => (t.muted, "Disconnected", t.muted),
            ConnStatus::Failed => (t.danger, "Connection failed", t.danger_text),
        };
        let target = tab.profile.target_full();
        let (cols, rows) = tab.dims();
        let grid = format!("{cols} × {rows}");
        let ping = match tab.status {
            ConnStatus::Connected if !tab.is_live() => {
                Some(format!("RTT {} ms", demo_ping(&tab.profile.label)))
            }
            _ => None,
        };
        let grid_help = if tab.is_live() {
            "Terminal grid (resized from the viewport)"
        } else {
            "Terminal grid (demo size)"
        };
        left = left
            .child(dot(status_color, 7.0))
            .child(
                text(target)
                    .font(ts::MONO_MICRO)
                    .color(t.text_soft)
                    .truncate()
                    .max_w(230.0),
            )
            .child(text(status_word).font(ts::SMALL).color(status_text))
            .child(el().w(1.0).h(12.0).fill(t.hairline_soft))
            .child(
                text(grid)
                    .font(ts::MONO_MICRO)
                    .color(t.muted)
                    .help(grid_help),
            )
            .children(ping.map(|ping| {
                row()
                    .items_center()
                    .gap(9.0)
                    .child(el().w(1.0).h(12.0).fill(t.hairline_soft))
                    .child(text(ping).font(ts::MONO_MICRO).color(t.muted))
            }));
    } else {
        left = left.child(text("No active session").font(ts::SMALL).color(t.muted));
    }

    let active_fwds = s.fwd_active_count();
    let fwd_btn = (active_fwds > 0).then(|| {
        el().key("status-forwards")
            .role("button")
            .label(format!("Open port forwarding, {active_fwds} active"))
            .help("Open port forwarding")
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .h(24.0)
            .px(7.0)
            .center()
            .gap(5.0)
            .radius(R_XS)
            .hover_fill(t.hover)
            .focus_ring(2.0, 1.0, t.focus)
            .on_press(|s: &mut AppState| s.open_forwarding("status-forwards"))
            .child(icon(Icon::Forward, t.accent_text, 13.0))
            .child(
                text(format!("{active_fwds} active"))
                    .font(ts::SMALL_MEDIUM)
                    .color(t.accent_text),
            )
    });

    let theme_icon = if t.dark { Icon::Sun } else { Icon::Moon };
    let theme_label = if t.dark {
        "Switch to light theme"
    } else {
        "Switch to dark theme"
    };

    row()
        .key("status-bar")
        .w_full()
        .h(STATUS_H)
        .min_h(STATUS_H)
        .items_center()
        .justify_between()
        .gap(10.0)
        .fill(t.bar)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline)
        .pl(12.0)
        .pr(6.0)
        .child(left)
        .child(
            row()
                .items_center()
                .gap(4.0)
                .children(fwd_btn)
                .child(el().w(4.0))
                .child(
                    btn_sm_icon(t, "status-lock", "Lock vault", Icon::Lock, BtnKind::Ghost)
                        .on_press(|s: &mut AppState, tx: &mut Tx| s.lock_vault(tx)),
                )
                .child(
                    icon_btn_sz(
                        t,
                        "theme-toggle",
                        theme_icon,
                        theme_label,
                        IconBtnKind::Ghost,
                        28.0,
                        15.0,
                    )
                    .on_press(|s: &mut AppState| s.cycle_theme()),
                )
                .child(
                    icon_btn_sz(
                        t,
                        "status-settings",
                        Icon::Sliders,
                        "Settings",
                        IconBtnKind::Ghost,
                        28.0,
                        15.0,
                    )
                    .on_press(|s: &mut AppState| s.open_settings("status-settings")),
                ),
        )
}

// ---------------------------------------------------------------------------------------------
// Update strip, restart confirmation and drop-import overlay
// ---------------------------------------------------------------------------------------------

/// 32px strip above the status bar while a verified update is staged: "Update vX.Y.Z ready" +
/// `Release notes` + `Later` + `Restart now` (primary). Not modal, never steals focus.
fn update_strip(s: &AppState, t: &Palette) -> Option<El> {
    if !strip_visible(s) {
        return None;
    }
    let UpdatePhase::Ready {
        version, html_url, ..
    } = &s.live_ui.updater.phase
    else {
        return None;
    };
    let restart = if let Some(reason) = restart_blocked_reason(s) {
        btn_sm_off_icon(
            t,
            "update-strip-restart",
            "Restart now",
            Icon::Refresh,
            BtnKind::Primary,
        )
        .help(reason)
    } else {
        btn_sm_icon(
            t,
            "update-strip-restart",
            "Restart now",
            Icon::Refresh,
            BtnKind::Primary,
        )
        .on_press(|s: &mut AppState, tx: &mut Tx| s.live_update_restart_now(tx))
    };
    let url = html_url.clone();
    Some(
        row()
            .key("update-strip")
            .w_full()
            .h(32.0)
            .min_h(32.0)
            .items_center()
            .gap(8.0)
            .px(12.0)
            .fill(t.raised)
            .border_sides([1.0, 0.0, 0.0, 0.0], t.accent_line)
            .child(icon(Icon::Download, t.accent_text, 14.0))
            .child(
                text(format!("Update v{version} ready"))
                    .font(ts::SMALL_MEDIUM)
                    .color(t.text),
            )
            .child(el().grow(1.0))
            .child(
                btn_sm(t, "update-strip-notes", "Release notes", BtnKind::Ghost).on_press(
                    move |s: &mut AppState, tx: &mut Tx| s.live_update_open_release(&url, tx),
                ),
            )
            .child(
                btn_sm(t, "update-strip-later", "Later", BtnKind::Ghost)
                    .on_press(|s: &mut AppState, _tx: &mut Tx| s.live_update_later()),
            )
            .child(restart),
    )
}

/// Subtle accent overlay + "Drop to import" hint while export files are dragged over a
/// non-target area of the unlocked live workspace (window fallback drop target).
pub fn drop_import_overlay(s: &AppState, t: &Palette) -> Option<El> {
    if s.live_ui.drop_hover != DropHover::Import
        || !live_dnd::drop_gate(s.is_live(), s.mode, s.overlay)
    {
        return None;
    }
    Some(
        el().key("drop-import-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(t.accent.alpha(0.07))
            .border(2.0, t.accent_line)
            .center()
            .a11y_hidden()
            .child(
                row()
                    .key("drop-import-hint")
                    .h(36.0)
                    .px(14.0)
                    .items_center()
                    .gap(8.0)
                    .radius(18.0)
                    .fill(t.panel)
                    .border(1.0, t.accent_line)
                    .shadow(8.0, 24.0, t.shadow_soft)
                    .child(icon(Icon::Transfer, t.accent_text, 16.0))
                    .child(text("Drop to import").font(ts::BODY_MEDIUM).color(t.text)),
            ),
    )
}

/// Modal confirmation for `Restart now` when live SSH sessions would be closed: "Restart to
/// finish updating? This closes N sessions."
pub fn update_restart_layer(s: &AppState, t: &Palette) -> Option<El> {
    if s.mode != AppMode::Unlocked {
        return None;
    }
    let confirm = s.live_ui.updater.restart_confirm.as_ref()?;
    let body = col()
        .w_full()
        .px(22.0)
        .pt(18.0)
        .pb(16.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .items_start()
                .gap(12.0)
                .child(
                    text("Restart to finish updating?")
                        .key("update-confirm-title")
                        .role("heading")
                        .level(2)
                        .font(ts::H1)
                        .color(t.text)
                        .grow(1.0),
                )
                .child(
                    icon_btn(
                        t,
                        "update-confirm-close",
                        Icon::X,
                        "Close dialog",
                        IconBtnKind::Ghost,
                    )
                    .on_press(AppState::live_update_restart_cancel),
                ),
        )
        .child(
            text(format!(
                "RustyTerm v{} is verified and ready. Restarting installs it now.",
                confirm.version
            ))
            .font(ts::SMALL)
            .color(t.muted)
            .wrap(),
        )
        .child(
            text(restart_confirm_message(confirm.sessions))
                .key("update-confirm-sessions")
                .font(ts::BODY_MEDIUM)
                .color(t.text)
                .wrap(),
        )
        .child(
            row()
                .w_full()
                .justify_end()
                .gap(8.0)
                .child(
                    btn(t, "update-confirm-cancel", "Cancel", BtnKind::Ghost)
                        .on_press(AppState::live_update_restart_cancel),
                )
                .child(
                    btn_icon(
                        t,
                        "update-confirm-restart",
                        "Restart now",
                        Icon::Refresh,
                        BtnKind::Primary,
                    )
                    .on_press(|s: &mut AppState, tx: &mut Tx| s.live_update_restart_confirm(tx)),
                ),
        );
    let dialog = dialog_surface(
        t,
        "update-confirm-dialog",
        "update-confirm-title",
        470.0,
        None,
    )
    .modal_tx(true, AppState::live_update_restart_cancel)
    .on_escape(AppState::live_update_restart_cancel)
    .focus_return(s.overlay_return.clone())
    .child(body);
    Some(overlay_layer(
        "overlay-layer-update-confirm",
        t,
        LayerAlign::Center,
        dialog,
    ))
}

/// Floating chip that follows the pointer while a Files row is dragged in-app (Local → Remote
/// uploads, Remote → Local downloads). Shows the dragged entry name; plain visual only.
pub fn row_drag_chip(s: &AppState, t: &Palette) -> Option<El> {
    if s.mode != AppMode::Unlocked || s.overlay != Overlay::None {
        return None;
    }
    let drag = s.live_ui.row_drag.as_ref()?;
    let x = drag.pointer.0 + 14.0;
    let y = drag.pointer.1 + 16.0;
    Some(
        row()
            .key("sftp-row-drag-chip")
            .pin(Some(x), Some(y), None, None)
            .h(26.0)
            .px(9.0)
            .items_center()
            .gap(6.0)
            .radius(13.0)
            .fill(t.panel)
            .border(1.0, t.accent_line)
            .shadow(8.0, 24.0, t.shadow_soft)
            .a11y_hidden()
            .child(icon(
                if drag.is_dir {
                    Icon::Folder
                } else {
                    Icon::File
                },
                t.accent_text,
                13.0,
            ))
            .child(
                text(drag.name.clone())
                    .font(ts::SMALL_MEDIUM)
                    .color(t.text)
                    .max_w(220.0)
                    .truncate(),
            ),
    )
}

// ---------------------------------------------------------------------------------------------
// Split menu ("Split terminal" / "Dock Files")
// ---------------------------------------------------------------------------------------------

/// One option in the Split menu: a two-line menuitemcheckbox with an icon tile, a check mark
/// when on, and helper copy explaining what the option does or why it is unavailable.
struct SplitItem<'a> {
    key: &'a str,
    title: &'a str,
    helper: String,
    icon: Icon,
    checked: bool,
    enabled: bool,
}

fn split_menu_item(t: &Palette, item: SplitItem<'_>) -> El {
    let check_key = format!("{}-check", item.key);
    let help_key = format!("{}-help", item.key);
    let mut entry = row()
        .key(item.key)
        .role("menuitemcheckbox")
        .label(item.title)
        .help(item.helper.clone())
        .checked(item.checked)
        .w_full()
        .items_start()
        .gap(9.0)
        .px(8.0)
        .py(7.0)
        .radius(R_SM)
        .fill(if item.checked {
            t.accent_soft
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if item.checked {
                t.accent_line
            } else {
                Color::TRANSPARENT
            },
        )
        .child(
            el().size(28.0, 28.0)
                .radius(R_SM)
                .fill(if item.checked {
                    t.accent.alpha(0.2)
                } else {
                    t.raised
                })
                .border(
                    1.0,
                    if item.checked {
                        t.accent_line
                    } else {
                        t.hairline_soft
                    },
                )
                .center()
                .a11y_hidden()
                .child(icon(
                    item.icon,
                    if item.enabled || item.checked {
                        t.accent_text
                    } else {
                        t.muted
                    },
                    15.0,
                )),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .a11y_hidden()
                .child(
                    text(item.title.to_owned())
                        .font(ts::SMALL_MEDIUM)
                        .color(if item.enabled { t.text } else { t.muted }),
                )
                .child(
                    text(item.helper.clone())
                        .key(help_key)
                        .font(ts::SMALL)
                        .color(if item.enabled { t.muted } else { t.faint })
                        .wrap(),
                ),
        )
        .child(
            el().size(16.0, 18.0).center().a11y_hidden().children(
                item.checked
                    .then(|| icon(Icon::Check, t.accent_text, 14.0).key(check_key)),
            ),
        );
    if item.enabled {
        entry = entry
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .hover_fill(if item.checked {
                t.accent.alpha(0.22)
            } else {
                t.hover
            })
            .press_fill(t.press)
            .focus_ring(2.0, 1.0, t.focus)
            .motion(motion::SNAPPY);
    } else {
        entry = entry.disabled(true);
    }
    entry
}

/// The Split menu, anchored under the tab-strip "Split" button: "Split terminal" (two panes
/// side by side, enabled once another tab is open or to stop an active split) and "Dock Files"
/// (the Files panel beside the terminal, or hidden again). Escape or a press outside closes it
/// and returns focus to the Split button; every outcome is reachable from the menu without a
/// dead-end toast.
pub fn split_menu_overlay(s: &AppState, t: &Palette, width: f32) -> El {
    let split_on = s.split_tab.is_some();
    let split_enabled = s.terminal_split_available();
    let split_helper = if split_on {
        "On — two terminal panes side by side. Choose to stop.".to_owned()
    } else if split_enabled {
        "Side by side with another open tab.".to_owned()
    } else {
        "Open another host or tab first.".to_owned()
    };

    let files_on = s.files_panel_open();
    let files_enabled = files_on || s.active_tab.is_some();
    let files_helper = if files_on && s.files_dock && !s.files_dock_side_by_side(width) {
        "On — full window while the window is narrow. Choose to hide.".to_owned()
    } else if files_on && s.files_dock {
        "On — docked beside the terminal. Choose to hide.".to_owned()
    } else if files_on {
        "On — Files is open. Choose to hide.".to_owned()
    } else if files_enabled {
        "SFTP files beside the active terminal.".to_owned()
    } else {
        "Connect to a host first.".to_owned()
    };

    let mut split_item = split_menu_item(
        t,
        SplitItem {
            key: "split-terminal",
            title: "Split terminal",
            helper: split_helper,
            icon: Icon::PanelRight,
            checked: split_on,
            enabled: split_enabled,
        },
    );
    if split_enabled {
        split_item = split_item.on_press(|s: &mut AppState, tx: &mut Tx| s.split_menu_terminal(tx));
    }
    let mut files_item = split_menu_item(
        t,
        SplitItem {
            key: "dock-files",
            title: "Dock Files",
            helper: files_helper,
            icon: Icon::Folder,
            checked: files_on,
            enabled: files_enabled,
        },
    );
    if files_enabled {
        files_item = files_item.on_press(|s: &mut AppState, tx: &mut Tx| s.split_menu_files(tx));
    }

    let footer = row()
        .w_full()
        .items_center()
        .gap(7.0)
        .px(8.0)
        .pt(4.0)
        .pb(2.0)
        .a11y_hidden()
        .child(kbd(t, "Ctrl Shift S"))
        .child(
            text("toggles the Files dock")
                .font(ts::SMALL)
                .color(t.muted),
        );

    col()
        .key("split-menu")
        .role("menu")
        .label("Split options")
        .focusable(true)
        .w(324.0)
        .padding(6.0)
        .gap(2.0)
        .radius(R_LG)
        .fill(t.panel)
        .border(1.0, t.overlay_border)
        .shadow(20.0, 48.0, t.shadow)
        .shadow(2.0, 8.0, t.shadow_soft)
        .anchored("toggle-split", rune::Side::Bottom, Align::End, 6.0)
        .modal_tx(true, AppState::close_overlay)
        .on_escape(AppState::close_overlay)
        .focus_return("toggle-split")
        .on_mount(|s: &mut AppState, tx: &mut Tx| {
            if s.overlay == Overlay::SplitMenu {
                tx.focus("split-menu", false);
            }
        })
        .child(split_item)
        .child(files_item)
        .child(el().w_full().h(1.0).fill(t.hairline_soft))
        .child(footer)
}

// ---------------------------------------------------------------------------------------------
// Toasts
// ---------------------------------------------------------------------------------------------

pub fn toasts_layer(s: &AppState, t: &Palette) -> Option<El> {
    if s.toasts.is_empty() {
        return None;
    }
    let mut stack = col()
        .key("toasts")
        .pin(None, None, Some(16.0), Some(44.0))
        .items_end()
        .gap(8.0)
        .max_w(390.0);
    for toast in &s.toasts {
        let id = toast.id;
        let (ic, color, accent_border) = match toast.kind {
            ToastKind::Success => (Icon::Check, t.success_text, t.success.alpha(0.45)),
            ToastKind::Info => (Icon::Info, t.focus, t.hairline),
            ToastKind::Danger => (Icon::Warning, t.danger_text, t.danger.alpha(0.45)),
        };
        let card = row()
            .key(format!("toast-{id}"))
            .role("status")
            .w_fit()
            .max_w(380.0)
            .items_start()
            .gap(9.0)
            .px(12.0)
            .py(10.0)
            .radius(R_MD)
            .fill(t.panel)
            .border(1.0, accent_border)
            .shadow(10.0, 28.0, t.shadow)
            .shadow(1.0, 3.0, t.shadow_soft)
            .cursor(Cursor::Pointer)
            .focusable(true)
            .press_on_return()
            .focus_ring(2.0, 2.0, t.focus)
            .on_press(move |s: &mut AppState| s.dismiss_toast(id))
            .child(el().mt(1.0).child(icon(ic, color, 16.0)))
            .child(
                text(toast.text.clone())
                    .font(ts::SMALL_MEDIUM)
                    .color(t.text)
                    .wrap()
                    .max_w(300.0),
            );
        stack = stack.child(card);
    }
    Some(stack)
}
