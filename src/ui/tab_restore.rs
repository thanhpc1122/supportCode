use eframe::egui;

use crate::core::history::{
    inspect_rewind_impact, read_transaction_file_snapshots, read_transaction_file_vs_disk,
    restore_single_file_from_tx, update_transaction_note,
};
use crate::core::models::DiffLineKind;
use crate::core::patch_engine::{build_side_by_side_rows, build_structured_diff};

use super::app::SmartPatchApp;
use super::theme::{
    card_frame, cta_button, render_cached_diff, status_pill, subcard_frame, DiffViewMode,
    StudioPalette,
};

fn ensure_tx_diff_cache(app: &mut SmartPatchApp, tx_id: &str, rel_path: &str) {
    let desired_key = (
        tx_id.to_string(),
        rel_path.to_string(),
        app.tx_compare_vs_disk,
    );
    if app.tx_diff_cache_key.as_ref() == Some(&desired_key) {
        return;
    }

    app.tx_diff_cache_key = Some(desired_key);
    app.tx_diff_lines.clear();
    app.tx_diff_sbs.clear();
    app.tx_diff_hunks.clear();
    app.tx_diff_err = None;
    app.tx_hunk_cursor = 0;
    app.tx_scroll_to_row = None;

    let Some(root) = &app.project_root else {
        return;
    };

    let res = if app.tx_compare_vs_disk {
        read_transaction_file_vs_disk(root, tx_id, rel_path)
    } else {
        read_transaction_file_snapshots(root, tx_id, rel_path)
    };

    match res {
        Ok((left, right)) => {
            let (lines, stats) = build_structured_diff(&left, &right);
            app.tx_diff_hunks = lines
                .iter()
                .enumerate()
                .filter(|(_, l)| l.kind == DiffLineKind::Hunk)
                .map(|(i, _)| i)
                .collect();
            app.tx_diff_sbs = build_side_by_side_rows(&lines);
            app.tx_diff_lines = lines;
            app.tx_diff_stats = stats;
        }
        Err(err) => {
            app.tx_diff_err = Some(err);
        }
    }
}

pub fn render(app: &mut SmartPatchApp, ctx: &egui::Context, ui: &mut egui::Ui, p: &StudioPalette) {
    if app.transactions.is_empty() {
        card_frame(p).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add_space(44.0);
            ui.vertical_centered(|ui| {
                status_pill(ui, "CHƯA CÓ MỐC LỊCH SỬ", p.text_muted, p.bg_elevated);
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("Mỗi lần bạn Áp Dụng ở Tab 2 sẽ tự động tạo một mốc an toàn")
                        .size(16.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "Bạn có thể xem lại từng dòng code đã sửa, so sánh với trạng thái hiện tại trên đĩa\n\
                         hoặc quay ngược toàn bộ / riêng từng file bất cứ lúc nào.",
                    )
                    .color(p.text_muted),
                );
                ui.add_space(44.0);
            });
        });
        return;
    }

    let total_tx = app.transactions.len();
    let newest_seq = app
        .transactions
        .first()
        .map(|t| t.sequence_number)
        .unwrap_or(0);
    let is_busy = app.bg_rx.is_some();

    let mut save_note_req: Option<(String, String)> = None;
    let mut open_rewind_req: Option<(String, u64, bool)> = None;

    // Left Resizable Timeline Panel
    egui::SidePanel::left("restore_timeline_panel")
        .resizable(true)
        .default_width(350.0)
        .min_width(250.0)
        .max_width(520.0)
        .frame(egui::Frame::default().fill(p.bg_canvas))
        .show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("Dòng thời gian ({} mốc)", total_tx))
                        .strong()
                        .color(p.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Làm mới").clicked() {
                        app.refresh_history();
                    }
                });
            });
            ui.add_space(4.0);

            let mut clicked_tx: Option<(usize, Option<String>)> = None;
            egui::ScrollArea::vertical()
                .id_salt("restore_list_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (idx, mf) in app.transactions.iter().enumerate() {
                        let changes_ago = app
                            .transactions
                            .iter()
                            .filter(|other| other.sequence_number > mf.sequence_number)
                            .count();
                        let is_selected = app.selected_tx_idx == Some(idx);

                        let resp = subcard_frame(p, is_selected)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    status_pill(
                                        ui,
                                        &format!("Lần #{}", mf.sequence_number),
                                        p.accent,
                                        p.accent_bg,
                                    );
                                    if changes_ago == 0 {
                                        status_pill(ui, "Mới nhất", p.success, p.success_bg);
                                    } else {
                                        status_pill(
                                            ui,
                                            &format!("Cách {} lần", changes_ago),
                                            p.text_muted,
                                            p.bg_elevated,
                                        );
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                egui::RichText::new(&mf.timestamp)
                                                    .small()
                                                    .monospace()
                                                    .color(p.text_muted),
                                            );
                                        },
                                    );
                                });
                                ui.add_space(3.0);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} ({} file)",
                                        mf.summary,
                                        mf.files.len()
                                    ))
                                    .strong()
                                    .color(p.text_primary),
                                );
                                if !mf.note.is_empty() {
                                    ui.label(
                                        egui::RichText::new(&mf.note)
                                            .small()
                                            .color(p.text_secondary),
                                    );
                                }
                            })
                            .response
                            .interact(egui::Sense::click());

                        if resp.clicked() {
                            clicked_tx =
                                Some((idx, mf.files.first().map(|f| f.rel_path.clone())));
                        }
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        ui.add_space(5.0);
                    }
                });

            if let Some((idx, first_file)) = clicked_tx {
                app.selected_tx_idx = Some(idx);
                app.tx_selected_file = first_file;
                app.tx_note_edit_id = None;
                app.invalidate_tx_diff_cache();
            }
        });

    // Right Detail & Historical Diff Panel
    egui::CentralPanel::default()
        .frame(
            egui::Frame::default()
                .fill(p.bg_canvas)
                .inner_margin(egui::Margin {
                    left: 10.0,
                    right: 0.0,
                    top: 0.0,
                    bottom: 0.0,
                }),
        )
        .show_inside(ui, |ui| {
            let Some(sel_idx) = app.selected_tx_idx else {
                return;
            };
            let Some(mf) = app.transactions.get(sel_idx).cloned() else {
                return;
            };

            let newer_cnt = app
                .transactions
                .iter()
                .filter(|o| o.sequence_number > mf.sequence_number)
                .count();

            // Compact Milestone Summary, Note & Rewind Controls
            card_frame(p).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "Mốc #{} (mới nhất: #{})",
                            mf.sequence_number, newest_seq
                        ))
                        .size(15.0)
                        .strong()
                        .color(p.accent),
                    );
                    status_pill(
                        ui,
                        &format!("{} • {} file", mf.summary, mf.files.len()),
                        p.text_secondary,
                        p.bg_elevated,
                    );
                    if newer_cnt > 0 {
                        status_pill(
                            ui,
                            &format!("Sẽ hoàn tác {} mốc mới hơn", newer_cnt),
                            p.warning,
                            p.warning_bg,
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !is_busy,
                                egui::Button::new(format!("Hoàn tác cả Mốc #{}", mf.sequence_number)),
                            )
                            .on_hover_text(
                                "Xóa bỏ cả thay đổi của mốc này và các mốc mới hơn (quay về TRƯỚC mốc này)",
                            )
                            .clicked()
                        {
                            open_rewind_req =
                                Some((mf.transaction_id.clone(), mf.sequence_number, true));
                        }

                        if ui
                            .add_enabled(
                                !is_busy,
                                cta_button(
                                    &format!("Giữ tới sau Mốc #{}", mf.sequence_number),
                                    !is_busy,
                                    p.accent,
                                    p,
                                ),
                            )
                            .on_hover_text(
                                "Giữ lại kết quả của mốc này và hoàn tác các mốc mới hơn phát sinh sau đó",
                            )
                            .clicked()
                        {
                            open_rewind_req =
                                Some((mf.transaction_id.clone(), mf.sequence_number, false));
                        }
                    });
                });

                ui.add_space(4.0);

                // Inline Note Editor
                let editing_this = app.tx_note_edit_id.as_deref() == Some(&mf.transaction_id);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new("Ghi chú:")
                            .small()
                            .strong()
                            .color(p.text_muted),
                    );
                    if editing_this {
                        ui.add(
                            egui::TextEdit::singleline(&mut app.tx_note_edit_buf)
                                .hint_text("Nhập ghi chú nhật ký học tập / thay đổi...")
                                .desired_width(320.0),
                        );
                        if ui.add(cta_button("Lưu", true, p.success, p)).clicked() {
                            save_note_req =
                                Some((mf.transaction_id.clone(), app.tx_note_edit_buf.clone()));
                        }
                        if ui.small_button("Hủy").clicked() {
                            app.tx_note_edit_id = None;
                        }
                    } else {
                        let note_display = if mf.note.is_empty() {
                            "(Chưa có ghi chú)"
                        } else {
                            &mf.note
                        };
                        ui.label(
                            egui::RichText::new(note_display).color(if mf.note.is_empty() {
                                p.text_muted
                            } else {
                                p.text_primary
                            }),
                        );
                        if ui.small_button("Sửa ghi chú").clicked() {
                            app.tx_note_edit_id = Some(mf.transaction_id.clone());
                            app.tx_note_edit_buf = mf.note.clone();
                        }
                    }
                });
            });

            ui.add_space(6.0);

            // Compact File Selector Strip inside Milestone
            card_frame(p).show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("restore_detail_files")
                    .max_height(130.0)
                    .show(ui, |ui| {
                        for fe in &mf.files {
                            let is_active =
                                app.tx_selected_file.as_deref() == Some(fe.rel_path.as_str());
                            let (tag, tfg, tbg) = if fe.existed_before {
                                ("SỬA", p.accent, p.accent_bg)
                            } else {
                                ("TẠO MỚI", p.success, p.success_bg)
                            };

                            let row_fill = if is_active {
                                p.accent_bg.gamma_multiply(0.55)
                            } else {
                                egui::Color32::TRANSPARENT
                            };
                            egui::Frame::default()
                                .fill(row_fill)
                                .rounding(egui::Rounding::same(5.0))
                                .inner_margin(egui::Margin::symmetric(6.0, 2.5))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        status_pill(ui, tag, tfg, tbg);
                                        status_pill(ui, &fe.operation, p.text_muted, p.bg_elevated);
                                        if ui
                                            .selectable_label(
                                                is_active,
                                                egui::RichText::new(&fe.rel_path)
                                                    .monospace()
                                                    .strong(),
                                            )
                                            .clicked()
                                        {
                                            app.tx_selected_file = Some(fe.rel_path.clone());
                                            app.invalidate_tx_diff_cache();
                                        }

                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .small_button("Về trước #N")
                                                    .on_hover_text(
                                                        "Đưa riêng file này về trạng thái TRƯỚC mốc này",
                                                    )
                                                    .clicked()
                                                {
                                                    app.pending_single_restore = Some((
                                                        mf.transaction_id.clone(),
                                                        mf.sequence_number,
                                                        fe.rel_path.clone(),
                                                        true,
                                                    ));
                                                }
                                                if ui
                                                    .small_button("Về sau #N")
                                                    .on_hover_text(
                                                        "Đưa riêng file này về trạng thái SAU mốc này",
                                                    )
                                                    .clicked()
                                                {
                                                    app.pending_single_restore = Some((
                                                        mf.transaction_id.clone(),
                                                        mf.sequence_number,
                                                        fe.rel_path.clone(),
                                                        false,
                                                    ));
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                    });
            });

            ui.add_space(6.0);

            // Cached Historical Diff Inspector
            if let Some(rel_path) = app.tx_selected_file.clone() {
                ensure_tx_diff_cache(app, &mf.transaction_id, &rel_path);

                card_frame(p).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(&rel_path)
                                .strong()
                                .monospace()
                                .color(p.text_primary),
                        );
                        status_pill(
                            ui,
                            &format!(
                                "+{} / -{} dòng",
                                app.tx_diff_stats.added, app.tx_diff_stats.removed
                            ),
                            p.text_secondary,
                            p.bg_elevated,
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.selectable_value(
                                &mut app.tx_diff_mode,
                                DiffViewMode::SideBySide,
                                "Song song",
                            );
                            ui.selectable_value(
                                &mut app.tx_diff_mode,
                                DiffViewMode::Unified,
                                "Gộp dọc",
                            );

                            ui.separator();
                            let prev_cmp = app.tx_compare_vs_disk;
                            ui.selectable_value(
                                &mut app.tx_compare_vs_disk,
                                true,
                                format!("Mốc #{} ↔ Đĩa hiện tại", mf.sequence_number),
                            );
                            ui.selectable_value(
                                &mut app.tx_compare_vs_disk,
                                false,
                                format!("Trước ↔ Sau Mốc #{}", mf.sequence_number),
                            );
                            if app.tx_compare_vs_disk != prev_cmp {
                                app.invalidate_tx_diff_cache();
                            }

                            let hunk_count = app.tx_diff_hunks.len();
                            if hunk_count > 0 {
                                ui.separator();
                                if ui.small_button("Hunk sau ▼").clicked() {
                                    app.tx_hunk_cursor = (app.tx_hunk_cursor + 1) % hunk_count;
                                    app.tx_scroll_to_row = compute_tx_hunk_row(app);
                                }
                                if ui.small_button("▲ Hunk trước").clicked() {
                                    app.tx_hunk_cursor = if app.tx_hunk_cursor == 0 {
                                        hunk_count - 1
                                    } else {
                                        app.tx_hunk_cursor - 1
                                    };
                                    app.tx_scroll_to_row = compute_tx_hunk_row(app);
                                }
                            }
                        });
                    });
                });

                ui.add_space(4.0);

                if let Some(err) = &app.tx_diff_err {
                    card_frame(p).show(ui, |ui| {
                        ui.label(egui::RichText::new(err).color(p.danger));
                    });
                } else {
                    render_cached_diff(
                        ui,
                        p,
                        &app.tx_diff_lines,
                        &app.tx_diff_sbs,
                        app.tx_diff_mode,
                        "restore_history_diff",
                        app.tx_scroll_to_row.take(),
                    );
                }
            }
        });

    if let Some((tx_id, seq, before_target)) = open_rewind_req {
        if let Some(root) = &app.project_root {
            match inspect_rewind_impact(root, &tx_id, before_target) {
                Ok(impact) => {
                    app.pending_rewind = Some((tx_id, seq, before_target));
                    app.pending_rewind_impact = Some(impact);
                    app.rewind_create_safety_backup = true;
                }
                Err(e) => app.log_err(format!("Không thể kiểm tra tác động khôi phục: {}", e)),
            }
        }
    }

    if let Some((tx_id, new_note)) = save_note_req {
        if let Some(root) = app.project_root.clone() {
            match update_transaction_note(&root, &tx_id, &new_note) {
                Ok(()) => {
                    app.tx_note_edit_id = None;
                    app.refresh_history();
                    app.log_ok("Đã cập nhật ghi chú nhật ký cho mốc lịch sử.");
                }
                Err(e) => app.log_err(format!("Không thể lưu ghi chú: {}", e)),
            }
        }
    }

    draw_confirm_rewind_window(app, ctx, p);
    draw_confirm_single_restore_window(app, ctx, p);
}

fn compute_tx_hunk_row(app: &SmartPatchApp) -> Option<usize> {
    match app.tx_diff_mode {
        DiffViewMode::Unified => app.tx_diff_hunks.get(app.tx_hunk_cursor).copied(),
        DiffViewMode::SideBySide => app
            .tx_diff_sbs
            .iter()
            .enumerate()
            .filter(|(_, r)| r.is_hunk)
            .nth(app.tx_hunk_cursor)
            .map(|(i, _)| i),
    }
}

fn draw_confirm_rewind_window(app: &mut SmartPatchApp, ctx: &egui::Context, p: &StudioPalette) {
    let Some((tx_id, seq, before_target)) = app.pending_rewind.clone() else {
        return;
    };

    let mut keep_open = true;
    let mut execute = false;
    let mut cancel_clicked = false;

    egui::Window::new("Xem Trước Tác Động & Xác Nhận Khôi Phục")
        .open(&mut keep_open)
        .collapsible(false)
        .resizable(true)
        .default_size([560.0, 400.0])
        .show(ctx, |ui| {
            let desc = if before_target {
                format!(
                    "Hoàn tác toàn bộ các mốc mới hơn VÀ hoàn tác cả Mốc #{}.\nMã nguồn sẽ quay về trạng thái ngay TRƯỚC Mốc #{}.",
                    seq, seq
                )
            } else {
                format!(
                    "Đưa dự án về đúng trạng thái ngay SAU Mốc #{}.\nCác mốc phát sinh sau Mốc #{} sẽ được hoàn tác.",
                    seq, seq
                )
            };
            ui.label(egui::RichText::new(desc).color(p.text_primary));
            ui.add_space(8.0);

            if let Some(impact) = &app.pending_rewind_impact {
                card_frame(p).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        status_pill(
                            ui,
                            &format!("{} mốc bị hoàn tác", impact.affected_milestones),
                            p.warning,
                            p.warning_bg,
                        );
                        status_pill(
                            ui,
                            &format!("{} file ghi lại", impact.files_to_restore.len()),
                            p.accent,
                            p.accent_bg,
                        );
                        status_pill(
                            ui,
                            &format!("{} file sẽ xóa", impact.files_to_delete.len()),
                            p.danger,
                            p.danger_bg,
                        );
                    });

                    if !impact.externally_modified.is_empty() {
                        ui.add_space(6.0);
                        status_pill(
                            ui,
                            &format!(
                                "CẢNH BÁO: {} file đã bị sửa ngoài app trên đĩa",
                                impact.externally_modified.len()
                            ),
                            p.danger,
                            p.danger_bg,
                        );
                        for rel in &impact.externally_modified {
                            ui.label(
                                egui::RichText::new(format!("  ! {}", rel))
                                    .small()
                                    .monospace()
                                    .color(p.danger),
                            );
                        }
                    }

                    ui.add_space(6.0);
                    egui::ScrollArea::vertical()
                        .id_salt("rewind_impact_scroll")
                        .max_height(150.0)
                        .show(ui, |ui| {
                            for rel in &impact.files_to_restore {
                                ui.label(
                                    egui::RichText::new(format!("↺ Khôi phục: {}", rel))
                                        .small()
                                        .monospace()
                                        .color(p.text_secondary),
                                );
                            }
                            for rel in &impact.files_to_delete {
                                ui.label(
                                    egui::RichText::new(format!("✕ Xóa file phát sinh: {}", rel))
                                        .small()
                                        .monospace()
                                        .color(p.danger),
                                );
                            }
                        });
                });
            }

            ui.add_space(6.0);
            ui.checkbox(
                &mut app.rewind_create_safety_backup,
                "Tạo bản sao lưu an toàn (SafetySnapshots) trước khi khôi phục",
            );

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .add(cta_button("Xác Nhận Khôi Phục", true, p.danger, p))
                    .clicked()
                {
                    execute = true;
                }
                if ui.button("Hủy").clicked() {
                    cancel_clicked = true;
                }
            });
        });

    if execute {
        let safety_files = if app.rewind_create_safety_backup {
            app.pending_rewind_impact
                .as_ref()
                .map(|imp| {
                    let mut all = imp.files_to_restore.clone();
                    all.extend(imp.files_to_delete.iter().cloned());
                    all.extend(imp.externally_modified.iter().cloned());
                    all.sort();
                    all.dedup();
                    all
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        app.pending_rewind = None;
        app.pending_rewind_impact = None;
        app.spawn_rewind(ctx, tx_id, seq, before_target, safety_files);
    } else if !keep_open || cancel_clicked {
        app.pending_rewind = None;
        app.pending_rewind_impact = None;
    }
}

fn draw_confirm_single_restore_window(
    app: &mut SmartPatchApp,
    ctx: &egui::Context,
    p: &StudioPalette,
) {
    let Some((tx_id, seq, rel_path, before_change)) = app.pending_single_restore.clone() else {
        return;
    };

    let mut keep_open = true;
    let mut execute = false;
    let mut cancel_clicked = false;

    egui::Window::new("Xác Nhận Khôi Phục Riêng 1 File")
        .open(&mut keep_open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            let phase = if before_change { "TRƯỚC" } else { "SAU" };
            ui.label(
                egui::RichText::new(format!(
                    "Ghi đè riêng file `{}` về đúng trạng thái {} Mốc #{}?\n\
                     (Các mốc lịch sử #N và những file khác trong dự án sẽ được giữ nguyên.)",
                    rel_path, phase, seq
                ))
                .color(p.text_primary),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .add(cta_button("Khôi Phục File Này", true, p.accent, p))
                    .clicked()
                {
                    execute = true;
                }
                if ui.button("Hủy").clicked() {
                    cancel_clicked = true;
                }
            });
        });

    if execute {
        if let Some(root) = app.project_root.clone() {
            match restore_single_file_from_tx(&root, &tx_id, &rel_path, before_change) {
                Ok(msg) => {
                    app.log_ok(msg);
                    app.invalidate_tx_diff_cache();
                    app.spawn_rescan(ctx, true);
                }
                Err(e) => app.log_err(format!("Lỗi khôi phục file: {}", e)),
            }
        }
        app.pending_single_restore = None;
    } else if !keep_open || cancel_clicked {
        app.pending_single_restore = None;
    }
}
