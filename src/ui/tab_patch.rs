use eframe::egui;

use crate::core::healer::read_file_safely;
use crate::core::models::format_bytes;
use crate::core::patch_engine::{
    build_ai_fix_prompt, generate_unified_diff, rebuild_item_from_blocks,
    scan_payload_against_project,
};

use super::app::SmartPatchApp;
use super::theme::{
    card_frame, cta_button, patch_status_colors, render_cached_diff, status_pill, subcard_frame,
    DiffViewMode, StudioPalette,
};

pub fn paste_new_block(app: &mut SmartPatchApp) {
    let Some(clip) = app.read_from_clipboard() else {
        return;
    };
    app.pasted_blocks = vec![clip.trim().to_string()];
    rescan_payload(app);
}

pub fn append_next_block(app: &mut SmartPatchApp) {
    let Some(clip) = app.read_from_clipboard() else {
        return;
    };
    let clean = clip.trim().to_string();
    if app.pasted_blocks.iter().any(|b| b == &clean) {
        app.log_warn("Block này đã tồn tại trong hàng đợi cộng dồn.");
        return;
    }
    app.pasted_blocks.push(clean);
    let cnt = app.pasted_blocks.len();
    app.log_info(format!("Đã cộng dồn Block #{} vào hàng đợi review.", cnt));
    rescan_payload(app);
}

pub fn rescan_payload(app: &mut SmartPatchApp) {
    let Some(root) = app.project_root.clone() else {
        return;
    };
    let combined = app.pasted_blocks.join("\n\n");
    app.raw_payload = combined.clone();
    app.patch_hunk_cursor = 0;
    app.patch_scroll_to_row = None;

    if combined.trim().is_empty() {
        app.restore_items.clear();
        app.selected_patch_idx = None;
        app.diff_popout_idx = None;
        return;
    }

    let (items, fixes, warnings) = scan_payload_against_project(&root, &combined);
    let failed_cnt = items.iter().filter(|i| i.status.is_failed()).count();
    app.restore_items = items;
    app.diff_popout_idx = None;
    app.selected_patch_idx = if app.restore_items.is_empty() {
        None
    } else {
        Some(0)
    };

    for w in warnings {
        app.log_warn(w);
    }
    if fixes > 0 {
        app.log_info(format!(
            "Auto-Heal: Đã tự sửa {} lỗi định dạng thẻ giao thức.",
            fixes
        ));
    }
    if failed_cnt > 0 {
        app.log_warn(format!(
            "Đã quét {} Block → {} file ({} file cần AI sửa lại).",
            app.pasted_blocks.len(),
            app.restore_items.len(),
            failed_cnt
        ));
    } else {
        app.log_ok(format!(
            "Đã quét {} Block → {} file sẵn sàng review.",
            app.pasted_blocks.len(),
            app.restore_items.len()
        ));
    }
}

fn handle_dropped_files(app: &mut SmartPatchApp, ctx: &egui::Context) {
    let dropped = ctx.input(|i| i.raw.dropped_files.clone());
    if dropped.is_empty() {
        return;
    }
    let mut added = 0usize;
    for df in dropped {
        let text = if let Some(path) = df.path {
            read_file_safely(&path)
        } else if let Some(bytes) = df.bytes {
            String::from_utf8(bytes.to_vec()).ok()
        } else {
            None
        };
        if let Some(t) = text {
            let clean = t.trim().to_string();
            if !clean.is_empty() && !app.pasted_blocks.iter().any(|b| b == &clean) {
                app.pasted_blocks.push(clean);
                added += 1;
            }
        }
    }
    if added > 0 {
        app.log_info(format!("Đã nhận {} file kéo thả vào hàng đợi.", added));
        rescan_payload(app);
    }
}

pub fn render(app: &mut SmartPatchApp, ctx: &egui::Context, ui: &mut egui::Ui, p: &StudioPalette) {
    handle_dropped_files(app, ctx);

    let mut remove_block_idx: Option<usize> = None;
    let mut copy_all_fix = false;
    let is_busy = app.bg_rx.is_some();

    // Focused Action Strip
    card_frame(p).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(cta_button("Dán Mới (Ctrl+V)", true, p.accent, p))
                .clicked()
            {
                paste_new_block(app);
            }
            if ui
                .button("+ Cộng Dồn (Ctrl+Shift+A)")
                .on_hover_text("Ghép thêm block code tiếp theo nếu AI chia thành nhiều phần")
                .clicked()
            {
                append_next_block(app);
            }
            if ui
                .selectable_label(app.show_raw_drawer, "Sửa Text AI")
                .clicked()
            {
                app.show_raw_drawer = !app.show_raw_drawer;
                if app.show_raw_drawer {
                    app.raw_editor_buf = app.raw_payload.clone();
                }
            }
            if ui
                .add_enabled(!app.pasted_blocks.is_empty(), egui::Button::new("Xóa Hàng Đợi"))
                .clicked()
            {
                app.pasted_blocks.clear();
                app.raw_payload.clear();
                app.restore_items.clear();
                app.selected_patch_idx = None;
                app.diff_popout_idx = None;
                app.show_raw_drawer = false;
                app.log_info("Đã xóa hàng đợi dán tạm.");
            }

            if !app.restore_items.is_empty() {
                ui.separator();
                ui.add(
                    egui::TextEdit::singleline(&mut app.patch_search)
                        .hint_text("Lọc theo tên file...")
                        .desired_width(150.0),
                );
                if !app.patch_search.is_empty() && ui.small_button("×").clicked() {
                    app.patch_search.clear();
                }
            }

            let selected_count = app
                .restore_items
                .iter()
                .filter(|it| it.selected && it.status.allow_apply())
                .count();
            let next_seq = app
                .transactions
                .first()
                .map(|t| t.sequence_number + 1)
                .unwrap_or(1);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let can_apply = selected_count > 0 && !is_busy;
                let apply_btn = cta_button(
                    &format!("ÁP DỤNG {} FILE (MỐC #{})", selected_count, next_seq),
                    can_apply,
                    p.success,
                    p,
                );
                if ui.add_enabled(can_apply, apply_btn).clicked() {
                    app.spawn_commit(ctx);
                }

                if !app.restore_items.is_empty() {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.commit_note)
                            .hint_text("Ghi chú mốc (VD: Sửa UI Diff)...")
                            .desired_width(210.0),
                    );
                }
            });
        });

        // Queue Chips + Quick Selection Controls (only shown when payload exists)
        if !app.pasted_blocks.is_empty() || !app.restore_items.is_empty() {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if !app.pasted_blocks.is_empty() {
                    ui.label(
                        egui::RichText::new("Hàng đợi:")
                            .small()
                            .strong()
                            .color(p.text_muted),
                    );
                    for (i, blk) in app.pasted_blocks.iter().enumerate() {
                        egui::Frame::default()
                            .fill(p.teal_bg)
                            .stroke(egui::Stroke::new(1.0_f32, p.teal.gamma_multiply(0.55)))
                            .rounding(egui::Rounding::same(12.0))
                            .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Block #{} ({})",
                                            i + 1,
                                            format_bytes(blk.len() as u64)
                                        ))
                                        .small()
                                        .strong()
                                        .color(p.teal),
                                    );
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("×")
                                                    .small()
                                                    .strong()
                                                    .color(p.danger),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_text("Xóa riêng Block này")
                                        .clicked()
                                    {
                                        remove_block_idx = Some(i);
                                    }
                                });
                            });
                    }
                }

                if !app.restore_items.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Bỏ chọn hết").clicked() {
                            for it in &mut app.restore_items {
                                it.selected = false;
                            }
                        }
                        if ui.small_button("An toàn + Review").clicked() {
                            for it in &mut app.restore_items {
                                it.selected = it.status.allow_apply();
                            }
                        }
                        if ui.small_button("Chọn an toàn").clicked() {
                            for it in &mut app.restore_items {
                                it.selected = it.status.auto_select();
                            }
                        }
                    });
                }
            });
        }

        // Inline Toggleable Raw Editor Drawer
        if app.show_raw_drawer {
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Chỉnh sửa trực tiếp văn bản AI:")
                        .small()
                        .strong()
                        .color(p.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(cta_button("Quét Lại Payload", true, p.accent, p))
                        .clicked()
                    {
                        let updated = app.raw_editor_buf.trim().to_string();
                        app.pasted_blocks = if updated.is_empty() {
                            Vec::new()
                        } else {
                            vec![updated]
                        };
                        app.show_raw_drawer = false;
                        rescan_payload(app);
                    }
                    if ui.button("Đóng").clicked() {
                        app.show_raw_drawer = false;
                    }
                });
            });
            egui::ScrollArea::vertical()
                .id_salt("inline_raw_drawer_scroll")
                .max_height(210.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut app.raw_editor_buf)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY)
                            .desired_rows(11),
                    );
                });
        }
    });

    if let Some(idx) = remove_block_idx {
        if idx < app.pasted_blocks.len() {
            app.pasted_blocks.remove(idx);
            app.log_info(format!("Đã gỡ Block #{} khỏi hàng đợi.", idx + 1));
            rescan_payload(app);
        }
    }

    // Calm Guided Error Banner when any file failed to match
    let failed_cnt = app
        .restore_items
        .iter()
        .filter(|i| i.status.is_failed())
        .count();
    if failed_cnt > 0 {
        ui.add_space(6.0);
        egui::Frame::default()
            .fill(p.danger_bg)
            .stroke(egui::Stroke::new(1.0_f32, p.danger.gamma_multiply(0.55)))
            .rounding(egui::Rounding::same(8.0))
            .inner_margin(egui::Margin::symmetric(12.0, 8.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    status_pill(ui, "CẦN AI SỬA LẠI CHỖ NÀY", p.danger, p.bg_panel);
                    ui.label(
                        egui::RichText::new(format!(
                            "Có {} file không khớp hoàn toàn với mã nguồn trên đĩa. Bấm nút bên phải để lấy prompt sửa chính xác gửi lại AI.",
                            failed_cnt
                        ))
                        .color(p.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(cta_button(
                                &format!("Copy AI Fix Prompt ({} file)", failed_cnt),
                                true,
                                p.danger,
                                p,
                            ))
                            .clicked()
                        {
                            copy_all_fix = true;
                        }
                    });
                });
            });
    }

    if copy_all_fix {
        let failed: Vec<_> = app
            .restore_items
            .iter()
            .filter(|i| i.status.is_failed())
            .collect();
        if !failed.is_empty() {
            let prompt = build_ai_fix_prompt(&failed);
            app.copy_to_clipboard(
                &prompt,
                &format!(
                    "Đã copy AI Fix Prompt cho {} file lỗi — hãy dán lại cho AI!",
                    failed.len()
                ),
            );
        }
    }

    ui.add_space(8.0);

    // Empty Dropzone or Split Review Workspace
    if app.restore_items.is_empty() {
        let drop_resp = card_frame(p)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add_space(48.0);
                ui.vertical_centered(|ui| {
                    status_pill(ui, "SẴN SÀNG NHẬN CODE TỪ AI", p.accent, p.accent_bg);
                    ui.add_space(12.0);
                    ui.label(
                        egui::RichText::new("Nhấn Ctrl+V, bấm vào đây, hoặc kéo thả file .txt/.md vào")
                            .size(17.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(
                            "• Copy phản hồi từ AI rồi bấm Ctrl+V để tự động kiểm tra & xem Diff ngay.\n\
                             • Nếu AI tách thành nhiều phần, dùng [+ Cộng Dồn (Ctrl+Shift+A)] để ghép nối tiếp.\n\
                             • Các dòng thêm/xóa và từng khối SEARCH/REPLACE đều có thể bật/tắt riêng trước khi Áp dụng.",
                        )
                        .color(p.text_muted),
                    );
                    ui.add_space(18.0);
                    if ui
                        .add(cta_button("Dán Từ Clipboard Ngay", true, p.accent, p))
                        .clicked()
                    {
                        paste_new_block(app);
                    }
                });
                ui.add_space(48.0);
            })
            .response
            .interact(egui::Sense::click());

        if drop_resp.clicked() {
            paste_new_block(app);
        }
    } else {
        let kw = app.patch_search.trim().to_lowercase();
        let mut copy_diff_for: Option<usize> = None;
        let mut copy_fix_for: Option<usize> = None;
        let mut rebuild_idx: Option<usize> = None;

        // Left Virtualized File List
        egui::SidePanel::left("patch_file_list_panel")
            .resizable(true)
            .default_width(390.0)
            .min_width(250.0)
            .max_width(580.0)
            .frame(egui::Frame::default().fill(p.bg_canvas))
            .show_inside(ui, |ui| {
                let filtered_indices: Vec<usize> = app
                    .restore_items
                    .iter()
                    .enumerate()
                    .filter(|(_, it)| kw.is_empty() || it.rel_path.to_lowercase().contains(&kw))
                    .map(|(i, _)| i)
                    .collect();

                ui.label(
                    egui::RichText::new(format!(
                        "Thay đổi ({}/{} file)",
                        filtered_indices.len(),
                        app.restore_items.len()
                    ))
                    .strong()
                    .color(p.text_secondary),
                );
                ui.add_space(4.0);

                let row_h = 68.0_f32;
                egui::ScrollArea::vertical()
                    .id_salt("patch_items_scroll")
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, filtered_indices.len(), |ui, range| {
                        for pos in range {
                            let idx = filtered_indices[pos];
                            let is_active = app.selected_patch_idx == Some(idx);
                            let item = &mut app.restore_items[idx];
                            let (fg, bg) = patch_status_colors(&item.status, p);
                            let stats = item.diff_stats;

                            let resp = subcard_frame(p, is_active)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let can_sel = item.status.allow_apply();
                                        ui.add_enabled(
                                            can_sel,
                                            egui::Checkbox::new(&mut item.selected, ""),
                                        );
                                        status_pill(ui, item.status.badge(), fg, bg);

                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if stats.removed > 0 {
                                                    ui.label(
                                                        egui::RichText::new(format!(
                                                            "-{}",
                                                            stats.removed
                                                        ))
                                                        .small()
                                                        .monospace()
                                                        .strong()
                                                        .color(p.danger),
                                                    );
                                                }
                                                if stats.added > 0 {
                                                    ui.label(
                                                        egui::RichText::new(format!(
                                                            "+{}",
                                                            stats.added
                                                        ))
                                                        .small()
                                                        .monospace()
                                                        .strong()
                                                        .color(p.success),
                                                    );
                                                }
                                                ui.label(
                                                    egui::RichText::new(format_bytes(
                                                        item.final_content.len() as u64,
                                                    ))
                                                    .small()
                                                    .color(p.text_muted),
                                                );
                                            },
                                        );
                                    });

                                    ui.label(
                                        egui::RichText::new(&item.rel_path)
                                            .monospace()
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    ui.label(
                                        egui::RichText::new(&item.note)
                                            .small()
                                            .color(p.text_muted),
                                    );
                                })
                                .response
                                .interact(egui::Sense::click());

                            if resp.clicked() {
                                app.selected_patch_idx = Some(idx);
                                app.patch_hunk_cursor = 0;
                                app.patch_scroll_to_row = None;
                            }
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            ui.add_space(4.0);
                        }
                    });
            });

        // Right Diff Inspector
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
                let Some(sel_idx) = app.selected_patch_idx else {
                    card_frame(p).show(ui, |ui| {
                        ui.label(
                            egui::RichText::new("Chọn một file bên trái để xem Diff chi tiết.")
                                .color(p.text_muted),
                        );
                    });
                    return;
                };
                if sel_idx >= app.restore_items.len() {
                    app.selected_patch_idx = None;
                    return;
                }

                let (status_badge, status_fg, status_bg, rel_path, stats, note, is_failed, hunk_count) = {
                    let it = &app.restore_items[sel_idx];
                    let (fg, bg) = patch_status_colors(&it.status, p);
                    (
                        it.status.badge(),
                        fg,
                        bg,
                        it.rel_path.clone(),
                        it.diff_stats,
                        it.note.clone(),
                        it.status.is_failed(),
                        it.hunk_indices.len(),
                    )
                };

                card_frame(p).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        status_pill(ui, status_badge, status_fg, status_bg);
                        ui.label(
                            egui::RichText::new(&rel_path)
                                .monospace()
                                .strong()
                                .size(14.5),
                        );
                        status_pill(
                            ui,
                            &format!("+{} / -{} dòng", stats.added, stats.removed),
                            p.text_secondary,
                            p.bg_elevated,
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Cửa sổ rộng").clicked() {
                                app.diff_popout_idx = Some(sel_idx);
                            }
                            if ui.small_button("Copy Diff").clicked() {
                                copy_diff_for = Some(sel_idx);
                            }
                            if is_failed
                                && ui
                                    .add(cta_button("Copy Prompt Sửa File", true, p.danger, p))
                                    .clicked()
                            {
                                copy_fix_for = Some(sel_idx);
                            }

                            ui.separator();
                            ui.selectable_value(
                                &mut app.patch_diff_mode,
                                DiffViewMode::SideBySide,
                                "Song song",
                            );
                            ui.selectable_value(
                                &mut app.patch_diff_mode,
                                DiffViewMode::Unified,
                                "Gộp dọc",
                            );

                            if hunk_count > 0 {
                                ui.separator();
                                if ui.small_button("Hunk sau ▼").clicked() {
                                    app.patch_hunk_cursor =
                                        (app.patch_hunk_cursor + 1) % hunk_count;
                                    app.patch_scroll_to_row = compute_hunk_target_row(
                                        &app.restore_items[sel_idx],
                                        app.patch_diff_mode,
                                        app.patch_hunk_cursor,
                                    );
                                }
                                if ui.small_button("▲ Hunk trước").clicked() {
                                    app.patch_hunk_cursor = if app.patch_hunk_cursor == 0 {
                                        hunk_count - 1
                                    } else {
                                        app.patch_hunk_cursor - 1
                                    };
                                    app.patch_scroll_to_row = compute_hunk_target_row(
                                        &app.restore_items[sel_idx],
                                        app.patch_diff_mode,
                                        app.patch_hunk_cursor,
                                    );
                                }
                            }
                        });
                    });

                    ui.add_space(2.0);
                    ui.label(egui::RichText::new(&note).small().color(p.text_secondary));

                    // Per-block toggleable SEARCH/REPLACE list
                    let has_blocks = !app.restore_items[sel_idx].block_results.is_empty();
                    if has_blocks {
                        ui.add_space(5.0);
                        let block_len = app.restore_items[sel_idx].block_results.len();
                        egui::CollapsingHeader::new(
                            egui::RichText::new(format!(
                                "Chi tiết {} khối SEARCH/REPLACE (có thể bật/tắt từng khối)",
                                block_len
                            ))
                            .small()
                            .strong()
                            .color(p.accent),
                        )
                        .id_salt(("patch_blocks_hdr", sel_idx))
                        .default_open(is_failed || block_len <= 3)
                        .show(ui, |ui| {
                            let item = &mut app.restore_items[sel_idx];
                            for br in &mut item.block_results {
                                let (bfg, bbg) = patch_status_colors(&br.status, p);
                                ui.horizontal_wrapped(|ui| {
                                    let can_toggle = !br.status.is_failed();
                                    if ui
                                        .add_enabled(
                                            can_toggle,
                                            egui::Checkbox::new(&mut br.enabled, ""),
                                        )
                                        .changed()
                                    {
                                        rebuild_idx = Some(sel_idx);
                                    }
                                    status_pill(
                                        ui,
                                        &format!("#{} {}", br.block_index, br.status.badge()),
                                        bfg,
                                        bbg,
                                    );
                                    let loc = if br.matched_line_start > 0 {
                                        format!(
                                            "[Dòng {}-{} • Algo {}] ",
                                            br.matched_line_start, br.matched_line_end, br.algo_used
                                        )
                                    } else {
                                        String::new()
                                    };
                                    ui.label(
                                        egui::RichText::new(format!("{}{}", loc, br.detail))
                                            .small()
                                            .color(p.text_secondary),
                                    );
                                });
                            }
                        });
                    }
                });

                ui.add_space(6.0);

                let item_ref = &app.restore_items[sel_idx];
                render_cached_diff(
                    ui,
                    p,
                    &item_ref.cached_diff,
                    &item_ref.cached_sbs,
                    app.patch_diff_mode,
                    "inline_patch_diff_scroll",
                    app.patch_scroll_to_row.take(),
                );
            });

        if let Some(idx) = rebuild_idx {
            if let Some(it) = app.restore_items.get_mut(idx) {
                rebuild_item_from_blocks(it);
                it.selected = it.status.auto_select();
            }
        }

        if let Some(i) = copy_diff_for {
            if let Some(it) = app.restore_items.get(i) {
                let txt =
                    generate_unified_diff(&it.rel_path, &it.original_content, &it.final_content);
                if txt.is_empty() {
                    app.log_info("File không có khác biệt nào để copy Diff.");
                } else {
                    let msg = format!("Đã copy Unified Diff của {}.", it.rel_path);
                    app.copy_to_clipboard(&txt, &msg);
                }
            }
        }

        if let Some(i) = copy_fix_for {
            if let Some(it) = app.restore_items.get(i) {
                let prompt = build_ai_fix_prompt(&[it]);
                let msg = format!(
                    "Đã copy AI Fix Prompt cho {} — dán lại cho AI để nhận bản vá chuẩn!",
                    it.rel_path
                );
                app.copy_to_clipboard(&prompt, &msg);
            }
        }
    }

    draw_diff_popout_window(app, ctx, p);
}

fn compute_hunk_target_row(
    item: &crate::core::models::RestoreItem,
    mode: DiffViewMode,
    cursor: usize,
) -> Option<usize> {
    match mode {
        DiffViewMode::Unified => item.hunk_indices.get(cursor).copied(),
        DiffViewMode::SideBySide => item
            .cached_sbs
            .iter()
            .enumerate()
            .filter(|(_, r)| r.is_hunk)
            .nth(cursor)
            .map(|(i, _)| i),
    }
}

fn draw_diff_popout_window(app: &mut SmartPatchApp, ctx: &egui::Context, p: &StudioPalette) {
    let Some(idx) = app.diff_popout_idx else {
        return;
    };
    let Some(item) = app.restore_items.get(idx) else {
        app.diff_popout_idx = None;
        return;
    };

    let (fg, bg) = patch_status_colors(&item.status, p);
    let mut is_open = true;
    egui::Window::new(format!("Xem Diff Rộng — {}", item.rel_path))
        .open(&mut is_open)
        .default_size([1060.0, 680.0])
        .resizable(true)
        .show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                status_pill(ui, item.status.badge(), fg, bg);
                ui.label(egui::RichText::new(&item.note).color(p.text_secondary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.selectable_value(
                        &mut app.patch_diff_mode,
                        DiffViewMode::SideBySide,
                        "Song song",
                    );
                    ui.selectable_value(
                        &mut app.patch_diff_mode,
                        DiffViewMode::Unified,
                        "Gộp dọc",
                    );
                });
            });
            ui.add_space(6.0);
            render_cached_diff(
                ui,
                p,
                &item.cached_diff,
                &item.cached_sbs,
                app.patch_diff_mode,
                "popout_diff_viewer_scroll",
                None,
            );
        });

    if !is_open {
        app.diff_popout_idx = None;
    }
}
