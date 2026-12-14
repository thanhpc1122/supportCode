use eframe::egui;
use std::collections::{BTreeMap, HashSet};

use crate::core::bundler::{
    build_file_tree, build_single_bundle_text, bundle_selected_files, match_files_by_path_queries,
    match_files_with_disk_fallback, matches_folder_rules, normalize_folder_rule, save_app_config,
};
use crate::core::healer::read_file_safely;
use crate::core::models::{estimate_tokens, format_bytes, format_tokens};
use crate::core::skeleton::is_outline_supported_ext;

use super::app::{BundleSort, SmartPatchApp};
use super::theme::{
    card_frame, cta_button, draw_health_bar, ext_badge_color, status_pill, LogLevel, StudioPalette,
};

#[derive(Default)]
struct TreeNode {
    dirs: BTreeMap<String, TreeNode>,
    files: Vec<usize>,
}

fn build_tree(visible: &[usize], files: &[crate::core::models::FileEntry]) -> TreeNode {
    let mut root = TreeNode::default();
    for &idx in visible {
        let parts: Vec<&str> = files[idx].rel_path.split('/').collect();
        let mut cur = &mut root;
        if parts.len() > 1 {
            for seg in &parts[..parts.len() - 1] {
                cur = cur.dirs.entry((*seg).to_string()).or_default();
            }
        }
        cur.files.push(idx);
    }
    root
}

fn collect_tree_stats(node: &TreeNode, files: &[crate::core::models::FileEntry]) -> (usize, usize, u64) {
    let mut sel = 0usize;
    let mut tot = 0usize;
    let mut bytes = 0u64;
    for &idx in &node.files {
        tot += 1;
        bytes += files[idx].size;
        if files[idx].selected {
            sel += 1;
        }
    }
    for child in node.dirs.values() {
        let (cs, ct, cb) = collect_tree_stats(child, files);
        sel += cs;
        tot += ct;
        bytes += cb;
    }
    (sel, tot, bytes)
}

fn collect_subtree_indices(node: &TreeNode, out: &mut Vec<usize>) {
    out.extend_from_slice(&node.files);
    for child in node.dirs.values() {
        collect_subtree_indices(child, out);
    }
}

pub fn render(app: &mut SmartPatchApp, ctx: &egui::Context, ui: &mut egui::Ui, p: &StudioPalette) {
    app.ensure_bundle_cache();

    let sel_cnt = app.cached_selected_count;
    let sel_bytes = app.cached_selected_bytes;
    let outline_cnt = app.cached_outline_count;
    let outline_bytes = app.cached_outline_bytes;
    let total_bytes = sel_bytes + outline_bytes;
    let est_tokens = estimate_tokens(total_bytes);
    let can_export = sel_cnt > 0 || outline_cnt > 0;
    let max_file_size = app.cached_max_file_size;

    let (budget_label, budget_fg, budget_bg) = if !can_export {
        ("Chưa chọn file", p.text_muted, p.bg_elevated)
    } else if est_tokens <= 32_000 {
        ("Nhẹ & Sắc nét", p.success, p.success_bg)
    } else if est_tokens <= 80_000 {
        ("Vừa phải", p.warning, p.warning_bg)
    } else {
        ("Ngữ cảnh nặng", p.danger, p.danger_bg)
    };
    let budget_ratio = (est_tokens as f32 / 100_000.0).clamp(0.0, 1.0);

    let mut need_invalidate = false;
    let mut need_rescan = false;

    // Compact 2-Strip Studio Header
    card_frame(p).show(ui, |ui| {
        // Strip 1: Token Budget & Export Actions
        ui.horizontal_wrapped(|ui| {
            status_pill(
                ui,
                &format!("{}/{} file", sel_cnt, app.files.len()),
                p.accent,
                p.accent_bg,
            );
            if outline_cnt > 0 {
                status_pill(
                    ui,
                    &format!("Outline: {} file ({})", outline_cnt, format_bytes(outline_bytes)),
                    p.teal,
                    p.teal_bg,
                );
            }
            status_pill(ui, &format_bytes(total_bytes), p.text_primary, p.bg_elevated);
            status_pill(
                ui,
                &format!("{} • {}", format_tokens(est_tokens), budget_label),
                budget_fg,
                budget_bg,
            );
            draw_health_bar(ui, budget_ratio, budget_fg, p, 110.0);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        can_export,
                        cta_button("Xuất WWtxt/", can_export, p.accent, p),
                    )
                    .clicked()
                {
                    if let Some(root) = app.project_root.clone() {
                        let sel: Vec<_> = app.files.iter().filter(|f| f.selected).collect();
                        let outlines: Vec<_> = app
                            .files
                            .iter()
                            .filter(|f| {
                                !f.selected
                                    && f.outline_selected
                                    && is_outline_supported_ext(&f.extension)
                            })
                            .collect();
                        match bundle_selected_files(
                            &root,
                            &sel,
                            &outlines,
                            app.config.max_bundle_kb,
                            app.config.include_handoff,
                        ) {
                            Ok(created) => {
                                let out_note = if outlines.is_empty() {
                                    String::new()
                                } else {
                                    format!(" + {} outline", outlines.len())
                                };
                                app.push_toast(
                                    LogLevel::Success,
                                    format!(
                                        "Đã xuất {} file{} ({}) → WWtxt/{}",
                                        sel.len(),
                                        out_note,
                                        format_tokens(est_tokens),
                                        created.join(", ")
                                    ),
                                    Some("Mở WWtxt/".into()),
                                    true,
                                );
                            }
                            Err(e) => app.log_err(format!("Lỗi gộp file: {}", e)),
                        }
                    }
                }

                if ui
                    .add_enabled(
                        can_export,
                        cta_button("Copy Bundle", can_export, p.success, p),
                    )
                    .clicked()
                {
                    if let Some(root) = app.project_root.clone() {
                        let sel: Vec<_> = app.files.iter().filter(|f| f.selected).collect();
                        let outlines: Vec<_> = app
                            .files
                            .iter()
                            .filter(|f| {
                                !f.selected
                                    && f.outline_selected
                                    && is_outline_supported_ext(&f.extension)
                            })
                            .collect();
                        match build_single_bundle_text(
                            &root,
                            &sel,
                            &outlines,
                            app.config.include_handoff,
                        ) {
                            Ok(text) => {
                                let tokens = estimate_tokens(text.len() as u64);
                                let out_note = if outlines.is_empty() {
                                    String::new()
                                } else {
                                    format!(" + {} outline", outlines.len())
                                };
                                app.copy_to_clipboard(
                                    &text,
                                    &format!(
                                        "Đã copy {} file{} ({}, {}) vào Clipboard.",
                                        sel.len(),
                                        out_note,
                                        format_bytes(text.len() as u64),
                                        format_tokens(tokens)
                                    ),
                                );
                            }
                            Err(e) => app.log_err(e),
                        }
                    }
                }

                if ui.button("Copy Tree").clicked() {
                    if let Some(root) = app.project_root.clone() {
                        let sel: Vec<_> = app.files.iter().filter(|f| f.selected).collect();
                        if sel.is_empty() {
                            app.log_warn("Chưa chọn file nào để copy Tree.");
                        } else {
                            let tree = build_file_tree(&root, &sel);
                            app.copy_to_clipboard(
                                &tree,
                                &format!("Đã copy cây thư mục ({} file đang chọn).", sel.len()),
                            );
                        }
                    }
                }
            });
        });

        ui.separator();

        // Strip 2: Search, View Mode & Clean Filter Popovers
        ui.horizontal_wrapped(|ui| {
            let search_resp = ui.add(
                egui::TextEdit::singleline(&mut app.bundle_search)
                    .hint_text("Tìm đường dẫn hoặc tên file...")
                    .desired_width(210.0),
            );
            if search_resp.changed() {
                need_invalidate = true;
            }
            if !app.bundle_search.is_empty() && ui.small_button("×").clicked() {
                app.bundle_search.clear();
                need_invalidate = true;
            }

            if ui
                .checkbox(&mut app.only_selected_bundle, "Chỉ đang chọn")
                .changed()
            {
                need_invalidate = true;
            }

            let prev_sort = app.bundle_sort;
            egui::ComboBox::from_id_salt("bundle_sort_combo")
                .width(105.0)
                .selected_text(match app.bundle_sort {
                    BundleSort::PathAsc => "Sắp xếp: A→Z",
                    BundleSort::SizeDesc => "Nặng nhất",
                    BundleSort::SelectedFirst => "Đang chọn",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut app.bundle_sort, BundleSort::PathAsc, "Đường dẫn A→Z");
                    ui.selectable_value(&mut app.bundle_sort, BundleSort::SizeDesc, "Nặng nhất");
                    ui.selectable_value(
                        &mut app.bundle_sort,
                        BundleSort::SelectedFirst,
                        "Đang chọn lên đầu",
                    );
                });
            if app.bundle_sort != prev_sort {
                need_invalidate = true;
            }

            ui.selectable_value(&mut app.tree_view_mode, true, "Cây thư mục");
            ui.selectable_value(&mut app.tree_view_mode, false, "Danh sách phẳng");

            ui.separator();

            // Quick Selection Popover
            ui.menu_button("Chọn nhanh ▾", |ui| {
                if ui.button("Chọn tất cả").clicked() {
                    for f in &mut app.files {
                        f.selected = true;
                    }
                    need_invalidate = true;
                    ui.close_menu();
                }
                if ui.button("Bỏ chọn tất cả").clicked() {
                    for f in &mut app.files {
                        f.selected = false;
                    }
                    need_invalidate = true;
                    ui.close_menu();
                }
                if ui.button("Đảo ngược lựa chọn").clicked() {
                    for f in &mut app.files {
                        f.selected = !f.selected;
                    }
                    need_invalidate = true;
                    ui.close_menu();
                }
                if let Some(latest_tx) = app.transactions.first() {
                    ui.separator();
                    if ui
                        .button(format!("Chỉ chọn file vừa vá (#{})", latest_tx.sequence_number))
                        .clicked()
                    {
                        let touched: HashSet<String> = latest_tx
                            .files
                            .iter()
                            .map(|f| f.rel_path.to_lowercase())
                            .collect();
                        let mut hit = 0usize;
                        for f in &mut app.files {
                            f.selected = touched.contains(&f.rel_path.to_lowercase());
                            if f.selected {
                                hit += 1;
                            }
                        }
                        need_invalidate = true;
                        app.log_ok(format!(
                            "Đã chọn {} file liên quan tới Lần #{}.",
                            hit, latest_tx.sequence_number
                        ));
                        ui.close_menu();
                    }
                }
            });

            if ui
                .button("Chọn theo Path...")
                .on_hover_text("Dán danh sách đường dẫn hoặc tên file để chọn nhanh (hỗ trợ cả file ngoài bộ lọc)")
                .clicked()
            {
                app.show_path_selector = true;
            }

            let outline_btn_label = if outline_cnt > 0 {
                format!("File Liên Quan (Chỉ Hàm: {})...", outline_cnt)
            } else {
                "File Liên Quan (Chỉ Hàm)...".to_string()
            };
            let outline_btn = if outline_cnt > 0 {
                egui::Button::new(egui::RichText::new(outline_btn_label).strong().color(p.teal))
                    .fill(p.teal_bg)
                    .stroke(egui::Stroke::new(1.0_f32, p.teal.gamma_multiply(0.6)))
            } else {
                egui::Button::new(outline_btn_label)
            };
            if ui
                .add(outline_btn)
                .on_hover_text("Chọn các file code liên quan chỉ trích xuất tên hàm/class/type/IPC để tiết kiệm token")
                .clicked()
            {
                app.show_outline_selector = true;
            }

            // Filter & Project Rules Popover
            ui.menu_button("Bộ lọc & Quy tắc ▾", |ui| {
                ui.set_min_width(310.0);
                let mut rules = app.cached_rules.clone();
                let mut rules_changed = false;
                let mut cfg_changed = false;

                ui.label(egui::RichText::new("Tùy chọn quét dự án").strong());
                if ui
                    .checkbox(&mut rules.respect_gitignore, "Tự động bỏ qua theo .gitignore")
                    .changed()
                {
                    rules_changed = true;
                    need_rescan = true;
                }

                ui.horizontal(|ui| {
                    ui.label("Bỏ tick mặc định file > (KB):");
                    if ui
                        .add(
                            egui::DragValue::new(&mut rules.large_file_auto_exclude_kb)
                                .range(0..=5000)
                                .speed(10),
                        )
                        .changed()
                    {
                        rules_changed = true;
                    }
                });

                ui.horizontal(|ui| {
                    ui.label("Đuôi mở rộng thêm:");
                    ui.add(
                        egui::TextEdit::singleline(&mut app.extra_ext_input)
                            .hint_text(".env, .txt, .lock")
                            .desired_width(140.0),
                    );
                    if ui.small_button("Lưu").clicked() {
                        rules.extra_extensions = app
                            .extra_ext_input
                            .split([',', ';', ' '])
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        rules_changed = true;
                        need_rescan = true;
                    }
                });

                if ui.button("Quản lý Folder loại trừ...").clicked() {
                    app.show_folder_exclusion = true;
                    ui.close_menu();
                }

                ui.separator();
                ui.label(egui::RichText::new("Tùy chọn xuất Bundle").strong());
                ui.horizontal(|ui| {
                    ui.label("Max KB mỗi file WWtxt:");
                    if ui
                        .add(
                            egui::DragValue::new(&mut app.config.max_bundle_kb)
                                .range(50..=5000)
                                .speed(10),
                        )
                        .changed()
                    {
                        cfg_changed = true;
                    }
                });
                if ui
                    .checkbox(&mut app.config.include_handoff, "Kèm lịch sử Handoff cho AI")
                    .changed()
                {
                    cfg_changed = true;
                }

                if rules_changed {
                    app.save_current_rules(rules.clone());
                }
                if cfg_changed {
                    save_app_config(&app.config);
                }

                ui.separator();
                ui.label(egui::RichText::new("Lọc nhanh theo đuôi file").strong());
                let ext_counts = app.cached_ext_counts.clone();
                let mut toggled_ext: Option<(String, bool)> = None;
                egui::ScrollArea::vertical()
                    .id_salt("ext_popover_scroll")
                    .max_height(180.0)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (ext, cnt, active) in ext_counts {
                                let mut checked = active;
                                let ext_clr = ext_badge_color(&ext, p);
                                if ui
                                    .checkbox(
                                        &mut checked,
                                        egui::RichText::new(format!("{} ({})", ext, cnt))
                                            .small()
                                            .color(if active { ext_clr } else { p.text_muted }),
                                    )
                                    .changed()
                                {
                                    toggled_ext = Some((ext, checked));
                                }
                            }
                        });
                    });

                if let Some((ext_name, new_state)) = toggled_ext {
                    let mut next_rules = app.cached_rules.clone();
                    for f in &mut app.files {
                        if f.extension == ext_name {
                            if new_state
                                && matches_folder_rules(&f.rel_path, &next_rules.excluded_folders)
                            {
                                continue;
                            }
                            f.selected = new_state;
                        }
                    }
                    let mut dis: HashSet<String> =
                        next_rules.disabled_extensions.into_iter().collect();
                    if new_state {
                        dis.remove(&ext_name);
                    } else {
                        dis.insert(ext_name);
                    }
                    next_rules.disabled_extensions = dis.into_iter().collect();
                    next_rules.disabled_extensions.sort();
                    app.save_current_rules(next_rules);
                    need_invalidate = true;
                }
            });

            // Presets Popover
            ui.menu_button(
                format!("Preset ({}) ▾", app.cached_rules.presets.len()),
                |ui| {
                    ui.set_min_width(240.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut app.preset_name_input)
                                .hint_text("Tên preset mới...")
                                .desired_width(145.0),
                        );
                        if ui
                            .add_enabled(
                                sel_cnt > 0 && !app.preset_name_input.trim().is_empty(),
                                egui::Button::new("+ Lưu"),
                            )
                            .clicked()
                        {
                            let name = app.preset_name_input.trim().to_string();
                            let paths: Vec<String> = app
                                .files
                                .iter()
                                .filter(|f| f.selected)
                                .map(|f| f.rel_path.clone())
                                .collect();
                            let mut next_rules = app.cached_rules.clone();
                            next_rules.presets.insert(name.clone(), paths.clone());
                            app.save_current_rules(next_rules);
                            app.preset_name_input.clear();
                            app.log_ok(format!("Đã lưu preset \"{}\" ({} file).", name, paths.len()));
                        }
                    });

                    if !app.cached_rules.presets.is_empty() {
                        ui.separator();
                        let presets_clone = app.cached_rules.presets.clone();
                        let mut apply_name: Option<String> = None;
                        let mut del_name: Option<String> = None;
                        for (name, paths) in &presets_clone {
                            ui.horizontal(|ui| {
                                if ui
                                    .button(format!("{} ({})", name, paths.len()))
                                    .clicked()
                                {
                                    apply_name = Some(name.clone());
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button(
                                                egui::RichText::new("×").color(p.danger),
                                            )
                                            .clicked()
                                        {
                                            del_name = Some(name.clone());
                                        }
                                    },
                                );
                            });
                        }
                        if let Some(name) = apply_name {
                            if let Some(paths) = presets_clone.get(&name) {
                                let set: HashSet<String> =
                                    paths.iter().map(|s| s.to_lowercase()).collect();
                                let mut hit = 0usize;
                                for f in &mut app.files {
                                    f.selected = set.contains(&f.rel_path.to_lowercase());
                                    if f.selected {
                                        hit += 1;
                                    }
                                }
                                need_invalidate = true;
                                app.log_ok(format!("Đã nạp preset \"{}\" ({} file).", name, hit));
                                ui.close_menu();
                            }
                        } else if let Some(name) = del_name {
                            let mut next_rules = app.cached_rules.clone();
                            next_rules.presets.remove(&name);
                            app.save_current_rules(next_rules);
                            app.log_info(format!("Đã xóa preset \"{}\".", name));
                        }
                    }
                },
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut app.show_file_preview, "Xem trước file");
            });
        });
    });

    ui.add_space(8.0);

    // Optional Right-Side Quick File Preview Panel
    if app.show_file_preview {
        egui::SidePanel::right("bundle_file_preview_panel")
            .resizable(true)
            .default_width(430.0)
            .min_width(280.0)
            .max_width(680.0)
            .frame(egui::Frame::default().fill(p.bg_canvas))
            .show_inside(ui, |ui| {
                card_frame(p).show(ui, |ui| {
                    if let Some(rel) = &app.bundle_preview_rel {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(rel)
                                    .monospace()
                                    .strong()
                                    .color(p.accent),
                            );
                            status_pill(
                                ui,
                                &format!("{} dòng", app.bundle_preview_lines),
                                p.text_secondary,
                                p.bg_elevated,
                            );
                            status_pill(
                                ui,
                                &format_tokens(app.bundle_preview_tokens),
                                p.teal,
                                p.teal_bg,
                            );
                        });
                        ui.separator();
                        egui::ScrollArea::both()
                            .id_salt("bundle_preview_scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut app.bundle_preview_text.as_str())
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY),
                                );
                            });
                    } else {
                        ui.add_space(28.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new("Nhấn vào tên một file bất kỳ để xem trước nội dung.")
                                    .color(p.text_muted),
                            );
                        });
                        ui.add_space(28.0);
                    }
                });
            });
    }

    // Main File Browser (Nested Directory Tree or Virtualized Flat List)
    let mut clicked_preview_idx: Option<usize> = None;

    card_frame(p).show(ui, |ui| {
        if app.cached_visible_files.is_empty() {
            ui.add_space(28.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    egui::RichText::new("Không có file nào khớp bộ lọc hiện tại.")
                        .color(p.text_muted),
                );
            });
            ui.add_space(28.0);
            return;
        }

        if app.tree_view_mode {
            let mut expand_override: Option<bool> = None;
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Cấu trúc thư mục")
                        .small()
                        .strong()
                        .color(p.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Thu gọn").clicked() {
                        expand_override = Some(false);
                    }
                    if ui.small_button("Mở hết").clicked() {
                        expand_override = Some(true);
                    }
                });
            });
            ui.add_space(2.0);
            ui.separator();
            ui.add_space(2.0);

            let tree = build_tree(&app.cached_visible_files, &app.files);
            egui::ScrollArea::vertical()
                .id_salt("bundle_tree_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    render_tree_recursive(
                        ui,
                        &tree,
                        "",
                        0,
                        &mut app.files,
                        max_file_size,
                        app.bundle_preview_rel.as_deref(),
                        expand_override,
                        p,
                        &mut need_invalidate,
                        &mut clicked_preview_idx,
                    );
                });
        } else {
            let row_h = 26.0_f32;
            let total = app.cached_visible_files.len();
            let visible_copy = app.cached_visible_files.clone();
            let preview_rel = app.bundle_preview_rel.clone();

            egui::ScrollArea::vertical()
                .id_salt("bundle_flat_scroll")
                .auto_shrink([false, false])
                .show_rows(ui, row_h, total, |ui, range| {
                    for pos in range {
                        let idx = visible_copy[pos];
                        let is_prev = preview_rel.as_deref() == Some(app.files[idx].rel_path.as_str());
                        let (chk_changed, row_clicked) = render_file_row(
                            ui,
                            &mut app.files[idx],
                            max_file_size,
                            is_prev,
                            false,
                            p,
                        );
                        if chk_changed {
                            need_invalidate = true;
                        }
                        if row_clicked {
                            clicked_preview_idx = Some(idx);
                        }
                    }
                });
        }
    });

    if let Some(idx) = clicked_preview_idx {
        if let Some(f) = app.files.get(idx) {
            let txt = read_file_safely(&f.abs_path).unwrap_or_else(|| "(Không đọc được nội dung)".into());
            app.bundle_preview_lines = txt.lines().count();
            app.bundle_preview_tokens = estimate_tokens(txt.len() as u64);
            app.bundle_preview_rel = Some(f.rel_path.clone());
            app.bundle_preview_text = txt;
            app.show_file_preview = true;
        }
    }

    if need_invalidate {
        app.invalidate_bundle_cache();
    }
    if need_rescan {
        app.spawn_rescan(ctx, true);
    }

    draw_smart_path_selector_window(app, ctx, p);
    draw_outline_selector_window(app, ctx, p);
    draw_folder_exclusion_window(app, ctx, p);
}

fn draw_folder_icon(ui: &mut egui::Ui, color: egui::Color32, open: bool) {
    let desired = egui::vec2(16.0, 14.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let p = ui.painter();
    let tab_rect = egui::Rect::from_min_size(rect.min + egui::vec2(0.0, 1.0), egui::vec2(7.0, 3.5));
    p.rect_filled(tab_rect, egui::Rounding::same(1.5), color.gamma_multiply(0.85));
    let body_top = if open { 4.0 } else { 3.5 };
    let body_rect = egui::Rect::from_min_max(
        rect.min + egui::vec2(0.0, body_top),
        rect.max - egui::vec2(0.0, 1.0),
    );
    p.rect_filled(body_rect, egui::Rounding::same(2.2), color);
}

#[allow(clippy::too_many_arguments)]
fn render_tree_recursive(
    ui: &mut egui::Ui,
    node: &TreeNode,
    prefix: &str,
    depth: usize,
    files: &mut [crate::core::models::FileEntry],
    max_file_size: u64,
    preview_rel: Option<&str>,
    expand_override: Option<bool>,
    p: &StudioPalette,
    need_invalidate: &mut bool,
    clicked_preview: &mut Option<usize>,
) {
    for (dir_name, child) in &node.dirs {
        let full_dir = if prefix.is_empty() {
            dir_name.clone()
        } else {
            format!("{}/{}", prefix, dir_name)
        };
        let (sel, tot, bytes) = collect_tree_stats(child, files);
        let all_sel = sel == tot && tot > 0;
        let partial = sel > 0 && sel < tot;

        let mut dir_checked = all_sel;
        let id = ui.make_persistent_id(("tree_dir", &full_dir));
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            id,
            depth == 0,
        );
        if let Some(ov) = expand_override {
            state.set_open(ov);
        }
        let is_open = state.is_open();

        let folder_color = if all_sel {
            p.warning
        } else if partial {
            p.accent
        } else {
            p.text_muted
        };

        let header_resp = state.show_header(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let chk = egui::Checkbox::new(&mut dir_checked, "").indeterminate(partial);
            if ui.add(chk).changed() {
                let mut indices = Vec::new();
                collect_subtree_indices(child, &mut indices);
                for i in indices {
                    files[i].selected = dir_checked;
                }
                *need_invalidate = true;
            }
            draw_folder_icon(ui, folder_color, is_open);

            let name_resp = ui
                .add(
                    egui::Label::new(
                        egui::RichText::new(dir_name)
                            .strong()
                            .color(if sel > 0 { p.text_primary } else { p.text_secondary }),
                    )
                    .sense(egui::Sense::click()),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);

            if name_resp.clicked() {
                // Toggle expand when clicking the folder name
                let toggle_id = ui.make_persistent_id(("tree_dir", &full_dir));
                let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(
                    ui.ctx(),
                    toggle_id,
                    depth == 0,
                );
                st.toggle(ui);
            }

            let (badge_fg, badge_bg) = if all_sel {
                (p.accent, p.accent_bg)
            } else if partial {
                (p.warning, p.warning_bg)
            } else {
                (p.text_muted, p.bg_elevated)
            };
            status_pill(ui, &format!("{}/{}", sel, tot), badge_fg, badge_bg);
            ui.label(
                egui::RichText::new(format_bytes(bytes))
                    .small()
                    .monospace()
                    .color(p.text_muted),
            );
        });

        header_resp.body(|ui| {
            let body_start = ui.cursor().min;
            let body_resp = egui::Frame::default()
                .inner_margin(egui::Margin {
                    left: 6.0,
                    right: 0.0,
                    top: 1.0,
                    bottom: 2.0,
                })
                .show(ui, |ui| {
                    render_tree_recursive(
                        ui,
                        child,
                        &full_dir,
                        depth + 1,
                        files,
                        max_file_size,
                        preview_rel,
                        expand_override,
                        p,
                        need_invalidate,
                        clicked_preview,
                    );
                });
            let guide_x = body_start.x - 10.0;
            let guide_top = body_resp.response.rect.min.y;
            let guide_bot = body_resp.response.rect.max.y - 4.0;
            if guide_bot > guide_top {
                ui.painter().line_segment(
                    [
                        egui::pos2(guide_x, guide_top),
                        egui::pos2(guide_x, guide_bot),
                    ],
                    egui::Stroke::new(1.0_f32, p.border_soft),
                );
            }
        });
    }

    for &idx in &node.files {
        let is_prev = preview_rel == Some(files[idx].rel_path.as_str());
        let (chk_changed, row_clicked) =
            render_file_row(ui, &mut files[idx], max_file_size, is_prev, true, p);
        if chk_changed {
            *need_invalidate = true;
        }
        if row_clicked {
            *clicked_preview = Some(idx);
        }
    }
}

fn render_file_row(
    ui: &mut egui::Ui,
    file: &mut crate::core::models::FileEntry,
    max_file_size: u64,
    is_previewing: bool,
    short_name_only: bool,
    p: &StudioPalette,
) -> (bool, bool) {
    let mut chk_changed = false;
    let mut name_clicked = false;

    let row_id = ui.make_persistent_id(("file_row_hover", &file.rel_path));
    let was_hovered = ui.ctx().data(|d| d.get_temp::<bool>(row_id)).unwrap_or(false);

    let is_outline_only = !file.selected && file.outline_selected;
    let row_bg = if is_previewing {
        p.accent_bg.gamma_multiply(0.65)
    } else if was_hovered {
        p.bg_elevated.gamma_multiply(0.85)
    } else if file.selected {
        p.accent_bg.gamma_multiply(0.22)
    } else if is_outline_only {
        p.teal_bg.gamma_multiply(0.25)
    } else {
        egui::Color32::TRANSPARENT
    };

    let frame_resp = egui::Frame::default()
        .fill(row_bg)
        .rounding(egui::Rounding::same(6.0))
        .inner_margin(egui::Margin::symmetric(6.0, 2.5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if ui.checkbox(&mut file.selected, "").changed() {
                    chk_changed = true;
                }

                let ext_clr = ext_badge_color(&file.extension, p);
                let (dot_rect, _) =
                    ui.allocate_exact_size(egui::vec2(8.0, 14.0), egui::Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 3.2, ext_clr);

                let mut job = egui::text::LayoutJob::default();
                if short_name_only {
                    job.append(
                        &file.filename,
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::monospace(12.3),
                            color: if file.selected {
                                p.text_primary
                            } else {
                                p.text_muted
                            },
                            ..Default::default()
                        },
                    );
                } else if let Some((dir, fname)) = file.rel_path.rsplit_once('/') {
                    job.append(
                        &format!("{}/", dir),
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::monospace(12.0),
                            color: p.text_muted,
                            ..Default::default()
                        },
                    );
                    job.append(
                        fname,
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::monospace(12.3),
                            color: if file.selected {
                                p.text_primary
                            } else {
                                p.text_secondary
                            },
                            ..Default::default()
                        },
                    );
                } else {
                    job.append(
                        &file.rel_path,
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::monospace(12.3),
                            color: if file.selected {
                                p.text_primary
                            } else {
                                p.text_secondary
                            },
                            ..Default::default()
                        },
                    );
                }

                let lbl_resp = ui
                    .add(egui::Label::new(job).sense(egui::Sense::click()))
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if lbl_resp.clicked() {
                    name_clicked = true;
                }

                if is_outline_only {
                    status_pill(ui, "OUTLINE", p.teal, p.teal_bg);
                }

                if file.is_large {
                    status_pill(ui, "File lớn", p.warning, p.warning_bg);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ratio = (file.size as f32 / max_file_size as f32).clamp(0.0, 1.0);
                    draw_health_bar(ui, ratio, ext_clr, p, 44.0);
                    ui.label(
                        egui::RichText::new(format_bytes(file.size))
                            .small()
                            .monospace()
                            .color(p.text_muted),
                    );
                    ui.label(
                        egui::RichText::new(&file.extension)
                            .small()
                            .strong()
                            .color(ext_clr),
                    );
                });
            });
        });

    let hovered_now = frame_resp.response.hovered();
    ui.ctx().data_mut(|d| d.insert_temp(row_id, hovered_now));

    (chk_changed, name_clicked)
}

fn draw_smart_path_selector_window(
    app: &mut SmartPatchApp,
    ctx: &egui::Context,
    p: &StudioPalette,
) {
    if !app.show_path_selector {
        return;
    }
    let Some(root) = app.project_root.clone() else {
        return;
    };

    let mut is_open = app.show_path_selector;
    let mut apply_mode: Option<bool> = None;
    let mut do_paste = false;

    let cache_key = (app.path_selector_input.clone(), app.files.len());
    if app.path_selector_cache_key.as_ref() != Some(&cache_key) {
        app.path_selector_cache = match_files_with_disk_fallback(
            &app.path_selector_input,
            &app.files,
            &root,
            app.cached_rules.large_file_auto_exclude_kb,
        );
        app.path_selector_cache_key = Some(cache_key);
    }

    let match_res = app.path_selector_cache.clone();
    let scanned_bytes: u64 = match_res
        .matched_indices
        .iter()
        .filter_map(|&i| app.files.get(i).map(|f| f.size))
        .sum();
    let disk_bytes: u64 = match_res.disk_fallback_files.iter().map(|f| f.size).sum();
    let total_matched = match_res.matched_indices.len() + match_res.disk_fallback_files.len();
    let total_bytes = scanned_bytes + disk_bytes;

    egui::Window::new("Chọn File Theo Đường Dẫn / Tên File")
        .open(&mut is_open)
        .default_size([920.0, 540.0])
        .resizable(true)
        .show(ctx, |ui| {
            ui.label(
                egui::RichText::new(
                    "Dán danh sách đường dẫn tương đối, đường dẫn đầy đủ, tên file hoặc cây thư mục (tự động nhận diện cả file hợp lệ trên ổ đĩa ngoài bộ lọc):",
                )
                .color(p.text_secondary),
            );
            ui.horizontal_wrapped(|ui| {
                if ui.button("Dán nhanh từ Clipboard").clicked() {
                    do_paste = true;
                }
                if ui.button("Xóa trắng").clicked() {
                    app.path_selector_input.clear();
                }
                status_pill(
                    ui,
                    &format!(
                        "Khớp: {} file ({}) • Không khớp: {}",
                        total_matched,
                        format_bytes(total_bytes),
                        match_res.unmatched.len()
                    ),
                    p.accent,
                    p.accent_bg,
                );
                if !match_res.disk_fallback_files.is_empty() {
                    status_pill(
                        ui,
                        &format!("+{} từ ổ đĩa", match_res.disk_fallback_files.len()),
                        p.teal,
                        p.teal_bg,
                    );
                }
            });
            ui.separator();

            ui.columns(2, |cols| {
                cols[0].label(egui::RichText::new("Danh sách đầu vào:").strong());
                egui::ScrollArea::vertical()
                    .id_salt("smart_path_in")
                    .max_height(350.0)
                    .show(&mut cols[0], |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut app.path_selector_input)
                                .font(egui::TextStyle::Monospace)
                                .desired_width(f32::INFINITY)
                                .desired_rows(19),
                        );
                    });

                cols[1].label(egui::RichText::new("Xem trước kết quả khớp:").strong());
                egui::ScrollArea::vertical()
                    .id_salt("smart_path_preview")
                    .max_height(350.0)
                    .show(&mut cols[1], |ui| {
                        for &idx in &match_res.matched_indices {
                            if let Some(f) = app.files.get(idx) {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "+ {} ({})",
                                        f.rel_path,
                                        format_bytes(f.size)
                                    ))
                                    .monospace()
                                    .color(p.success),
                                );
                            }
                        }
                        for df in &match_res.disk_fallback_files {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(
                                    egui::RichText::new(format!(
                                        "+ {} ({})",
                                        df.rel_path,
                                        format_bytes(df.size)
                                    ))
                                    .monospace()
                                    .color(p.teal),
                                );
                                status_pill(ui, "ngoài bộ lọc", p.teal, p.teal_bg);
                            });
                        }
                        if !match_res.unmatched.is_empty() {
                            ui.separator();
                            for u in &match_res.unmatched {
                                ui.label(
                                    egui::RichText::new(format!("! Không tìm thấy: {}", u))
                                        .monospace()
                                        .color(p.danger),
                                );
                            }
                        }
                    });
            });

            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        total_matched > 0,
                        cta_button(
                            &format!("Chỉ Chọn Đúng {} File Này", total_matched),
                            total_matched > 0,
                            p.accent,
                            p,
                        ),
                    )
                    .clicked()
                {
                    apply_mode = Some(true);
                }
                if ui
                    .add_enabled(
                        total_matched > 0,
                        egui::Button::new(format!("+ Cộng Thêm {} File Này", total_matched)),
                    )
                    .clicked()
                {
                    apply_mode = Some(false);
                }
            });
        });

    app.show_path_selector = is_open;

    if do_paste {
        if let Some(clip) = app.read_from_clipboard() {
            if !app.path_selector_input.trim().is_empty() {
                app.path_selector_input.push('\n');
            }
            app.path_selector_input.push_str(clip.trim());
        }
    }

    if let Some(replace_existing) = apply_mode {
        let hit_set: HashSet<usize> = match_res.matched_indices.iter().copied().collect();
        for (i, f) in app.files.iter_mut().enumerate() {
            if hit_set.contains(&i) {
                f.selected = true;
            } else if replace_existing {
                f.selected = false;
            }
        }

        let mut existing_keys: HashSet<String> = app
            .files
            .iter()
            .map(|f| f.rel_path.to_lowercase())
            .collect();
        let mut added_from_disk = 0usize;
        for mut df in match_res.disk_fallback_files {
            let key = df.rel_path.to_lowercase();
            if existing_keys.insert(key) {
                df.selected = true;
                app.files.push(df);
                added_from_disk += 1;
            }
        }
        if added_from_disk > 0 {
            app.files
                .sort_by(|a, b| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()));
        }

        app.path_selector_cache_key = None;
        app.invalidate_bundle_cache();
        app.show_path_selector = false;

        let mode_lbl = if replace_existing {
            "thay thế lựa chọn cũ"
        } else {
            "cộng thêm"
        };
        if added_from_disk > 0 {
            app.log_ok(format!(
                "Chọn theo đường dẫn: đã chọn {} file ({}, bổ sung {} file từ ổ đĩa ngoài bộ lọc).",
                hit_set.len() + added_from_disk,
                mode_lbl,
                added_from_disk
            ));
        } else {
            app.log_ok(format!(
                "Chọn theo đường dẫn: đã chọn {} file ({}).",
                hit_set.len(),
                mode_lbl
            ));
        }
    }
}

fn outline_ext_group(ext: &str) -> &'static str {
    match ext {
        ".ts" | ".tsx" | ".mts" | ".cts" => ".ts/.tsx",
        ".js" | ".jsx" | ".mjs" | ".cjs" => ".js/.jsx",
        ".vue" | ".svelte" => ".vue/.svelte",
        ".rs" => ".rs",
        ".py" | ".pyw" => ".py",
        ".c" | ".cpp" | ".h" | ".hpp" => ".c/.cpp",
        _ => "Khác",
    }
}

fn draw_outline_selector_window(
    app: &mut SmartPatchApp,
    ctx: &egui::Context,
    p: &StudioPalette,
) {
    if !app.show_outline_selector {
        return;
    }
    let Some(root) = app.project_root.clone() else {
        return;
    };

    let mut is_open = app.show_outline_selector;
    let mut close_clicked = false;
    let mut need_invalidate = false;
    let mut close_and_notify = false;
    let mut clear_all_outlines = false;
    let mut apply_paste_paths = false;
    let mut paste_clip_to_outline = false;
    let mut clicked_preview_idx: Option<usize> = None;

    let eligible_indices: Vec<usize> = app
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| is_outline_supported_ext(&f.extension))
        .map(|(i, _)| i)
        .collect();

    let mut available_groups: Vec<&'static str> = Vec::new();
    for &idx in &eligible_indices {
        let g = outline_ext_group(&app.files[idx].extension);
        if !available_groups.contains(&g) {
            available_groups.push(g);
        }
    }

    let selected_outline_indices: Vec<usize> = eligible_indices
        .iter()
        .copied()
        .filter(|&i| !app.files[i].selected && app.files[i].outline_selected)
        .collect();

    let mut raw_outline_bytes = 0u64;
    let mut extracted_outline_bytes = 0u64;
    for &idx in &selected_outline_indices {
        raw_outline_bytes += app.files[idx].size;
        if let Some(txt) = app.get_or_extract_outline(idx) {
            extracted_outline_bytes += txt.len() as u64;
        }
    }

    let preview_idx: Option<usize> = app
        .outline_preview_rel
        .as_deref()
        .and_then(|rel| app.files.iter().position(|f| f.rel_path == rel))
        .filter(|&i| is_outline_supported_ext(&app.files[i].extension))
        .or_else(|| selected_outline_indices.first().copied());

    let preview_data: Option<(String, u64, String)> = preview_idx.and_then(|idx| {
        let rel = app.files[idx].rel_path.clone();
        let raw_sz = app.files[idx].size;
        let out = app.get_or_extract_outline(idx)?;
        Some((rel, raw_sz, out))
    });

    egui::Window::new("Chọn File Liên Quan (Chỉ Lấy Tên Hàm / Outline)")
        .open(&mut is_open)
        .default_size([980.0, 580.0])
        .resizable(true)
        .show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(
                        "Chỉ trích xuất chữ ký hàm, class, interface, struct, IPC... (bỏ thân hàm) để cung cấp ngữ cảnh kiến trúc siêu nhẹ:",
                    )
                    .color(p.text_secondary),
                );
            });

            ui.horizontal_wrapped(|ui| {
                status_pill(
                    ui,
                    &format!(
                        "Đã chọn: {} file Outline (trong {} file code)",
                        selected_outline_indices.len(),
                        eligible_indices.len()
                    ),
                    p.teal,
                    p.teal_bg,
                );
                if raw_outline_bytes > 0 {
                    let saved_pct = ((1.0
                        - (extracted_outline_bytes as f64 / raw_outline_bytes as f64))
                        .clamp(0.0, 1.0)
                        * 100.0)
                        .round() as usize;
                    status_pill(
                        ui,
                        &format!(
                            "{} → {} (-{}% token)",
                            format_bytes(raw_outline_bytes),
                            format_bytes(extracted_outline_bytes),
                            saved_pct
                        ),
                        p.success,
                        p.success_bg,
                    );
                }
            });

            ui.separator();

            ui.columns(2, |cols| {
                // Left column: Search, Chips, Optional Path Paste & Eligible Code Files
                cols[0].horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.outline_search)
                            .hint_text("Tìm file code liên quan...")
                            .desired_width(210.0),
                    );
                    if !app.outline_search.is_empty() && ui.small_button("×").clicked() {
                        app.outline_search.clear();
                    }
                    ui.toggle_value(&mut app.outline_show_path_paste, "Chọn nhanh theo Path");
                });

                if app.outline_show_path_paste {
                    cols[0].add_space(4.0);
                    cols[0].horizontal(|ui| {
                        if ui.small_button("Dán Clipboard").clicked() {
                            paste_clip_to_outline = true;
                        }
                        if ui
                            .add_enabled(
                                !app.outline_path_input.trim().is_empty(),
                                egui::Button::new("Tick khớp các Path này").small(),
                            )
                            .clicked()
                        {
                            apply_paste_paths = true;
                        }
                        if !app.outline_path_input.is_empty() && ui.small_button("Xóa").clicked() {
                            app.outline_path_input.clear();
                        }
                    });
                    cols[0].add(
                        egui::TextEdit::multiline(&mut app.outline_path_input)
                            .hint_text("Dán danh sách đường dẫn file code (mỗi dòng 1 path)...")
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY)
                            .desired_rows(4),
                    );
                    cols[0].add_space(4.0);
                }

                // Extension group filter chips
                cols[0].horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if ui
                        .selectable_label(app.outline_ext_filter.is_empty(), "Tất cả")
                        .clicked()
                    {
                        app.outline_ext_filter.clear();
                    }
                    for grp in &available_groups {
                        let active = app.outline_ext_filter == *grp;
                        if ui.selectable_label(active, *grp).clicked() {
                            app.outline_ext_filter = (*grp).to_string();
                        }
                    }
                });

                cols[0].separator();

                let kw = app.outline_search.trim().to_lowercase();
                let ext_f = app.outline_ext_filter.clone();
                let list_h = if app.outline_show_path_paste {
                    255.0
                } else {
                    365.0
                };

                egui::ScrollArea::vertical()
                    .id_salt("outline_file_list_scroll")
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .show(&mut cols[0], |ui| {
                        let mut shown = 0usize;
                        for &idx in &eligible_indices {
                            let f = &mut app.files[idx];
                            if !kw.is_empty() && !f.rel_path.to_lowercase().contains(&kw) {
                                continue;
                            }
                            if !ext_f.is_empty() && outline_ext_group(&f.extension) != ext_f {
                                continue;
                            }
                            shown += 1;

                            let is_full = f.selected;
                            let is_prev = app.outline_preview_rel.as_deref()
                                == Some(f.rel_path.as_str());
                            let row_bg = if is_prev {
                                p.teal_bg.gamma_multiply(0.55)
                            } else if !is_full && f.outline_selected {
                                p.teal_bg.gamma_multiply(0.22)
                            } else {
                                egui::Color32::TRANSPARENT
                            };

                            egui::Frame::default()
                                .fill(row_bg)
                                .rounding(egui::Rounding::same(5.0))
                                .inner_margin(egui::Margin::symmetric(6.0, 2.5))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        if is_full {
                                            let mut dummy = true;
                                            ui.add_enabled(false, egui::Checkbox::new(&mut dummy, ""));
                                        } else if ui.checkbox(&mut f.outline_selected, "").changed() {
                                            need_invalidate = true;
                                            if f.outline_selected {
                                                clicked_preview_idx = Some(idx);
                                            }
                                        }

                                        let lbl = ui
                                            .add(
                                                egui::Label::new(
                                                    egui::RichText::new(&f.rel_path)
                                                        .monospace()
                                                        .small()
                                                        .color(if is_full {
                                                            p.text_muted
                                                        } else if f.outline_selected {
                                                            p.teal
                                                        } else {
                                                            p.text_primary
                                                        }),
                                                )
                                                .sense(egui::Sense::click()),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                                        if lbl.clicked() {
                                            clicked_preview_idx = Some(idx);
                                        }

                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    egui::RichText::new(format_bytes(f.size))
                                                        .small()
                                                        .monospace()
                                                        .color(p.text_muted),
                                                );
                                                if is_full {
                                                    status_pill(
                                                        ui,
                                                        "Đang chọn Full",
                                                        p.accent,
                                                        p.accent_bg,
                                                    );
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                        if shown == 0 {
                            ui.add_space(20.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    egui::RichText::new("Không có file code nào khớp bộ lọc.")
                                        .color(p.text_muted),
                                );
                            });
                        }
                    });

                // Right column: Live Extracted Signature Preview
                cols[1].label(
                    egui::RichText::new("Xem trước Outline (chữ ký hàm / cấu trúc):").strong(),
                );
                if let Some((ref rel, raw_sz, ref outline_text)) = preview_data {
                    let out_sz = outline_text.len() as u64;
                    let pct = if raw_sz > 0 {
                        ((1.0 - (out_sz as f64 / raw_sz as f64)).clamp(0.0, 1.0) * 100.0).round()
                            as usize
                    } else {
                        0
                    };
                    cols[1].horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(rel)
                                .monospace()
                                .small()
                                .strong()
                                .color(p.teal),
                        );
                        status_pill(
                            ui,
                            &format!(
                                "{} → {} (-{}%)",
                                format_bytes(raw_sz),
                                format_bytes(out_sz),
                                pct
                            ),
                            p.success,
                            p.success_bg,
                        );
                    });
                    cols[1].separator();
                    egui::ScrollArea::both()
                        .id_salt("outline_preview_code_scroll")
                        .max_height(385.0)
                        .auto_shrink([false, false])
                        .show(&mut cols[1], |ui| {
                            let mut preview_str = outline_text.as_str();
                            ui.add(
                                egui::TextEdit::multiline(&mut preview_str)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(f32::INFINITY),
                            );
                        });
                } else {
                    cols[1].add_space(40.0);
                    cols[1].vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new(
                                "Tick chọn hoặc nhấn vào một file code bên trái để xem trước Outline.",
                            )
                            .color(p.text_muted),
                        );
                    });
                }
            });

            ui.separator();
            ui.horizontal(|ui| {
                let cnt = selected_outline_indices.len();
                if ui
                    .add(cta_button(
                        &format!("Áp Dụng ({} file Outline)", cnt),
                        true,
                        p.teal,
                        p,
                    ))
                    .clicked()
                {
                    close_and_notify = true;
                }
                if ui
                    .add_enabled(cnt > 0, egui::Button::new("Bỏ chọn tất cả Outline"))
                    .clicked()
                {
                    clear_all_outlines = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Đóng").clicked() {
                        close_clicked = true;
                    }
                });
            });
        });

    app.show_outline_selector = is_open && !close_clicked;

    if let Some(idx) = clicked_preview_idx {
        if let Some(f) = app.files.get(idx) {
            app.outline_preview_rel = Some(f.rel_path.clone());
        }
    }

    if paste_clip_to_outline {
        if let Some(clip) = app.read_from_clipboard() {
            if !app.outline_path_input.trim().is_empty() {
                app.outline_path_input.push('\n');
            }
            app.outline_path_input.push_str(clip.trim());
        }
    }

    if apply_paste_paths {
        let (matched, unmatched) =
            match_files_by_path_queries(&app.outline_path_input, &app.files, &root);
        let mut added = 0usize;
        let mut skipped_non_code = 0usize;
        let mut skipped_full = 0usize;
        for idx in matched {
            let f = &mut app.files[idx];
            if !is_outline_supported_ext(&f.extension) {
                skipped_non_code += 1;
            } else if f.selected {
                skipped_full += 1;
            } else {
                f.outline_selected = true;
                added += 1;
                if app.outline_preview_rel.is_none() {
                    app.outline_preview_rel = Some(f.rel_path.clone());
                }
            }
        }
        need_invalidate = true;
        app.log_ok(format!(
            "Outline theo Path: đã chọn {} file code (bỏ qua {} file không phải code, {} file đang chọn Full, {} không khớp).",
            added,
            skipped_non_code,
            skipped_full,
            unmatched.len()
        ));
    }

    if clear_all_outlines {
        for f in &mut app.files {
            f.outline_selected = false;
        }
        need_invalidate = true;
        app.log_info("Đã bỏ chọn toàn bộ file Outline.");
    }

    if close_and_notify {
        app.show_outline_selector = false;
        need_invalidate = true;
        let cnt = app
            .files
            .iter()
            .filter(|f| !f.selected && f.outline_selected && is_outline_supported_ext(&f.extension))
            .count();
        app.log_ok(format!("Đã cập nhật {} file liên quan (Outline).", cnt));
    }

    if need_invalidate {
        app.invalidate_bundle_cache();
    }
}

fn draw_folder_exclusion_window(
    app: &mut SmartPatchApp,
    ctx: &egui::Context,
    p: &StudioPalette,
) {
    if !app.show_folder_exclusion {
        return;
    }
    let Some(root) = app.project_root.clone() else {
        return;
    };

    let mut is_open = app.show_folder_exclusion;
    let mut should_save = false;

    let parsed_rules: Vec<String> = app
        .folder_exclusion_input
        .lines()
        .map(|l| normalize_folder_rule(l, &root))
        .filter(|l| !l.is_empty())
        .collect();

    let hit_cnt = app
        .files
        .iter()
        .filter(|f| matches_folder_rules(&f.rel_path, &parsed_rules))
        .count();

    egui::Window::new("Loại Trừ Folder (Lưu Theo Dự Án)")
        .open(&mut is_open)
        .default_size([700.0, 440.0])
        .resizable(true)
        .show(ctx, |ui| {
            ui.label(
                egui::RichText::new(
                    "Nhập tên folder hoặc đường dẫn tương đối/tuyệt đối cần bỏ chọn (mỗi dòng 1 folder):",
                )
                .color(p.text_secondary),
            );
            ui.horizontal_wrapped(|ui| {
                if ui.button("Duyệt Chọn Folder...").clicked() {
                    if let Some(dir) = rfd::FileDialog::new()
                        .set_directory(&root)
                        .set_title("Chọn folder cần bỏ chọn")
                        .pick_folder()
                    {
                        let norm = normalize_folder_rule(&dir.to_string_lossy(), &root);
                        if !norm.is_empty() {
                            if !app.folder_exclusion_input.trim().is_empty() {
                                app.folder_exclusion_input.push('\n');
                            }
                            app.folder_exclusion_input.push_str(&norm);
                        }
                    }
                }
                if ui.button("Xóa Trắng Rule").clicked() {
                    app.folder_exclusion_input.clear();
                }
                status_pill(
                    ui,
                    &format!("Sẽ bỏ chọn {} file ({} rule)", hit_cnt, parsed_rules.len()),
                    p.danger,
                    p.danger_bg,
                );
            });
            ui.separator();

            egui::ScrollArea::vertical()
                .id_salt("folder_excl_scroll")
                .max_height(270.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut app.folder_exclusion_input)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY)
                            .desired_rows(14),
                    );
                });

            ui.separator();
            if ui
                .add(cta_button("Áp Dụng & Lưu Cho Dự Án Này", true, p.accent, p))
                .clicked()
            {
                should_save = true;
            }
        });

    app.show_folder_exclusion = is_open;

    if should_save {
        let mut rules = app.cached_rules.clone();
        rules.excluded_folders = parsed_rules.clone();
        app.save_current_rules(rules);
        for f in &mut app.files {
            if matches_folder_rules(&f.rel_path, &parsed_rules) {
                f.selected = false;
            }
        }
        app.invalidate_bundle_cache();
        app.show_folder_exclusion = false;
        app.log_ok(format!(
            "Đã lưu {} rule loại trừ folder và bỏ chọn {} file.",
            parsed_rules.len(),
            hit_cnt
        ));
    }
}
