//! SFTP panel: dual-pane local / remote browser with breadcrumbs, toolbar, inline new-folder and
//! rename bar, and a live transfer queue fed by the demo timer (`AppState::tick`).

use rune::tok::motion;
use rune::{Align, Color, Cursor, El, ScrollSpec, Tx, col, el, row, text};

use crate::backend::SftpStatus;
use crate::icons::{Icon, icon};
use crate::live_dnd::{self, DropHover};
use crate::live_sftp::ReplaceSource;
use crate::model::{FileEntry, FileKind, format_size};
use crate::state::*;
use crate::terminal::ConnStatus;
use crate::theme::{Palette, metrics::*, ts};
use crate::ui::{
    Tone, badge, btn_sm, btn_sm_icon, btn_sm_off_icon, dot, icon_btn_sz, progress_bar, text_field,
};

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Local => "local",
        Side::Remote => "remote",
    }
}

fn side_label(side: Side) -> &'static str {
    match side {
        Side::Local => "Local",
        Side::Remote => "Remote",
    }
}

fn file_kind_label(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Dir => "folder",
        FileKind::File => "file",
        FileKind::Config => "configuration file",
        FileKind::Script => "shell script",
        FileKind::Markdown => "document",
        FileKind::Archive => "archive",
        FileKind::Image => "image",
        FileKind::Binary => "binary",
    }
}

fn file_icon_paint(kind: FileKind, t: &Palette) -> (Icon, Color) {
    match kind {
        FileKind::Dir => (Icon::Folder, t.accent_text),
        FileKind::File => (Icon::File, t.muted),
        FileKind::Config => (Icon::Sliders, t.focus),
        FileKind::Script => (Icon::FileScript, t.success_text),
        FileKind::Markdown => (Icon::FileText, t.muted),
        FileKind::Archive => (Icon::Archive, t.accent_text),
        FileKind::Image => (Icon::ImageFile, t.muted),
        FileKind::Binary => (Icon::File, t.text_soft),
    }
}

pub fn sftp_view(s: &AppState, t: &Palette) -> El {
    if s.is_live() {
        live_sftp_view(s, t)
    } else {
        demo_sftp_view(s, t)
    }
}

fn demo_sftp_view(s: &AppState, t: &Palette) -> El {
    col()
        .key("sftp-view")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .fill(t.bg)
        .child(sftp_header(s, t))
        .child(sftp_toolbar(s, t))
        .children(sftp_inline_bar(s, t))
        .child(
            row()
                .key("sftp-panes")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .items_stretch()
                .child(file_pane(s, t, Side::Local))
                .child(el().w(1.0).h_full().fill(t.hairline))
                .child(file_pane(s, t, Side::Remote)),
        )
        .child(transfer_queue(s, t))
}

// ---------------------------------------------------------------------------------------------
// Live SFTP view
// ---------------------------------------------------------------------------------------------

fn live_sftp_view(s: &AppState, t: &Palette) -> El {
    let header = live_sftp_header(s, t);
    let connected = s.live_sftp_status() == SftpStatus::Connected;
    if !connected {
        return col()
            .key("sftp-view")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .fill(t.bg)
            .child(header)
            .child(live_sftp_blank(s, t));
    }
    col()
        .key("sftp-view")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .fill(t.bg)
        .child(header)
        .child(sftp_toolbar(s, t))
        .children(sftp_replace_bar(s, t))
        .children(sftp_inline_bar(s, t))
        .child(
            row()
                .key("sftp-panes")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .items_stretch()
                .child(file_pane(s, t, Side::Local))
                .child(el().w(1.0).h_full().fill(t.hairline))
                .child(file_pane(s, t, Side::Remote)),
        )
        .child(transfer_queue(s, t))
}

fn live_sftp_header(s: &AppState, t: &Palette) -> El {
    let host = s
        .live_sftp_host_id()
        .and_then(|id| s.data.hosts.iter().find(|h| h.id == id));
    let (word, color) = match s.live_sftp_status() {
        SftpStatus::Connected => ("Connected", t.success),
        SftpStatus::Connecting => ("Connecting…", t.accent),
        SftpStatus::Disconnected => ("Not connected", t.muted),
        SftpStatus::Error(_) => ("Connection failed", t.danger),
    };
    let connection = host.map_or_else(
        || "No host selected".to_owned(),
        |h| {
            format!(
                "{}  ·  {}@{}:{}  ·  {word}",
                h.label, h.username, h.hostname, h.port
            )
        },
    );
    let remote_path = s.sftp.remote_key();
    row()
        .key("sftp-header")
        .w_full()
        .h(54.0)
        .min_h(54.0)
        .items_center()
        .justify_between()
        .gap(12.0)
        .px(16.0)
        .fill(t.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .gap(10.0)
                .child(
                    el().size(32.0, 32.0)
                        .radius(R_SM)
                        .fill(t.raised)
                        .border(1.0, t.hairline)
                        .center()
                        .child(icon(Icon::Folder, t.accent_text, 17.0)),
                )
                .child(
                    col()
                        .gap(1.0)
                        .min_w(0.0)
                        .child(
                            text("SFTP")
                                .role("heading")
                                .level(2)
                                .font(ts::H2)
                                .color(t.text),
                        )
                        .child(
                            row()
                                .gap(6.0)
                                .items_center()
                                .child(dot(color, 6.0))
                                .child(text(connection).font(ts::SMALL).color(t.muted).truncate()),
                        ),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(8.0)
                .children(
                    (s.live_sftp_status() == SftpStatus::Connected)
                        .then(|| badge(t, format!("Remote {remote_path}"), Tone::Neutral)),
                )
                .child(
                    btn_sm_icon(
                        t,
                        "sftp-back",
                        "Back to terminal",
                        Icon::Terminal,
                        crate::ui::BtnKind::Subtle,
                    )
                    .on_press(|s: &mut AppState, tx: &mut Tx| {
                        s.leave_sftp();
                        if let Some(id) = s.focused_tab() {
                            tx.focus(format!("term-{id}"), true);
                        }
                    }),
                ),
        )
}

fn live_sftp_blank(s: &AppState, t: &Palette) -> El {
    let has_host = s.live_sftp_host_id().is_some();
    let status = s.live_sftp_status();
    let error = s.live_sftp_error();
    let (title, detail, icon_kind, icon_color): (&str, String, Icon, Color) = if !has_host {
        (
            "No host session open",
            "Open a host from the sidebar first, then open Files for its host.".to_owned(),
            Icon::Folder,
            t.muted,
        )
    } else {
        match &status {
            SftpStatus::Connecting => (
                "Connecting SFTP…",
                "Negotiating a secure file transfer session. If the server key is unknown, a confirmation dialog appears first.".to_owned(),
                Icon::Folder,
                t.accent_text,
            ),
            SftpStatus::Error(_) => (
                "SFTP connection failed",
                error.unwrap_or_else(|| "The SFTP connection could not be established.".into()),
                Icon::Warning,
                t.danger_text,
            ),
            SftpStatus::Disconnected => (
                "SFTP is not connected",
                "Open a secure file transfer session for this host. Saved credentials and vault keys are used; unknown server keys are confirmed first.".to_owned(),
                Icon::Folder,
                t.muted,
            ),
            SftpStatus::Connected => ("Connected", String::new(), Icon::Folder, t.success),
        }
    };
    let body = col()
        .key("sftp-blank")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .center()
        .gap(10.0)
        .padding(28.0)
        .child(
            el().size(46.0, 46.0)
                .radius(R_LG)
                .fill(t.raised)
                .border(1.0, t.hairline)
                .center()
                .child(icon(icon_kind, icon_color, 22.0)),
        )
        .child(text(title).font(ts::H2).color(t.text))
        .child(
            text(detail)
                .font(ts::SMALL)
                .color(t.muted)
                .align(Align::Center)
                .wrap()
                .max_w(470.0),
        );
    let view = if has_host && !matches!(status, SftpStatus::Connecting) {
        body.child(el().h(4.0)).child(
            btn_sm_icon(
                t,
                "sftp-connect",
                "Connect SFTP",
                Icon::Refresh,
                crate::ui::BtnKind::Primary,
            )
            .on_press(|s: &mut AppState, _tx: &mut Tx| s.live_sftp_connect_action()),
        )
    } else {
        body
    };
    // Files dropped on the blank state get "Connect SFTP before dropping files to upload."
    view.accepts_drag(|s: &AppState, _| live_dnd::drop_gate(s.is_live(), s.mode, s.overlay))
        .on_drop_files(|s: &mut AppState, paths, tx| s.live_drop_sftp(paths, tx))
        .on_drop_hover(|s: &mut AppState, over, _tx| s.live_drop_hover(DropHover::Sftp, over))
}

fn sftp_replace_bar(s: &AppState, t: &Palette) -> Option<El> {
    let prompt = s.live_ui.sftp_replace.as_ref()?;
    let where_word = match prompt.side {
        Side::Local => "local folder",
        Side::Remote => "remote folder",
    };
    let extra = if prompt.also > 0 {
        format!(
            " (and {} more file{})",
            prompt.also,
            if prompt.also == 1 { "" } else { "s" }
        )
    } else {
        String::new()
    };
    let (verb, confirm_label) = match &prompt.source {
        ReplaceSource::Upload { .. } => ("Upload", "Replace & upload"),
        ReplaceSource::Download { .. } => ("Download", "Replace & download"),
    };
    let _ = verb;
    Some(
        row()
            .key("sftp-replace-bar")
            .w_full()
            .items_center()
            .gap(8.0)
            .px(16.0)
            .py(8.0)
            .fill(t.danger_soft)
            .border_sides([0.0, 0.0, 1.0, 0.0], t.danger.alpha(0.45))
            .child(icon(Icon::Warning, t.danger_text, 15.0))
            .child(
                text(format!(
                    "“{}”{extra} already exists in the {where_word}. Replace it?",
                    prompt.name
                ))
                .font(ts::SMALL_MEDIUM)
                .color(t.danger_text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
            )
            .child(
                btn_sm(
                    t,
                    "sftp-replace-cancel",
                    "Cancel",
                    crate::ui::BtnKind::Ghost,
                )
                .on_press(|s: &mut AppState| s.live_sftp_replace_cancel()),
            )
            .child(
                btn_sm(
                    t,
                    "sftp-replace-confirm",
                    confirm_label,
                    crate::ui::BtnKind::Primary,
                )
                .on_press(|s: &mut AppState, _tx: &mut Tx| s.live_sftp_replace_confirm()),
            ),
    )
}

fn sftp_header(s: &AppState, t: &Palette) -> El {
    let (connection, color) = match s.focused_tab().and_then(|id| s.tab(id)) {
        Some(tab) => {
            let (c, word) = match tab.status {
                ConnStatus::Connected => (t.success, "Connected"),
                ConnStatus::Connecting => (t.accent, "Connecting"),
                ConnStatus::WaitingHostKey => (t.accent, "Checking host key"),
                ConnStatus::Disconnected => (t.muted, "Disconnected"),
                ConnStatus::Failed => (t.danger, "Failed"),
            };
            (format!("{}  ·  {}", tab.profile.target_full(), word), c)
        }
        None => ("No active session".to_owned(), t.faint),
    };
    let remote_path = s.sftp.remote_key();

    row()
        .key("sftp-header")
        .w_full()
        .h(54.0)
        .min_h(54.0)
        .items_center()
        .justify_between()
        .gap(12.0)
        .px(16.0)
        .fill(t.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .gap(10.0)
                .child(
                    el().size(32.0, 32.0)
                        .radius(R_SM)
                        .fill(t.raised)
                        .border(1.0, t.hairline)
                        .center()
                        .child(icon(Icon::Folder, t.accent_text, 17.0)),
                )
                .child(
                    col()
                        .gap(1.0)
                        .min_w(0.0)
                        .child(
                            row().gap(8.0).items_center().child(
                                text("SFTP")
                                    .role("heading")
                                    .level(2)
                                    .font(ts::H2)
                                    .color(t.text),
                            ),
                        )
                        .child(
                            row()
                                .gap(6.0)
                                .items_center()
                                .child(dot(color, 6.0))
                                .child(text(connection).font(ts::SMALL).color(t.muted).truncate()),
                        ),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(8.0)
                .child(badge(t, format!("Remote {remote_path}"), Tone::Neutral))
                .child(
                    btn_sm_icon(
                        t,
                        "sftp-back",
                        "Back to terminal",
                        Icon::Terminal,
                        crate::ui::BtnKind::Subtle,
                    )
                    .on_press(|s: &mut AppState, tx: &mut Tx| {
                        s.leave_sftp();
                        if let Some(id) = s.focused_tab() {
                            tx.focus(format!("term-{id}"), true);
                        }
                    }),
                ),
        )
}

fn sftp_toolbar(s: &AppState, t: &Palette) -> El {
    let has_selection = s.sftp.active_selected().is_some();
    let target_word = match s.sftp.active_side {
        Side::Local => "local",
        Side::Remote => "remote",
    };
    let rename_help = format!("Rename the selected {target_word} item");
    let delete_help = format!("Delete the selected {target_word} item");

    let rename = if has_selection {
        btn_sm_icon(
            t,
            "sftp-rename",
            "Rename",
            Icon::Pencil,
            crate::ui::BtnKind::Subtle,
        )
        .help(rename_help)
        .on_press(|s: &mut AppState| s.sftp_start_rename())
    } else {
        btn_sm_off_icon(
            t,
            "sftp-rename",
            "Rename",
            Icon::Pencil,
            crate::ui::BtnKind::Subtle,
        )
        .help(rename_help)
    };
    let delete = if has_selection {
        btn_sm_icon(
            t,
            "sftp-delete",
            "Delete",
            Icon::Trash,
            crate::ui::BtnKind::Subtle,
        )
        .help(delete_help)
        .on_press(|s: &mut AppState, tx: &mut Tx| s.sftp_delete(tx))
    } else {
        btn_sm_off_icon(
            t,
            "sftp-delete",
            "Delete",
            Icon::Trash,
            crate::ui::BtnKind::Subtle,
        )
        .help(delete_help)
    };

    row()
        .key("sftp-toolbar")
        .w_full()
        .items_center()
        .gap(6.0)
        .px(16.0)
        .py(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
        .child(
            btn_sm_icon(
                t,
                "sftp-upload",
                "Upload",
                Icon::Upload,
                crate::ui::BtnKind::Subtle,
            )
            .help("Upload the selected local file to this remote folder")
            .on_press(|s: &mut AppState| s.sftp_upload()),
        )
        .child(
            btn_sm_icon(
                t,
                "sftp-download",
                "Download",
                Icon::Download,
                crate::ui::BtnKind::Subtle,
            )
            .help("Download the selected remote file to this local folder")
            .on_press(|s: &mut AppState| s.sftp_download()),
        )
        .child(el().w(1.0).h(18.0).fill(t.hairline_soft).mx(2.0))
        .child(
            btn_sm_icon(
                t,
                "sftp-new-folder",
                "New folder",
                Icon::Plus,
                crate::ui::BtnKind::Subtle,
            )
            .on_press(|s: &mut AppState| s.sftp_start_new_folder()),
        )
        .child(
            btn_sm_icon(
                t,
                "sftp-refresh",
                "Refresh",
                Icon::Refresh,
                crate::ui::BtnKind::Subtle,
            )
            .on_press(|s: &mut AppState, tx: &mut Tx| s.sftp_refresh(tx)),
        )
        .children(s.is_live().then(|| {
            btn_sm_icon(
                t,
                "sftp-pick-upload",
                "Upload files…",
                Icon::Upload,
                crate::ui::BtnKind::Subtle,
            )
            .help("Choose local files to upload into this remote folder")
            .on_press(|s: &mut AppState, tx: &mut Tx| s.live_sftp_pick_upload(tx))
        }))
        .child(el().w(1.0).h(18.0).fill(t.hairline_soft).mx(2.0))
        .child(rename)
        .child(delete)
        .child(el().grow(1.0))
        .children((!s.is_live()).then(|| {
            text("Click a pane header to aim Rename, Delete, New folder")
                .font(ts::SMALL)
                .color(t.muted)
                .truncate()
        }))
        .children(s.is_live().then(|| {
            btn_sm_icon(
                t,
                "sftp-pick-root",
                "Local folder…",
                Icon::Folder,
                crate::ui::BtnKind::Subtle,
            )
            .help("Choose the folder shown in the left pane")
            .on_press(|s: &mut AppState, tx: &mut Tx| s.live_sftp_pick_local_folder(tx))
        }))
}

fn sftp_inline_bar(s: &AppState, t: &Palette) -> Option<El> {
    if !s.sftp.folder_open && !s.sftp.rename_open {
        return None;
    }
    type InlineAction = fn(&mut AppState, &mut Tx);
    let (title, error, edit, apply_label, apply): (
        String,
        Option<&'static str>,
        El,
        &'static str,
        InlineAction,
    ) = if s.sftp.folder_open {
        let side = s.sftp.active_side;
        let title = format!(
            "New folder in {}",
            if side == Side::Local {
                "local folder"
            } else {
                "remote folder"
            }
        );
        let edit = text_field(t, &s.sftp.folder_edit)
            .key("sftp-inline-input")
            .label("Folder name")
            .placeholder("Folder name", t.faint)
            .grow(1.0)
            .shrink()
            .on_edit(|s: &mut AppState| &mut s.sftp.folder_edit)
            .on_submit(|s: &mut AppState, tx: &mut Tx| s.sftp_create_folder(tx));
        (
            title,
            s.sftp.folder_error,
            edit,
            "Create folder",
            |s: &mut AppState, tx: &mut Tx| s.sftp_create_folder(tx),
        )
    } else {
        let side = s.sftp.rename_side;
        let title = format!(
            "Rename “{}” in {}",
            s.sftp.rename_from,
            if side == Side::Local {
                "local folder"
            } else {
                "remote folder"
            }
        );
        let edit = text_field(t, &s.sftp.rename_edit)
            .key("sftp-inline-input")
            .label("New name")
            .placeholder("New name", t.faint)
            .grow(1.0)
            .shrink()
            .on_edit(|s: &mut AppState| &mut s.sftp.rename_edit)
            .on_submit(|s: &mut AppState, tx: &mut Tx| s.sftp_apply_rename(tx));
        (
            title,
            s.sftp.rename_error,
            edit,
            "Rename",
            |s: &mut AppState, tx: &mut Tx| s.sftp_apply_rename(tx),
        )
    };
    let edit = edit.invalid(error.is_some());
    let edit = if error.is_some() {
        edit.described_by("sftp-inline-error")
    } else {
        edit
    };

    Some(
        row()
            .key("sftp-inline-bar")
            .w_full()
            .items_start()
            .gap(8.0)
            .px(16.0)
            .py(8.0)
            .fill(t.raised)
            .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline)
            .child(
                text(title)
                    .font(ts::SMALL_MEDIUM)
                    .color(t.text_soft)
                    .mt(8.0)
                    .shrink()
                    .max_w(230.0)
                    .truncate(),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .items_start()
                    .gap(4.0)
                    .child(edit)
                    .children(error.map(|e| {
                        text(e.to_owned())
                            .key("sftp-inline-error")
                            .role("alert")
                            .font(ts::SMALL)
                            .color(t.danger_text)
                    })),
            )
            .child(
                btn_sm(
                    t,
                    "sftp-inline-apply",
                    apply_label,
                    crate::ui::BtnKind::Primary,
                )
                .mt(1.0)
                .on_press(move |s: &mut AppState, tx: &mut Tx| apply(s, tx)),
            )
            .child(
                btn_sm(t, "sftp-inline-cancel", "Cancel", crate::ui::BtnKind::Ghost)
                    .mt(1.0)
                    .on_press(|s: &mut AppState| s.sftp_cancel_inline()),
            ),
    )
}

fn file_pane(s: &AppState, t: &Palette, side: Side) -> El {
    let is_active = s.sftp.active_side == side;
    let sname = side_name(side);
    let entries: Vec<FileEntry> = s.sftp.entries(side).to_vec();
    let selected = s.sftp.selected_name(side).map(str::to_owned);
    let path: Vec<String> = match side {
        Side::Local => s.sftp.local_path.clone(),
        Side::Remote => s.sftp.remote_path.clone(),
    };
    let (pane_icon, pane_color) = match side {
        Side::Local => (Icon::Terminal, t.muted),
        Side::Remote => (
            Icon::Server,
            if is_active { t.accent_text } else { t.muted },
        ),
    };

    let header = row()
        .key(format!("sftp-pane-header-{sname}"))
        .role("button")
        .label(format!(
            "{} pane{}",
            side_label(side),
            if is_active {
                ", active, toolbar target"
            } else {
                ", click to target toolbar actions here"
            }
        ))
        .help("Click a pane header to aim Upload, Download, New folder, Rename and Delete at that pane")
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .w_full()
        .h(40.0)
        .min_h(40.0)
        .items_center()
        .gap(8.0)
        .px(14.0)
        .hover_fill(t.hover)
        .focus_ring(2.0, 1.0, t.focus)
        .on_press(move |s: &mut AppState| s.sftp_activate(side))
        .child(icon(pane_icon, pane_color, 16.0))
        .child(text(side_label(side)).font(ts::BODY_SEMI).color(t.text))
        .children(is_active.then(|| badge(t, "Active", Tone::Accent)))
        .child(el().grow(1.0))
        .child(
            text(format!(
                "{} item{}",
                entries.len(),
                if entries.len() == 1 { "" } else { "s" }
            ))
            .font(ts::MONO_MICRO)
            .color(t.muted),
        );

    // Breadcrumbs: root chip followed by one chip per path segment.
    let root_name = match side {
        Side::Local => s.local_root_label().to_owned(),
        Side::Remote => "/".to_owned(),
    };
    let mut crumbs = row()
        .key(format!("sftp-crumbs-{sname}"))
        .w_full()
        .h(34.0)
        .min_h(34.0)
        .items_center()
        .gap(1.0)
        .px(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft);
    let crumb = |label: String, depth: usize, last: bool, key: String| -> El {
        el().key(key)
            .role("button")
            .label(format!("Open {label}"))
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .h(22.0)
            .px(6.0)
            .center()
            .radius(R_XS)
            .hover_fill(t.hover)
            .focus_ring(2.0, 1.0, t.focus)
            .on_press(move |s: &mut AppState| s.sftp_breadcrumb(side, depth))
            .child(
                text(label)
                    .font(ts::SMALL_MEDIUM)
                    .color(if last { t.text } else { t.muted }),
            )
    };
    crumbs = crumbs.child(crumb(
        root_name,
        0,
        path.is_empty(),
        format!("sftp-crumb-{sname}-0"),
    ));
    for (i, seg) in path.iter().enumerate() {
        let depth = i + 1;
        let last = depth == path.len();
        crumbs = crumbs
            .child(icon(Icon::ChevronRight, t.faint, 11.0))
            .child(crumb(
                seg.clone(),
                depth,
                last,
                format!("sftp-crumb-{sname}-{depth}"),
            ));
    }

    let col_head = row()
        .key(format!("sftp-colhead-{sname}"))
        .w_full()
        .h(26.0)
        .min_h(26.0)
        .items_center()
        .gap(8.0)
        .pl(32.0)
        .pr(14.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
        .child(text("Name").font(ts::MICRO).color(t.faint).grow(1.0))
        .child(
            text("Size")
                .font(ts::MICRO)
                .color(t.faint)
                .w(76.0)
                .align(Align::End),
        )
        .child(
            text("Modified")
                .font(ts::MICRO)
                .color(t.faint)
                .w(86.0)
                .align(Align::End),
        );

    let viewport = col()
        .key(format!("sftp-files-{sname}"))
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        });

    let list: El = if entries.is_empty() {
        col()
            .key(format!("sftp-empty-{sname}"))
            .w_full()
            .items_center()
            .gap(6.0)
            .pt(46.0)
            .px(24.0)
            .child(
                el().size(46.0, 46.0)
                    .radius(R_LG)
                    .fill(t.raised)
                    .border(1.0, t.hairline)
                    .center()
                    .child(icon(Icon::Folder, t.muted, 22.0)),
            )
            .child(
                text("This folder is empty")
                    .font(ts::BODY_MEDIUM)
                    .color(t.text_soft),
            )
            .child(
                text(match side {
                    Side::Local => {
                        if s.local_listing_loading() {
                            "Loading folder…"
                        } else {
                            "Nothing to show here yet. Use the breadcrumbs above to go back."
                        }
                    }
                    Side::Remote => "Upload a file or create a folder to put something here.",
                })
                .font(ts::SMALL)
                .color(t.muted)
                .align(Align::Center)
                .wrap()
                .max_w(260.0),
            )
    } else {
        let mut list = col()
            .key(format!("sftp-rows-{sname}"))
            .w_full()
            .gap(1.0)
            .padding(6.0);
        for entry in &entries {
            let name = entry.name.clone();
            let name_handler = name.clone();
            let is_sel = selected.as_deref() == Some(entry.name.as_str());
            let (fi, fcolor) = file_icon_paint(entry.kind, t);
            let is_dir = entry.kind == FileKind::Dir;
            let size_text = if is_dir {
                "—".to_owned()
            } else {
                format_size(entry.size)
            };
            let a11y = if is_dir {
                format!("Open folder {}", entry.name)
            } else {
                format!(
                    "Select {} {} ({}), modified {}",
                    file_kind_label(entry.kind),
                    entry.name,
                    size_text,
                    entry.modified
                )
            };
            let row_bg = if is_sel {
                if is_active { t.accent_soft } else { t.raised }
            } else {
                Color::TRANSPARENT
            };
            let row_border = if is_sel {
                if is_active { t.accent_line } else { t.hairline }
            } else {
                Color::TRANSPARENT
            };
            let file_row = row()
                .key(format!("sftp-{sname}-{}", entry.name))
                .role("button")
                .label(a11y)
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .w_full()
                .h(34.0)
                .items_center()
                .gap(8.0)
                .px(8.0)
                .radius(R_XS)
                .fill(row_bg)
                .hover_fill(if is_sel {
                    t.accent.alpha(0.18)
                } else {
                    t.hover
                })
                .press_fill(t.press)
                .border(1.0, row_border)
                .focus_ring(2.0, 1.0, t.focus)
                .motion(motion::SNAPPY)
                .on_press(move |s: &mut AppState| s.sftp_click(side, &name_handler))
                .child(icon(fi, fcolor, 16.0))
                .child(
                    text(name)
                        .font(if is_dir { ts::SMALL_MEDIUM } else { ts::SMALL })
                        .color(if is_dir { t.text } else { t.text_soft })
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    text(size_text)
                        .font(ts::MONO_MICRO)
                        .color(t.muted)
                        .w(76.0)
                        .align(Align::End),
                )
                .child(
                    text(entry.modified.clone())
                        .font(ts::MONO_MICRO)
                        .color(t.faint)
                        .w(86.0)
                        .align(Align::End),
                );
            list = list.child(file_row);
        }
        list
    };

    let mut pane = col()
        .key(format!("sftp-pane-{sname}"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .fill(if is_active { t.panel } else { t.bg });
    if side == Side::Remote && s.is_live() {
        // Remote pane = live upload drop target. A constant 2px border (transparent when idle)
        // shows the accent outline on drag hover without shifting the list.
        let hovered = s.live_ui.drop_hover == DropHover::Sftp;
        pane = pane
            .border(
                2.0,
                if hovered {
                    t.accent
                } else {
                    Color::TRANSPARENT
                },
            )
            .accepts_drag(|s: &AppState, _| live_dnd::drop_gate(s.is_live(), s.mode, s.overlay))
            .on_drop_files(|s: &mut AppState, paths, tx| s.live_drop_sftp(paths, tx))
            .on_drop_hover(|s: &mut AppState, over, _tx| s.live_drop_hover(DropHover::Sftp, over));
        if hovered {
            let hint = row()
                .key("sftp-drop-hint")
                .pin(Some(6.0), Some(5.0), Some(6.0), None)
                .h(30.0)
                .px(10.0)
                .items_center()
                .gap(7.0)
                .radius(R_SM)
                .fill(t.accent_soft)
                .border(1.0, t.accent_line)
                .child(icon(Icon::Upload, t.accent_text, 14.0))
                .child(
                    text(format!("Drop to upload to {}", s.sftp.remote_key()))
                        .font(ts::SMALL_MEDIUM)
                        .color(t.accent_text)
                        .truncate()
                        .grow(1.0),
                );
            return pane
                .child(header)
                .child(crumbs)
                .child(col_head)
                .child(viewport.padding(0.0).child(list))
                .child(hint);
        }
    }
    pane.child(header)
        .child(crumbs)
        .child(col_head)
        .child(viewport.padding(0.0).child(list))
}

fn transfer_queue(s: &AppState, t: &Palette) -> El {
    let active = s
        .sftp
        .transfers
        .iter()
        .filter(|tr| tr.status == TransferStatus::Active)
        .count();
    let has_finished = s
        .sftp
        .transfers
        .iter()
        .any(|tr| tr.status != TransferStatus::Active);

    let header = row()
        .key("sftp-transfers-header")
        .w_full()
        .h(34.0)
        .min_h(34.0)
        .items_center()
        .gap(8.0)
        .px(16.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
        .child(icon(Icon::Transfer, t.accent_text, 15.0))
        .child(text("Transfers").font(ts::LABEL).color(t.text_soft))
        .children((active > 0).then(|| badge(t, format!("{active} active"), Tone::Accent)))
        .child(
            text(format!("{} in queue", s.sftp.transfers.len()))
                .font(ts::SMALL)
                .color(t.muted),
        )
        .child(el().grow(1.0))
        .child(if has_finished {
            btn_sm_icon(
                t,
                "sftp-clear-transfers",
                "Clear finished",
                Icon::X,
                crate::ui::BtnKind::Ghost,
            )
            .on_press(|s: &mut AppState| s.sftp_clear_finished())
        } else {
            btn_sm_off_icon(
                t,
                "sftp-clear-transfers",
                "Clear finished",
                Icon::X,
                crate::ui::BtnKind::Ghost,
            )
        });

    let body: El = if s.sftp.transfers.is_empty() {
        col().grow(1.0).min_h(0.0).w_full().center().px(20.0).child(
            text("No transfers yet — upload or download a file to see progress here.")
                .font(ts::SMALL)
                .color(t.muted),
        )
    } else {
        let mut list = col()
            .key("sftp-transfer-rows")
            .w_full()
            .gap(2.0)
            .padding(6.0);
        for tr in &s.sftp.transfers {
            list = list.child(transfer_row(t, tr));
        }
        col()
            .key("sftp-transfer-scroll")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list)
    };

    col()
        .key("sftp-transfers")
        .w_full()
        .h(168.0)
        .min_h(168.0)
        .fill(t.panel)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline)
        .child(header)
        .child(body)
}

fn transfer_row(t: &Palette, tr: &Transfer) -> El {
    let id = tr.id;
    let known_total = tr.total > 0;
    let frac = if known_total {
        (tr.done / tr.total as f64).clamp(0.0, 1.0) as f32
    } else if tr.status == TransferStatus::Done {
        1.0
    } else {
        0.0
    };
    let (state_word, state_color, bar_color) = match tr.status {
        TransferStatus::Active => (
            if known_total {
                format!("{:.0}%", frac * 100.0)
            } else {
                "Active".to_owned()
            },
            t.accent_text,
            t.accent,
        ),
        TransferStatus::Done => ("Done".to_owned(), t.success_text, t.success),
        TransferStatus::Cancelled => ("Cancelled".to_owned(), t.danger_text, t.danger),
        TransferStatus::Failed => ("Failed".to_owned(), t.danger_text, t.danger),
    };
    let (icon_kind, dir_word) = match tr.dir {
        TransferDir::Upload => (Icon::Upload, "Upload"),
        TransferDir::Download => (Icon::Download, "Download"),
    };
    let speed_text = if tr.speed > 0.5 {
        format!("  ·  {}/s", format_size(tr.speed as u64))
    } else {
        String::new()
    };
    let bytes_text = match tr.status {
        TransferStatus::Active => {
            if known_total {
                format!(
                    "{} / {}  ·  {}/s",
                    format_size(tr.done.min(tr.total as f64) as u64),
                    format_size(tr.total),
                    format_size(tr.speed as u64)
                )
            } else {
                format!("{} transferred", format_size(tr.done as u64))
            }
        }
        TransferStatus::Done => {
            let size = if known_total {
                format_size(tr.total)
            } else {
                format_size(tr.done as u64)
            };
            format!("{size}{speed_text}")
        }
        TransferStatus::Cancelled | TransferStatus::Failed => {
            if known_total {
                format!(
                    "{} of {}",
                    format_size(tr.done.min(tr.total as f64) as u64),
                    format_size(tr.total)
                )
            } else {
                format!("{} transferred", format_size(tr.done as u64))
            }
        }
    };
    let active = tr.status == TransferStatus::Active;
    let cancel = icon_btn_sz(
        t,
        &format!("transfer-cancel-{id}"),
        Icon::X,
        &format!("Cancel transfer {}", tr.name),
        crate::ui::IconBtnKind::Ghost,
        22.0,
        12.0,
    )
    .on_press(move |s: &mut AppState| s.sftp_cancel_transfer(id));

    let mut top = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(
            text(tr.name.clone())
                .font(ts::SMALL_MEDIUM)
                .color(t.text)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(text(state_word).font(ts::SMALL_MEDIUM).color(state_color));
    if active {
        top = top.child(cancel);
    }

    let icon_color = match tr.status {
        TransferStatus::Done => t.success_text,
        TransferStatus::Failed | TransferStatus::Cancelled => t.danger_text,
        TransferStatus::Active => t.accent_text,
    };

    let mut body_col = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(top)
        .child(progress_bar(
            t,
            &format!("transfer-bar-{id}"),
            frac,
            bar_color,
        ))
        .child(
            row()
                .w_full()
                .items_center()
                .gap(6.0)
                .child(
                    text(format!("{dir_word} → {}", tr.dest_label))
                        .font(ts::MICRO)
                        .color(t.muted)
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(text(bytes_text).font(ts::MONO_MICRO).color(t.muted)),
        );
    if let Some(err) = &tr.error {
        body_col = body_col.child(
            text(err.clone())
                .font(ts::MICRO)
                .color(t.danger_text)
                .truncate(),
        );
    }

    row()
        .key(format!("transfer-{id}"))
        .w_full()
        .items_center()
        .gap(10.0)
        .px(8.0)
        .py(5.0)
        .radius(R_SM)
        .hover_fill(t.hover)
        .child(icon(icon_kind, icon_color, 15.0))
        .child(body_col)
}
